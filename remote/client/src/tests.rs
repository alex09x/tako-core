// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

use super::terminal::{Raw, Shape, readable};
use super::{host_ok, wire::valid_name};
use std::os::fd::AsRawFd;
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
    let fds = [reader.as_raw_fd(), -1];
    assert_eq!(readable(fds, 0), Ok([false, false]));
    drop(writer);
    assert_eq!(readable(fds, 10_000), Ok([true, false]));
}

/// A program with many open files gives high numbers to its connections.
#[cfg(target_os = "macos")]
#[test]
fn every_descriptor_can_be_selected() {
    use super::terminal::select;
    use std::io::{Read, Write};
    use std::os::fd::{FromRawFd, OwnedFd};
    // SAFETY: only the soft limit changes, and it only grows.
    unsafe {
        let mut limit: libc::rlimit = std::mem::zeroed();
        assert_eq!(libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit), 0);
        limit.rlim_cur = limit.rlim_cur.max(4096);
        assert_eq!(libc::setrlimit(libc::RLIMIT_NOFILE, &limit), 0);
    }
    let (keyboard, mut keys) = std::io::pipe().unwrap();
    let (mut reader, mut writer) = std::io::pipe().unwrap();
    for least in [31, 32, 1023, 1024, 1025, 3000] {
        // SAFETY: a new descriptor that nobody else has.
        let high = unsafe {
            let fd = libc::fcntl(reader.as_raw_fd(), libc::F_DUPFD_CLOEXEC, least);
            assert!(fd >= least, "{}", std::io::Error::last_os_error());
            OwnedFd::from_raw_fd(fd)
        };
        let fds = [keyboard.as_raw_fd(), high.as_raw_fd()];
        assert_eq!(select(fds, 0), Ok([false, false]), "{fds:?}");
        writer.write_all(b"x").unwrap();
        assert_eq!(select(fds, 10_000), Ok([false, true]), "{fds:?}");
        assert_eq!(select([fds[0], -1], 0), Ok([false, false]), "{fds:?}");
        reader.read_exact(&mut [0]).unwrap();
    }
    keys.write_all(b"x").unwrap();
    assert_eq!(
        select([keyboard.as_raw_fd(), -1], 10_000),
        Ok([true, false])
    );
}

#[test]
fn bench_rejects_unbounded_counts() {
    assert!(super::bench::run(None, 0).is_err());
    assert!(super::bench::run(None, 10001).is_err());
}
