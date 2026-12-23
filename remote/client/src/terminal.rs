// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

use super::keys::{BACKSLASH, C, ctrl};
use super::wire::{Result, error, valid_size};
use std::io::{self, IsTerminal};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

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

pub(crate) fn pollin(fd: i32) -> libc::pollfd {
    libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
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

/// Waits before the next try and prints nothing: the screen may continue
/// exactly where it stopped. Ctrl+\ or Ctrl+C gives up (false); other keys
/// are dropped, there is no session to take them.
pub(crate) fn pause(time: Duration) -> Result<bool> {
    let until = Instant::now() + time;
    if !io::stdin().is_terminal() {
        std::thread::sleep(time);
        return Ok(true);
    }
    loop {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Ok(true);
        }
        let mut poll = pollin(0);
        // SAFETY: one initialized descriptor.
        if unsafe { libc::poll(&mut poll, 1, left.as_millis() as i32 + 1) } > 0 {
            let mut keys = [0; 8192];
            let count = read_keyboard(&mut keys).map_err(error)?;
            let keys = &keys[..count];
            let gives_up = |key| keys.contains(&(key & 0x1f)) || ctrl(key, keys);
            if count == 0 || gives_up(BACKSLASH) || gives_up(C) {
                return Ok(false);
            }
        }
    }
}
