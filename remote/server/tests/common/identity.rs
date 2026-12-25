/*
 * tako-core — remote terminal sessions
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako-core
 * SPDX-License-Identifier: MIT
 */

//! Time passes between a look at a session or a server and what the user then
//! decides. Another one can have taken its place meanwhile.
use super::cli::{client, gone};
use super::peer::Peer;
use super::stalled::listen;
use super::*;

/// Starts "one" with a program that prints `text`, and returns its identity.
fn started(f: &Fixture, text: &str) -> String {
    let program = format!("echo {text}; exec cat");
    f.ok(&["session", "create", "one", "--", "/bin/sh", "-c", &program]);
    let list: Value = serde_json::from_str(&f.ok(&["--json", "session", "list"])).unwrap();
    let rows = list["result"].as_array().unwrap();
    let row = rows.iter().find(|row| row["name"] == "one").unwrap();
    format!("{}@{}", row["pid"], row["created"])
}

fn refused(f: &Fixture, args: &[&str]) -> String {
    let result = f.command(args);
    assert_eq!(result.status.code(), Some(1), "{args:?}");
    assert_eq!(result.stdout, b"");
    String::from_utf8(result.stderr).unwrap()
}

#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_later_session_with_the_name_is_left_alone() {
    let f = Fixture::new();
    let first = started(&f, "first");
    f.ok(&["session", "close", "one"]);
    gone(&f, "one");
    // The start is told in whole seconds, but no two have the same pid.
    let second = started(&f, "second");
    assert_ne!(first, second);
    let mut writer = Peer::new(&f);
    let size = json!({"rows":24,"columns":80});
    writer.ok(1, "session.attach", json!({"name":"one","size":size}));
    writer.event(1, "session.ready");
    // One that started at another time can have the same pid.
    let restarted = second.replace('@', "@1");
    for (known, more) in [
        (&first, &["--takeover", "--reconnect"][..]),
        (&restarted, &["--takeover"]),
        (&first, &[]),
    ] {
        let args = [&["session", "attach", "one", "--only", known], more].concat();
        assert_eq!(refused(&f, &args), "tako: one is another session now\n");
    }
    let view = ["session", "view", "one", "--only", &first];
    assert_eq!(refused(&f, &view), "tako: one is another session now\n");
    // Whoever has the later one still has it.
    writer.input(1, b"still here\r");
    writer.output(1, "still here\r\nstill here");

    let args = format!("session attach one --only {second} --takeover ; :");
    let (mut p, _) = client(&f, &f, &args, "still here");
    writer.ended(1);
    p.input(1, b"\x1c");
    p.output(1, "code=0");
}

/// A session of an older version is known by nothing else.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn the_same_goes_for_a_session_of_an_older_version() {
    let f = Fixture::new();
    let first = started(&f, "first");
    f.ok(&["session", "close", "one"]);
    gone(&f, "one");
    let second = started(&f, "second");
    older::age(&f, "one");
    let args = ["session", "attach", "one", "--reconnect", "--only", &first];
    assert_eq!(refused(&f, &args), "tako: one is another session now\n");
    let args = format!("session attach one --only {second} --reconnect ; :");
    let (mut p, _) = client(&f, &f, &args, "second");
    p.input(1, b"\x1c");
    p.output(1, "code=0");
}

/// It would join whatever has the name.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_server_that_does_not_look_at_the_identity_is_refused() {
    let f = Fixture::new();
    let server = listen(&f);
    server.set_nonblocking(false).unwrap();
    let args = ["session", "attach", "one", "--only", "1@2", "--reconnect"];
    std::thread::scope(|scope| {
        let said = scope.spawn(|| refused(&f, &args));
        let (mut s, _) = server.accept().unwrap();
        for (method, result) in [
            ("hello", json!({"version":1})),
            ("session.info", json!({"name":"one","pid":1,"created":2})),
        ] {
            let (_, _, data) = receive(&mut s);
            let request: Value = serde_json::from_slice(&data).unwrap();
            assert_eq!(request["method"], method);
            let answer = json!({"jsonrpc":"2.0","id":request["id"],"result":result});
            frame(&mut s, 0, 0, answer.to_string().as_bytes());
        }
        // It does not even ask.
        assert_eq!(s.read(&mut [0]).unwrap(), 0);
        let reason = "tako: the server does not offer attach.identity; update it\n";
        assert_eq!(said.join().unwrap(), reason);
    });
}

#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn an_identity_has_two_numbers() {
    let f = Fixture::new();
    f.ok(&["server", "start"]);
    for wrong in ["", "12", "12@", "@12", "a@b", "-1@5", "1@2@3"] {
        let said = refused(&f, &["session", "attach", "one", "--only", wrong]);
        assert_eq!(said, "tako: expected --only PID@CREATED\n", "{wrong}");
    }
    let said = refused(&f, &["session", "attach", "one", "--only"]);
    assert!(said.contains("tako session attach NAME"));
}

#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_server_is_stopped_by_its_pid() {
    let f = Fixture::new();
    let status: Value = serde_json::from_str(&f.ok(&["server", "start"])).unwrap();
    let pid = status["pid"].to_string();
    let said = format!("tako: another server runs, with pid {pid}\n");
    assert_eq!(refused(&f, &["server", "stop", "--pid", "1"]), said);
    let still: Value = serde_json::from_str(&f.ok(&["server", "status"])).unwrap();
    assert_eq!(still["pid"], status["pid"]);
    f.ok(&["server", "stop", "--pid", &pid]);
    let said = "tako: broker not running\n";
    assert_eq!(refused(&f, &["server", "stop", "--pid", &pid]), said);
}
