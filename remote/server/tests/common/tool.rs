/*
 * tako-core — remote terminal sessions
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako-core
 * SPDX-License-Identifier: MIT
 */

//! The command line tool without a session.
use super::*;

/// It asks no server for that, and starts none.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn it_tells_its_version() {
    let f = Fixture::new();
    let version = env!("CARGO_PKG_VERSION");
    assert_eq!(f.ok(&["--version"]), format!("tako {version}\n"));
    assert!(!f.0.join("run").exists());
}

#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn it_does_not_know_every_command() {
    let result = Fixture::new().command(&["listen"]);
    assert_eq!(result.status.code(), Some(2));
    assert_eq!(result.stderr, b"tako: unknown command, see tako --help\n");
}
