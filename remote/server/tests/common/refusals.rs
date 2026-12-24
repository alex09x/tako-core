// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

//! What a client did not ask for, may not have, or must not be told.
use super::peer::*;
use super::*;
use std::time::Instant;

#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn nothing_new_reaches_a_client_that_did_not_offer_it() {
    let f = Fixture::new();
    let id = echo(&f, "one");
    let mut p = Peer::raw(&f);
    let hello = p.ok(0, "hello", json!({"version":1}));
    assert!(hello["enabled"].is_null() && hello["limits"].is_null());
    let view = json!({"name":"one","sessionId":id});
    let scope = json!({"scope":"server"});
    let takeover = json!({"name":"one","size":SIZE,"takeover":true,"sessionId":id});
    for (n, method, params) in [
        (1, "session.view", view),
        (0, "metadata.list", scope),
        (1, "session.attach", takeover),
    ] {
        // The error object of TRP 1 has only these two members.
        let error = p.call(n, method, params)["error"].take();
        assert_eq!(error.as_object().unwrap().len(), 2, "{error}");
        let message = error["message"].as_str().unwrap();
        assert!(message.contains("was not enabled"), "{message}");
    }

    let reply = p.ok(1, "session.attach", json!({"name":"one","size":SIZE}));
    let keys: Vec<_> = reply.as_object().unwrap().keys().collect();
    assert_eq!(keys, ["attached", "signal"]);
    p.input(1, b"plain\n");
    p.output(1, "<plain>");
    frame(&mut p.s, 1, 4, &[]);
    assert!(p.take(|(_, kind, _)| *kind == 4).is_empty());
    assert!(
        p.frames.iter().all(|(_, kind, _)| *kind != 0),
        "a notification"
    );

    // Offering a part does not enable what it depends on.
    let mut p = Peer::raw(&f);
    let offer = json!({"version":1,"features":["session.view","metadata.v1","future.v9"]});
    assert_eq!(p.ok(0, "hello", offer)["enabled"], json!(["metadata.v1"]));
    for (feature, needed) in [
        ("attach.resume", &["attach.ready", "session.id"][..]),
        ("attach.takeover", &["attach.ready", "session.id"]),
        ("session.view", &["attach.ready", "session.id"]),
        ("attach.lease", &["attach.ready"]),
        ("terminal.replies", &["attach.ready"]),
        ("terminal.modes", &["attach.ready"]),
    ] {
        for missing in needed {
            let offered: Vec<_> = ALL.iter().filter(|f| *f != missing).collect();
            let hello = Peer::raw(&f).ok(0, "hello", json!({"version":1,"features":offered}));
            let enabled = hello["enabled"].as_array().unwrap();
            assert!(
                !enabled.contains(&json!(feature)),
                "{feature} without {missing}"
            );
        }
    }
    let refusal = Peer::raw(&f).refused(0, "hello", json!({"version":2,"features":[]}));
    assert_eq!(refusal["code"], "unsupported_version");
    assert_eq!(refusal["versions"], json!([1]));
}

#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_session_id_is_checked_by_the_plain_attach_too() {
    let f = Fixture::new();
    let id = echo(&f, "one");
    let mut p = Peer::raw(&f);
    p.ok(0, "hello", json!({"version":1,"features":["session.id"]}));
    let other = "0123456789abcdef0123456789abcdef";
    for (id, code) in [
        (other, "session_replaced"),
        (&"0".repeat(32), "invalid_request"),
    ] {
        let wrong = json!({"name":"one","size":SIZE,"sessionId":id});
        assert_eq!(p.refused(1, "session.attach", wrong)["code"], code);
        let wrong = json!({"name":"one","sessionId":id});
        assert_eq!(p.refused(0, "session.close", wrong)["code"], code);
    }
    let right = json!({"name":"one","size":SIZE,"sessionId":id});
    let reply = p.ok(1, "session.attach", right);
    assert!(reply["ready"].is_null());
    p.input(1, b"mine\n");
    p.output(1, "<mine>");
}

#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_viewer_is_not_told_the_writers_place() {
    let f = Fixture::new();
    let id = echo(&f, "one");
    let (mut w, mut v) = (Peer::new(&f), Peer::new(&f));
    let writer = w.ok(1, "session.attach", json!({"name":"one","size":SIZE}));
    let seen = v.ok(1, "session.view", json!({"name":"one","sessionId":id}));
    w.event(1, "session.ready");
    frame(&mut w.s, 1, 3, &[24, 0, 90, 0, 0, 0, 0, 0]);
    let again = v.event(1, "session.restore");
    let row = v.ok(0, "session.info", json!({"name":"one"}));
    for told in [&seen, &again, &row] {
        for member in ["epoch", "sameWriter", "inputOffset"] {
            assert!(told[member].is_null(), "{member} in {told}");
        }
    }
    let epoch = writer["epoch"].as_str().unwrap();
    assert!(
        ![&seen, &again, &row]
            .iter()
            .any(|v| v.to_string().contains(epoch))
    );
}

#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_replaced_run_reports_no_exit_code_and_does_not_wait() {
    let f = Fixture::new();
    f.ok(&["server", "start"]);
    let (mut a, mut b) = (Peer::new(&f), Peer::new(&f));
    let argv = json!(["/bin/sh", "-c", "sleep 60"]);
    a.ok(
        1,
        "session.run",
        json!({"name":"one","argv":argv,"size":SIZE}),
    );
    let row = b.ok(0, "session.info", json!({"name":"one"}));
    let take = json!({"name":"one","sessionId":row["sessionId"],"size":SIZE,"takeover":true});
    b.ok(1, "session.attach", take);
    let taken = Instant::now();
    assert_eq!(a.ended(1), (json!({"reason":"superseded"}), vec![]));
    assert!(taken.elapsed() < Duration::from_secs(1));
}

/// A stopped process that goes on again, whatever becomes of the test.
struct Stopped(i32);

impl Drop for Stopped {
    fn drop(&mut self) {
        // SAFETY: only continues the daemon this test started.
        unsafe { libc::kill(self.0, libc::SIGCONT) };
    }
}

#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn input_a_stuck_session_does_not_take_ends_the_stream() {
    let f = Fixture::new();
    echo(&f, "one");
    let mut p = Peer::new(&f);
    p.ok(1, "session.attach", json!({"name":"one","size":SIZE}));
    p.event(1, "session.ready");
    // The broker gives up after five seconds without progress, and a write
    // may take a part of its data first.
    p.s.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    let program = p.ok(0, "session.info", json!({"name":"one"}))["pid"].take();
    let ps = Command::new("ps")
        .args(["-o", "ppid=", "-p", &program.to_string()])
        .output()
        .unwrap();
    let daemon: i32 = String::from_utf8_lossy(&ps.stdout).trim().parse().unwrap();
    assert!(daemon > 1);
    // SAFETY: the daemon this test started.
    assert_eq!(unsafe { libc::kill(daemon, libc::SIGSTOP) }, 0);
    let stopped = Stopped(daemon);
    // More than any system keeps for a socket nobody reads.
    for _ in 0..200 {
        p.input(1, &[b'x'; 65536]);
    }
    let reason = p.ended(1).0;
    // Nothing else gets an answer either, and later it may.
    let refusal = p.refused(0, "session.info", json!({"name":"one"}));
    drop(stopped);
    assert_eq!(reason["reason"], "service_interruption");
    assert_eq!(refusal["code"], "unavailable");
    assert_eq!(refusal["retriable"], true);
    // The rest of the connection goes on.
    p.ok(0, "connection.ping", json!({}));
}

#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_terminal_without_a_mode_in_use_is_refused_before_anything_changes() {
    let f = Fixture::new();
    let script = "stty -echo; printf '\\033[>1u\\033[?2004h\\033[?1006h'; echo up; \
        while read l; do stty size; done";
    f.ok(&["session", "create", "one", "--", "/bin/sh", "-c", script]);
    let (mut writer, mut p) = (Peer::new(&f), Peer::new(&f));
    let id = p.ok(0, "session.info", json!({"name":"one"}))["sessionId"].take();
    let named = json!({"rows":24,"columns":80});
    writer.ok(1, "session.attach", json!({"name":"one","size":named}));
    writer.event(1, "session.ready");
    writer.output(1, "up");
    // Even a takeover: the writer has to survive a refusal.
    let mut params = json!({"name":"one","sessionId":id,"takeover":true,
        "size":{"rows":30,"columns":100},"modes":["bracketed-paste","later"]});
    let refusal = p.refused(1, "session.attach", params.clone());
    assert_eq!(refusal["code"], "unsupported_modes");
    // SGR reports are on, but nothing reports the mouse.
    assert_eq!(refusal["missing"], json!(["kitty-keyboard"]));
    assert_eq!(refusal["effects"], "none");
    writer.input(1, b"\n");
    writer.output(1, "24 80");
    for bad in [json!("bracketed-paste"), json!([1])] {
        params["modes"] = bad;
        let refusal = p.refused(1, "session.attach", params.clone());
        assert_eq!(refusal["code"], "invalid_request");
    }
    params["modes"] = json!(["kitty-keyboard", "bracketed-paste"]);
    let reply = p.ok(1, "session.attach", params.clone());
    assert_eq!(
        (&reply["rows"], &reply["columns"]),
        (&json!(30), &json!(100))
    );
    assert_eq!(writer.ended(1).0, json!({"reason":"superseded"}));
    // A client that does not say what its terminal can do is let in.
    params.as_object_mut().unwrap().remove("modes");
    writer.ok(2, "session.attach", params);
}
