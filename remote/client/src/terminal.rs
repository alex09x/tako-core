// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

use super::keys::{BACKSLASH, C, is_ctrl};
use super::wire::{Result, error, valid_size};
use std::io::{self, IsTerminal};
use std::os::{fd::AsRawFd, unix::net::UnixStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

/// How often the terminal has changed its size while a `Raw` was in place.
static CHANGES: AtomicUsize = AtomicUsize::new(0);

extern "C" fn count_change(_: libc::c_int) {
    CHANGES.fetch_add(1, Ordering::SeqCst);
}

/// The terminal's size, and how often it has changed. A terminal that was
/// smaller for a moment has the old size again but not the old text, and
/// only the count tells.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Shape {
    pub size: [u8; 8],
    pub changes: usize,
}

impl Shape {
    pub(crate) fn now() -> Self {
        loop {
            let changes = CHANGES.load(Ordering::SeqCst);
            let size = terminal_size();
            // Both of one moment: otherwise the next look would find the
            // change that `size` shows already, and take it for another one.
            if CHANGES.load(Ordering::SeqCst) == changes {
                return Self { size, changes };
            }
        }
    }

    /// Rows and columns.
    pub(crate) fn grid(&self) -> (u16, u16) {
        let side = |at: usize| u16::from_le_bytes([self.size[at], self.size[at + 1]]);
        (side(0), side(2))
    }
}

fn terminal_size() -> [u8; 8] {
    let mut ws: libc::winsize = unsafe { std::mem::zeroed() };
    unsafe {
        libc::ioctl(1, libc::TIOCGWINSZ, &mut ws);
    }
    let mut size = [0; 8];
    for (field, n) in size
        .chunks_mut(2)
        .zip([ws.ws_row, ws.ws_col, ws.ws_xpixel, ws.ws_ypixel])
    {
        field.copy_from_slice(&n.to_le_bytes());
    }
    if valid_size(&size) {
        size
    } else {
        [24, 0, 80, 0, 0, 0, 0, 0]
    }
}

/// The user's terminal while a session has it: its keyboard is raw, and the
/// changes of its size are counted.
pub(crate) struct Raw {
    keyboard: Option<libc::termios>,
    on_resize: libc::sigaction,
}

impl Raw {
    pub(crate) fn enter() -> Result<Self> {
        let keyboard = raw_keyboard()?;
        // SAFETY: a zeroed sigaction is valid, and the handler only adds to
        // an atomic. Interrupted reads and writes restart, `poll` returns.
        let on_resize = unsafe {
            let mut new: libc::sigaction = std::mem::zeroed();
            new.sa_sigaction = count_change as extern "C" fn(libc::c_int) as usize;
            new.sa_flags = libc::SA_RESTART;
            let mut old = std::mem::zeroed();
            libc::sigaction(libc::SIGWINCH, &new, &mut old);
            old
        };
        Ok(Self {
            keyboard,
            on_resize,
        })
    }
}

fn raw_keyboard() -> Result<Option<libc::termios>> {
    unsafe {
        if libc::isatty(0) != 1 {
            return Ok(None);
        }
        let mut old = std::mem::zeroed();
        if libc::tcgetattr(0, &mut old) != 0 {
            return Err(error(io::Error::last_os_error()));
        }
        let mut raw = old;
        libc::cfmakeraw(&mut raw);
        if libc::tcsetattr(0, libc::TCSANOW, &raw) != 0 {
            return Err(error(io::Error::last_os_error()));
        }
        Ok(Some(old))
    }
}

impl Drop for Raw {
    fn drop(&mut self) {
        // SAFETY: both are what `enter` found.
        unsafe {
            libc::sigaction(libc::SIGWINCH, &self.on_resize, std::ptr::null_mut());
            if let Some(old) = &self.keyboard {
                libc::tcsetattr(0, libc::TCSANOW, old);
            }
        }
    }
}

/// Waits until there is something to read from one of two descriptors, -1 being
/// none, or until `time` milliseconds are over. A signal ends the wait, too, and
/// what is there by then counts all the same.
pub(crate) fn readable(fds: [i32; 2], time: i32) -> Result<[bool; 2]> {
    readable_or_free(fds, false, time)
}

/// The same for somebody who has `more` for the second one: the wait also ends
/// when that takes something.
pub(crate) fn readable_or_free(fds: [i32; 2], more: bool, time: i32) -> Result<[bool; 2]> {
    let mut poll = fds.map(|fd| libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    });
    if more {
        poll[1].events |= libc::POLLOUT;
    }
    // SAFETY: two initialized descriptors.
    let count = unsafe { libc::poll(poll.as_mut_ptr(), 2, time) };
    #[cfg(target_os = "macos")]
    if poll[0].revents & libc::POLLNVAL != 0 {
        return select(fds, more, time);
    }
    if interrupted(count)? && time > 0 {
        return readable_or_free(fds, more, 0);
    }
    Ok(poll.map(|fd| count > 0 && fd.revents & !libc::POLLOUT != 0))
}

/// macOS cannot poll the keyboard if it was opened as `/dev/tty`.
#[cfg(target_os = "macos")]
pub(crate) fn select(fds: [i32; 2], more: bool, time: i32) -> Result<[bool; 2]> {
    unsafe extern "C" {
        /// The one that programs in C get. It takes a set of any length.
        #[link_name = "select$DARWIN_EXTSN"]
        fn select(
            count: i32,
            read: *mut u32,
            write: *mut u32,
            failed: *mut u32,
            time: *mut libc::timeval,
        ) -> i32;
    }
    let mut limit = libc::timeval {
        tv_sec: (time / 1000).into(),
        tv_usec: time % 1000 * 1000,
    };
    // A bit for every descriptor. `fd_set` ends at 1024, and the program
    // around this client can have more files open.
    let last = fds[0].max(fds[1]).max(0);
    let set = |fds: &[i32]| {
        let mut set = vec![0_u32; last as usize / 32 + 1];
        for fd in fds.iter().filter(|fd| **fd >= 0) {
            set[*fd as usize / 32] |= 1 << (fd % 32);
        }
        set
    };
    let mut read = set(&fds);
    let mut write = set(if more { &fds[1..] } else { &[] });
    let (from, to, none) = (read.as_mut_ptr(), write.as_mut_ptr(), std::ptr::null_mut());
    // SAFETY: the sets have a bit for every descriptor up to the last one.
    let count = unsafe { select(last + 1, from, to, none, &mut limit) };
    if interrupted(count)? && time > 0 {
        return self::select(fds, more, 0);
    }
    let has = |fd: i32| read[fd as usize / 32] & 1 << (fd % 32) != 0;
    Ok(fds.map(|fd| count > 0 && fd >= 0 && has(fd)))
}

/// Whether a signal has ended the wait. That is no error.
fn interrupted(count: i32) -> Result<bool> {
    let e = io::Error::last_os_error();
    match e.kind() {
        _ if count >= 0 => Ok(false),
        io::ErrorKind::Interrupted => Ok(true),
        _ => Err(error(e)),
    }
}

/// Reads fd 0 without a buffer of its own: `poll` has to see everything
/// that was not taken.
pub(crate) fn read_keyboard(buf: &mut [u8]) -> io::Result<usize> {
    // SAFETY: buf is valid for its length.
    let n = unsafe { libc::read(0, buf.as_mut_ptr().cast(), buf.len()) };
    if n < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(n as usize)
}

/// Takes from the keyboard what is there now.
pub(crate) fn typed_by_now() -> Result<Vec<u8>> {
    let mut all = Vec::new();
    let mut keys = [0; 8192];
    while readable([0, -1], 0)?[0] {
        match read_keyboard(&mut keys).map_err(error)? {
            0 => break,
            count => all.extend(&keys[..count]),
        }
    }
    Ok(all)
}

/// What has ended a `pause`.
pub(crate) enum Pause {
    /// The time is over.
    Over,
    /// There is something to read.
    Ready,
    /// The user does not want to wait.
    Left,
}

/// Keys for a session that cannot take them yet.
#[derive(Default)]
pub(crate) struct Early {
    pub keys: Vec<u8>,
    /// Not more than that.
    pub room: usize,
    /// Also Ctrl+\.
    pub all: bool,
}

/// Waits `until` then for something to read from `ready`, if there is any.
/// Ctrl+\ gives up. Other keys are for the session if there is an `early`
/// place for them, which can be for `all`. Without a session they are dropped,
/// and Ctrl+C gives up, too, also among others.
pub(crate) fn pause(
    ready: Option<&UnixStream>,
    until: Instant,
    mut early: Option<&mut Early>,
) -> Result<Pause> {
    let keyboard = if io::stdin().is_terminal() { 0 } else { -1 };
    let ready = ready.map_or(-1, AsRawFd::as_raw_fd);
    loop {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Ok(Pause::Over);
        }
        let mut keys = [0; 8192];
        let room = (early.as_ref()).map_or(keys.len(), |e| e.room.saturating_sub(e.keys.len()));
        let keys = &mut keys[..room.min(8192)];
        let listen = if keys.is_empty() { -1 } else { keyboard };
        let [typed, ready] = readable([listen, ready], left.as_millis() as i32 + 1)?;
        if typed {
            let count = read_keyboard(keys).map_err(error)?;
            let keys = &keys[..count];
            let among = |key| early.is_none() && keys.contains(&(key & 0x1f));
            let gives_up = |key| is_ctrl(key, keys) || among(key);
            let left = match &early {
                Some(early) => !early.all && gives_up(BACKSLASH),
                None => gives_up(BACKSLASH) || gives_up(C),
            };
            if count == 0 || left {
                return Ok(Pause::Left);
            }
            if let Some(early) = &mut early {
                early.keys.extend(keys);
            }
        }
        if ready {
            return Ok(Pause::Ready);
        }
    }
}
