// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

use super::terminal::{Raw, Shape, readable, readable_or_free};
use super::{host_ok, wire::valid_name};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::sync::Mutex;

/// Held by a test that takes the terminal: a process has only one, and one
/// handler for its signal.
pub(crate) static TERMINAL: Mutex<()> = Mutex::new(());

#[test]
fn rejects_names_and_options() {
    for name in ["", "..", "x/y", "x*", "-y", "logs", "a\nb"] {
        assert!(!valid_name(name));
    }
    assert!(valid_name("mac.dev-01"));
    for host in ["-o", "a b", "x\nz", "x;ls", "x/y"] {
        assert!(!host_ok(host));
    }
    assert!(host_ok("me@example.org"));
}

/// The terminal can have its old size back before anybody looks.
#[test]
fn changes_of_the_size_are_counted_while_a_session_has_the_terminal() {
    let _own = TERMINAL.lock();
    // SAFETY: SIGWINCH is ignored unless it has a handler.
    let change = || unsafe { libc::raise(libc::SIGWINCH) };
    let before = Shape::now();
    let raw = Raw::enter().unwrap();
    change();
    let after = Shape::now();
    assert_eq!(after.size, before.size);
    assert_eq!(after.changes, before.changes + 1);
    drop(raw);
    change();
    assert_eq!(Shape::now(), after);
}

/// It has nothing to read then, and a program waits for the end of its input.
#[test]
fn the_end_of_a_pipe_is_noticed() {
    let (reader, writer) = std::io::pipe().unwrap();
    ends(reader, writer);
    let name = std::env::temp_dir().join(format!("tako-pipe.{}", std::process::id()));
    let c = std::ffi::CString::new(name.to_str().unwrap()).unwrap();
    // SAFETY: a new file with a name that ends with a zero.
    assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
    let mut open = std::fs::OpenOptions::new();
    let reader = open.read(true).custom_flags(libc::O_NONBLOCK).open(&name);
    let writer = std::fs::OpenOptions::new().write(true).open(&name);
    std::fs::remove_file(&name).unwrap();
    ends(reader.unwrap(), writer.unwrap());
}

fn ends(mut reader: impl AsRawFd + std::io::Read, mut writer: impl std::io::Write) {
    let fds = [reader.as_raw_fd(), -1];
    assert_eq!(readable(fds, 0), Ok([false, false]));
    writer.write_all(b"x").unwrap();
    assert_eq!(readable(fds, 10_000), Ok([true, false]));
    reader.read_exact(&mut [0]).unwrap();
    assert_eq!(readable(fds, 0), Ok([false, false]));
    drop(writer);
    assert_eq!(readable(fds, 10_000), Ok([true, false]));
}

/// Something comes in the moment in which a signal ends the wait.
#[test]
fn a_signal_does_not_hide_what_has_come() {
    use std::sync::atomic::{AtomicI32, Ordering::SeqCst};
    static WRITER: AtomicI32 = AtomicI32::new(-1);
    extern "C" fn write(_: i32) {
        // SAFETY: one byte into a pipe that is open as long as the handler is there.
        unsafe { libc::write(WRITER.load(SeqCst), b"x".as_ptr().cast(), 1) };
    }
    // SAFETY: no other test uses this signal, and its old handler comes back.
    unsafe {
        let mut new: libc::sigaction = std::mem::zeroed();
        let mut old = std::mem::zeroed();
        new.sa_sigaction = write as *const () as usize;
        libc::sigaction(libc::SIGUSR2, &new, &mut old);
        let (reader, writer) = std::io::pipe().unwrap();
        WRITER.store(writer.as_raw_fd(), SeqCst);
        // A pointer in some C libraries, which cannot go to another thread as such.
        let me = libc::pthread_self() as usize;
        let other = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(100));
            libc::pthread_kill(me as libc::pthread_t, libc::SIGUSR2)
        });
        assert_eq!(
            readable([-1, reader.as_raw_fd()], 10_000),
            Ok([false, true])
        );
        assert_eq!(other.join().unwrap(), 0);
        libc::sigaction(libc::SIGUSR2, &old, std::ptr::null_mut());
    }
}

/// Somebody who has more to send does not wait longer than for the room for it.
#[test]
fn room_for_more_ends_the_wait() {
    use std::io::{Read, Write};
    use std::os::unix::net::UnixStream;
    use std::time::{Duration, Instant};
    let (mut one, mut other) = UnixStream::pair().unwrap();
    let fds = [-1, one.as_raw_fd()];
    let at_once = |more| {
        let start = Instant::now();
        let ready = readable_or_free(fds, more, 10_000);
        assert!(start.elapsed() < Duration::from_secs(5));
        ready
    };
    assert_eq!(at_once(true), Ok([false, false]));
    other.write_all(b"x").unwrap();
    assert_eq!(at_once(true), Ok([false, true]));
    one.read_exact(&mut [0]).unwrap();
    one.set_nonblocking(true).unwrap();
    while one.write(&[0; 4096]).is_ok() {}
    let start = Instant::now();
    assert_eq!(readable_or_free(fds, true, 200), Ok([false, false]));
    assert!(start.elapsed() >= Duration::from_millis(200));
    drop(other);
    assert_eq!(at_once(true), Ok([false, true]));
    assert_eq!(at_once(false), Ok([false, true]));
    assert_eq!(readable_or_free([-1, -1], true, 0), Ok([false, false]));
}

/// A program with many open files gives high numbers to its connections.
#[test]
fn every_descriptor_can_be_waited_for() {
    use std::io::{Read, Write};
    use std::os::fd::{FromRawFd, OwnedFd};
    // SAFETY: only the soft limit changes, and it only grows.
    let limit = unsafe {
        let mut limit: libc::rlimit = std::mem::zeroed();
        assert_eq!(libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit), 0);
        let more = limit.rlim_max.min(4096);
        if limit.rlim_cur < more {
            limit.rlim_cur = more;
            assert_eq!(libc::setrlimit(libc::RLIMIT_NOFILE, &limit), 0);
        }
        limit.rlim_cur
    };
    let (keyboard, mut keys) = std::io::pipe().unwrap();
    let (mut reader, mut writer) = std::io::pipe().unwrap();
    let numbers = [31, 32, 1023, 1024, 1025, 3000];
    // A container can allow fewer.
    for least in numbers.into_iter().filter(|n| (*n as u64) < limit) {
        // SAFETY: a new descriptor that nobody else has.
        let high = unsafe {
            let fd = libc::fcntl(reader.as_raw_fd(), libc::F_DUPFD_CLOEXEC, least);
            assert!(fd >= least, "{}", std::io::Error::last_os_error());
            OwnedFd::from_raw_fd(fd)
        };
        let fds = [keyboard.as_raw_fd(), high.as_raw_fd()];
        assert_eq!(readable(fds, 0), Ok([false, false]), "{fds:?}");
        writer.write_all(b"x").unwrap();
        assert_eq!(readable(fds, 10_000), Ok([false, true]), "{fds:?}");
        assert_eq!(readable([fds[0], -1], 0), Ok([false, false]), "{fds:?}");
        reader.read_exact(&mut [0]).unwrap();
    }
    keys.write_all(b"x").unwrap();
    assert_eq!(
        readable([keyboard.as_raw_fd(), -1], 10_000),
        Ok([true, false])
    );
}

#[test]
fn bench_rejects_unbounded_counts() {
    assert!(super::bench::run(None, 0).is_err());
    assert!(super::bench::run(None, 10001).is_err());
}
