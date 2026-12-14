// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

use super::{host_ok, wire::valid_name};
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

#[test]
fn bench_rejects_unbounded_counts() {
    assert!(super::bench::run(None, 0).is_err());
    assert!(super::bench::run(None, 10001).is_err());
}
