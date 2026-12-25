// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

//! Whether a session joins characters to grapheme clusters (mode 2027).
use super::cli::gone;
use super::peer::*;
use super::*;
use std::process::Stdio;

const PROGRAM: &str = "echo width=$TAKO_GRAPHEME_WIDTH.; sleep 60";

/// The setting that the program in session "one" has, and whether the mode is
/// on in a restore. The session is closed then.
fn width(f: &Fixture) -> (String, bool) {
    let mut p = Peer::new(f);
    let id = p.ok(0, "session.info", json!({"name":"one"}))["sessionId"].take();
    p.ok(1, "session.view", json!({"name":"one","sessionId":id}));
    p.output(1, "width=");
    p.ok(2, "session.view", json!({"name":"one","sessionId":id}));
    p.event(2, "session.ready");
    let restore = String::from_utf8(p.pending(2)).unwrap();
    let setting = restore.split_once("width=").unwrap().1;
    let setting = setting.split_once('.').unwrap().0.to_owned();
    let is = |state| restore.contains(&format!("\x1b[?2027{state}"));
    assert_ne!(is('h'), is('l'), "{restore:?}");
    close(f, &mut p, "one");
    (setting, is('h'))
}

fn close(f: &Fixture, p: &mut Peer, name: &str) {
    p.ok(0, "session.close", json!({"name":name}));
    gone(f, name);
}

#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_session_joins_characters_like_the_terminal_of_its_creator() {
    let f = Fixture::new();
    f.ok(&["server", "start"]);
    let mut p = Peer::new(&f);
    let argv = ["/bin/sh", "-c", PROGRAM];
    let mut params = json!({"name":"one","argv":argv});
    for (clusters, setting) in [
        (Value::Null, ""),
        (json!(true), ""),
        (json!(false), "legacy"),
    ] {
        params["graphemeClusters"] = clusters;
        p.ok(0, "session.create", params.clone());
        assert_eq!(width(&f), (setting.to_owned(), setting.is_empty()));
    }
    params["graphemeClusters"] = json!("no");
    let refused = p.refused(0, "session.create", params);
    assert_eq!(refused["code"], "invalid_request");
}

/// Before its program prints anything. A program that was run gets no word in
/// its output, which can go to a file.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_silent_session_tells_its_width_too() {
    let f = Fixture::new();
    f.ok(&["server", "start"]);
    let size = json!({"rows":24,"columns":80});
    for (clusters, mode) in [(true, "\x1b[?2027h"), (false, "\x1b[?2027l")] {
        let mut p = Peer::new(&f);
        let params = json!({"argv":["/bin/sleep","60"],"graphemeClusters":clusters,"size":size});
        let named = |name: &str| {
            let mut params = params.clone();
            params["name"] = json!(name);
            params
        };
        p.ok(0, "session.create", named("one"));
        p.ok(1, "session.run", named("two"));
        p.event(1, "session.ready");
        assert_eq!(p.pending(1), b"");
        for (stream, name) in [(2, "one"), (3, "two")] {
            let id = p.ok(0, "session.info", json!({"name":name}))["sessionId"].take();
            p.ok(stream, "session.view", json!({"name":name,"sessionId":id}));
            p.event(stream, "session.ready");
            let restore = String::from_utf8(p.pending(stream)).unwrap();
            assert!(restore.contains(mode), "{name}: {restore:?}");
            frame(&mut p.s, stream, 4, &[]);
            p.ended(stream);
        }
        // Without the extensions nothing says where the restore ends.
        let mut old = Peer::raw(&f);
        old.ok(0, "hello", json!({"version":1}));
        old.ok(1, "session.attach", json!({"name":"one","size":SIZE}));
        old.output(1, mode);
        for name in ["one", "two"] {
            close(&f, &mut p, name);
        }
    }
}

/// The server's own setting is not for the sessions of others.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_command_line_client_passes_the_width_of_its_terminal_on() {
    let f = Fixture::new();
    let tako = |args: &[&str], setting: Option<&str>| {
        let mut command = Command::new(f.0.join("tako"));
        command
            .env("TAKO_SERVER_DIR", f.0.join("run"))
            .env_remove("TAKO_GRAPHEME_WIDTH")
            .args(args);
        if let Some(setting) = setting {
            command.env("TAKO_GRAPHEME_WIDTH", setting);
        }
        command
    };
    let mut server = tako(&["server", "serve"], Some("legacy"))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let until = std::time::Instant::now() + Duration::from_secs(10);
    while UnixStream::connect(f.0.join("run/broker.sock")).is_err() {
        assert!(std::time::Instant::now() < until);
        std::thread::sleep(Duration::from_millis(10));
    }
    let create = ["session", "create", "one", "--", "/bin/sh", "-c", PROGRAM];
    for setting in [Some("legacy"), None] {
        let created = tako(&create, setting).output().unwrap();
        assert!(created.status.success(), "{created:?}");
        let expected = setting.unwrap_or_default().to_owned();
        assert_eq!(width(&f), (expected, setting.is_none()));
    }
    f.ok(&["server", "stop"]);
    server.wait().unwrap();
}
