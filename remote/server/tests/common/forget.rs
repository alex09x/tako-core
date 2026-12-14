// tako-core — remote session lifecycle
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

use super::*;
use std::process::Stdio;

fn close(f: &Fixture, sessions: &Value) -> Output {
    submit(f, &sessions.to_string())
}

fn submit(f: &Fixture, input: &str) -> Output {
    let mut child = Command::new(f.0.join("tako"))
        .env("TAKO_SERVER_DIR", f.0.join("run"))
        .args(["--json", "session", "close-all", "--confirmed"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

fn rows(f: &Fixture) -> Value {
    let reply: Value = serde_json::from_str(&f.ok(&["--json", "session", "list"])).unwrap();
    reply["result"].clone()
}

#[test]
#[ignore = "requires TAKO_TEST_SESSION"]
fn forget_only_closes_the_confirmed_snapshot() {
    let f = Fixture::new();
    let other = Fixture::new();
    for host in [&f, &other] {
        host.ok(&["session", "create", "one", "--", "/bin/cat"]);
    }
    let old = rows(&f);
    f.ok(&["session", "create", "two", "--", "/bin/cat"]);
    assert!(!close(&f, &old).status.success());
    let all = rows(&f);
    assert_eq!(all.as_array().unwrap().len(), 2);
    for field in ["pid", "created"] {
        let mut stale = all.clone();
        stale[1][field] = json!(all[1][field].as_u64().unwrap() + 1);
        assert!(!close(&f, &stale).status.success());
    }
    assert!(!close(&f, &json!([all[0], all[0]])).status.success());
    let unknown = std::os::unix::net::UnixListener::bind(f.0.join("run/s/unknown")).unwrap();
    assert!(!close(&f, &all).status.success());
    drop(unknown);
    let mut oversized = all.to_string();
    oversized.push_str(&" ".repeat(1024 * 1024 + 1 - oversized.len()));
    oversized.push('!');
    assert!(!submit(&f, &oversized).status.success());
    assert_eq!(rows(&f), all);
    let result = close(&f, &json!({"ok":true,"result":all}));
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stdout)
    );
    let answer: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(answer["result"]["closed"], 2);
    assert_eq!(rows(&f), json!([]));
    assert_eq!(rows(&other).as_array().unwrap().len(), 1);
}
