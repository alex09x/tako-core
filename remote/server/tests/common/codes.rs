// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

//! A program decides by the code of a refusal. Each has to mean what the
//! table in docs/draft-panasenko-terminal-remote-protocol-00.md says.
use super::peer::*;
use super::*;

/// The code of a refusal that has changed nothing.
fn code(p: &mut Peer, n: u32, method: &str, params: Value) -> String {
    let refusal = p.refused(n, method, params);
    assert_eq!(refusal["effects"], "none", "{method}: {refusal}");
    refusal["code"].as_str().unwrap().to_owned()
}

/// The code of the error that ends a connection.
fn fatal(p: &mut Peer, payload: &[u8]) -> String {
    frame(&mut p.s, 0, 0, payload);
    let error = p.event(0, "connection.error");
    error["data"]["code"].as_str().unwrap().to_owned()
}

#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_malformed_request_is_told_from_an_unknown_one() {
    let f = Fixture::new();
    let id = echo(&f, "one");
    let mut p = Peer::new(&f);
    // A refused request has used its stream, too.
    for (n, method) in [
        (0, "session.info"),
        (0, "session.snapshot"),
        (0, "session.close"),
        (0, "session.signal"),
        (0, "session.create"),
        (1, "session.attach"),
        (2, "session.run"),
        (3, "session.view"),
    ] {
        let params = json!({"name":"a b","argv":["/bin/cat"],"size":SIZE,"sessionId":id});
        let code = code(&mut p, n, method, params);
        assert_eq!(code, "invalid_request", "{method}");
    }
    let (one, two) = (json!({"name":"one"}), json!({"name":"two"}));
    let relative = json!({"name":"two","argv":["/bin/cat"],"cwd":"tmp"});
    let nothing = json!({"name":"two","argv":[],"size":SIZE});
    for (n, method, params, expected) in [
        (0, "session.infos", one, "unknown_method"),
        (0, "session.info", two, "session_not_found"),
        (0, "session.create", relative, "invalid_request"),
        (4, "session.run", nothing, "invalid_request"),
    ] {
        assert_eq!(code(&mut p, n, method, params), expected, "{method}");
    }
    assert_eq!(fatal(&mut p, b"no JSON"), "invalid_request");

    // The base protocol makes a file name of it.
    let mut old = Peer::raw(&f);
    old.ok(0, "hello", json!({"version":1}));
    let params = json!({"name":"a/../../b","size":SIZE});
    let error = old.call(1, "session.attach", params)["error"].take();
    assert_eq!(error["message"], "invalid session name");
}

#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_stream_that_has_ended_makes_room_for_another() {
    let f = Fixture::new();
    let id = echo(&f, "one");
    let mut p = Peer::new(&f);
    let view = json!({"name":"one","sessionId":id});
    for n in 1..=32 {
        p.ok(n, "session.view", view.clone());
    }
    for (n, expected) in [
        (0, "invalid_request"),
        (5, "invalid_request"),
        (33, "limit_exceeded"),
    ] {
        assert_eq!(code(&mut p, n, "session.view", view.clone()), expected);
    }
    // At once: the client has seen the END, and that is all it can wait for.
    for n in 1..=32 {
        frame(&mut p.s, n, 4, &[]);
        p.ended(n);
        p.ok(33 + n, "session.view", view.clone());
    }
}

/// It may have done all of its work.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_program_that_ends_at_once_may_have_run() {
    let f = Fixture::new();
    f.ok(&["server", "start"]);
    let mut p = Peer::new(&f);
    for i in 0..5 {
        let done = f.0.join(format!("done{i}"));
        let script = format!("echo > {}", done.display());
        let params = json!({"name":format!("s{i}"),"argv":["/bin/sh","-c",script]});
        let error = p.call(0, "session.create", params)["error"].take();
        let told = error.is_null() || error["data"]["effects"] == "unknown";
        assert!(told, "{error}");
        cli::wait("the program", || done.exists());
    }
}

/// The runtime says that it has failed, or there is no session although it
/// says that there is one.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_late_failure_does_not_pass_for_no_effect() {
    let f = Fixture::new();
    f.ok(&["server", "start"]);
    let mut p = Peer::new(&f);
    let runtime = f.0.join("tako-session");
    for status in [1, 0] {
        fs::remove_file(&runtime).unwrap();
        // Another process writes it. A child that a different test starts right
        // now would have the file open as well, and Linux runs no program that
        // is open for writing.
        let script = format!("printf '#!/bin/sh\\nexit {status}\\n' > $0; chmod 755 $0");
        let mut shell = Command::new("/bin/sh");
        let written = shell.args(["-c", &script]).arg(&runtime).status().unwrap();
        assert!(written.success());
        let params = json!({"name":"one","argv":["/bin/cat"]});
        let error = p.call(0, "session.create", params)["error"].take();
        assert_eq!(error["data"]["effects"], "unknown", "{error}");
    }
}

/// A layout with so many splits, each inside the one before.
fn nested(depth: usize, ratio: f64) -> Value {
    let view = |i: usize| json!({"view":{"id":format!("p{i}"),"session":format!("s{i}")}});
    let root = (1..=depth).fold(view(0), |left, i| {
        json!({"split":{"direction":"vertical","ratio":ratio,"left":left,"right":view(i)}})
    });
    let pane = |i| {
        json!({"id":format!("p{i}"),"rect":[0,0,1,1],"zOrder":0,
            "mode":"normal","restoreMode":"normal"})
    };
    let panes: Vec<_> = (0..=depth).map(pane).collect();
    json!({"version":1,"windows":[{"frame":[0,0,1,1],"selectedTab":0,
        "tabs":[{"id":"t","root":root,"panes":panes,"tiled":[]}]}]})
}

#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_wrong_layout_is_told_from_one_that_is_too_large() {
    let f = Fixture::new();
    f.ok(&["server", "start"]);
    let mut p = Peer::new(&f);
    let mut large = nested(1, 0.5);
    large["note"] = json!("x".repeat(768 * 1024));
    for (base, layout, expected) in [
        (json!("0"), nested(1, 0.5), "invalid_request"),
        (json!(0), nested(1, 2.0), "invalid_request"),
        (json!(0), json!(null), "invalid_request"),
        (json!(0), large, "limit_exceeded"),
        (json!(7), nested(1, 0.5), "conflict"),
    ] {
        let params = json!({"base":base,"layout":layout});
        assert_eq!(code(&mut p, 0, "layout.set", params), expected);
    }
    // The draft promises so many. The parser stops a little behind them, and
    // then nobody can tell any more which request it was.
    let set = |base: u64, layout: Value| json!({"base":base,"layout":layout});
    let deep = set(0, nested(50, 0.5));
    assert_eq!(p.ok(0, "layout.set", deep)["revision"], 1);
    let params = set(1, nested(60, 0.5));
    let deeper = json!({"jsonrpc":"2.0","id":99,"method":"layout.set","params":params});
    let code = fatal(&mut p, deeper.to_string().as_bytes());
    assert_eq!(code, "invalid_request");
}
