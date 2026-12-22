// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

use super::terminal::{Raw, Shape};
use super::{host_ok, wire::valid_name};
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

#[test]
fn bench_rejects_unbounded_counts() {
    assert!(super::bench::run(None, 0).is_err());
    assert!(super::bench::run(None, 10001).is_err());
}
