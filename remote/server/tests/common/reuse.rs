// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

use super::cli::gone;
use super::*;

#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn reuse_a_finished_name_but_never_replace_a_live_session_or_file() {
    let f = Fixture::new();
    for _ in 0..3 {
        let out = f.ok(&["session", "run", "one", "--", "/bin/echo", "again"]);
        assert!(out.contains("again"));
    }
    let create = ["session", "create", "two", "--", "/bin/cat"];
    let original = f.ok(&create);
    assert!(!f.command(&create).status.success());
    let info = f.ok(&["session", "info-live", "two"]);
    let pid = |s: &str| serde_json::from_str::<Value>(s).unwrap()["pid"].clone();
    assert_eq!(pid(&info), pid(&original));
    f.ok(&["session", "close", "two"]);
    gone(&f, "two");
    f.ok(&create);
    let file = f.0.join("run/s/other");
    fs::write(&file, b"keep").unwrap();
    assert!(!f.command(&["session", "create", "other"]).status.success());
    assert_eq!(fs::read(file).unwrap(), b"keep");
}
