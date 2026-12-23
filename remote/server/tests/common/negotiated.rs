// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

//! The extensions a client enables in hello, over real sessions.
use super::peer::*;
use super::*;
use std::time::Instant;

#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_lost_connection_resumes_at_the_exact_byte() {
    let f = Fixture::new();
    let id = echo(&f, "one");
    let mut a = Peer::new(&f);
    let first = a.ok(
        1,
        "session.attach",
        json!({"name":"one","sessionId":id,"size":SIZE,"accepted":true}),
    );
    assert_eq!(
        (&first["ready"], &first["restore"]),
        (&json!(true), &json!("full"))
    );
    let start = number(&a.event(1, "session.ready")["offset"]);
    assert!(
        String::from_utf8_lossy(&a.pending(1)).contains("up"),
        "restored"
    );
    a.input(1, b"first\n");
    let seen = start + a.output(1, "<first>\r\n").len() as u64;
    assert_eq!(number(&a.event(1, "session.accepted")["offset"]), 6);

    // Another client cannot get in, and cannot pretend to be this one.
    let mut b = Peer::new(&f);
    let plain = json!({"name":"one","size":SIZE});
    let busy = b.refused(1, "session.attach", plain.clone());
    assert_eq!(
        (&busy["code"], &busy["retriable"]),
        (&json!("session_busy"), &json!(true))
    );
    assert_eq!(busy["effects"], "none");
    // The old protocol is kept out the same way.
    let mut old = Peer::raw(&f);
    old.ok(0, "hello", json!({"version":1}));
    old.refused(1, "session.attach", plain);

    // The connection is still open on the server's side; the client is back.
    a.input(1, b"second\n");
    std::thread::sleep(Duration::from_millis(300));
    let resume = json!({"epoch":first["epoch"],"outputOffset":seen.to_string()});
    let mut back = json!({"name":"one","sessionId":id,"size":SIZE,"resume":resume});
    let again = b.ok(1, "session.attach", back.clone());
    assert_eq!(again["restore"], "delta");
    assert_eq!(
        (&again["sameWriter"], &again["inputOffset"]),
        (&json!(true), &json!("13"))
    );
    let now = number(&b.event(1, "session.ready")["offset"]);
    assert_eq!(b.pending(1), b"<second>\r\n");
    assert_eq!(now, seen + 10);
    assert_eq!(a.ended(1), (json!({"reason":"superseded"}), vec![]));

    // Somebody else took over meanwhile: the first client must not get in.
    let mut c = Peer::new(&f);
    let take = json!({"name":"one","sessionId":id,"size":SIZE,"takeover":true});
    c.ok(1, "session.attach", take);
    back["resume"]["epoch"] = again["epoch"].clone();
    assert_eq!(a.refused(2, "session.attach", back)["code"], "session_busy");
    assert_eq!(b.ended(1).0["reason"], "superseded");
    frame(&mut c.s, 1, 4, &[]);
    assert_eq!(c.ended(1).0["reason"], "detached");
}

/// The appendix of docs/draft-panasenko-terminal-remote-protocol-00.md.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn the_example_in_the_draft_is_what_happens() {
    let f = Fixture::new();
    let id = echo(&f, "one");
    std::thread::sleep(Duration::from_millis(200));
    let offer = json!({"version":1,"features":["attach.ready","attach.resume","session.id"]});
    let mut a = Peer::raw(&f);
    let hello = a.ok(0, "hello", offer.clone());
    assert_eq!(hello["enabled"], offer["features"]);
    assert_eq!(hello["limits"]["inputWindow"], 262144);
    let mut params = json!({"name":"one","sessionId":id,"size":SIZE,"accepted":true});
    let first = a.ok(1, "session.attach", params.clone());
    let expected = json!({"attached":"one","ready":true,"restore":"full","rows":24,"columns":80,
        "epoch":first["epoch"],"sameWriter":false,"inputOffset":"0","sessionId":id,"signal":{}});
    assert_eq!(first, expected);
    assert_eq!(a.event(1, "session.ready"), json!({"offset":"4"}));
    a.pending(1);
    a.input(1, b"one\n");
    assert_eq!(a.event(1, "session.accepted"), json!({"offset":"4"}));
    assert_eq!(a.output(1, "\r\n"), b"<one>\r\n");
    a.input(1, b"two\n");
    std::thread::sleep(Duration::from_millis(200));
    drop(a);

    let mut b = Peer::raw(&f);
    b.ok(0, "hello", offer);
    params["resume"] = json!({"epoch":first["epoch"],"outputOffset":"11"});
    let again = b.ok(1, "session.attach", params);
    assert_eq!(
        (&again["restore"], &again["sameWriter"]),
        (&json!("delta"), &json!(true))
    );
    assert_eq!(again["inputOffset"], "8");
    assert_eq!(b.event(1, "session.ready"), json!({"offset":"18"}));
    assert_eq!(b.pending(1), b"<two>\r\n");
}

#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn viewers_see_everything_and_change_nothing() {
    let f = Fixture::new();
    let id = echo(&f, "one");
    let mut v = Peer::new(&f);
    let seen = v.ok(1, "session.view", json!({"name":"one","sessionId":id}));
    assert_eq!((&seen["rows"], &seen["columns"]), (&json!(24), &json!(80)));
    v.event(1, "session.ready");
    let mut w = Peer::new(&f);
    let bigger = json!({"name":"one","sessionId":id,"size":[30,0,100,0,0,0,0,0]});
    w.ok(1, "session.attach", bigger);
    w.event(1, "session.ready");
    let again = v.event(1, "session.restore");
    assert_eq!(
        (&again["rows"], &again["columns"]),
        (&json!(30), &json!(100))
    );
    v.event(1, "session.ready");
    w.input(1, b"shared\n");
    w.output(1, "<shared>");
    v.output(1, "<shared>");
    let row = v.ok(0, "session.info", json!({"name":"one"}));
    assert_eq!((&row["viewers"], &row["writer"]), (&json!(1), &json!(true)));
    v.ok(
        0,
        "session.signal",
        json!({"name":"one","status":"working"}),
    );
    assert_eq!(v.event(1, "session.signal")["status"], "working");
    assert_eq!(w.event(1, "session.signal")["status"], "working");
    // Typing is not part of watching: the stream ends, nothing is typed.
    v.input(1, b"from-viewer\n");
    assert_eq!(v.ended(1).0["reason"], "protocol_error");
    w.input(1, b"last\n");
    let text = String::from_utf8_lossy(&w.output(1, "<last>")).into_owned();
    assert!(!text.contains("from-viewer"), "{text}");
}

#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_replaced_session_is_never_touched_by_its_old_id() {
    let f = Fixture::new();
    let old = echo(&f, "one");
    let mut p = Peer::new(&f);
    p.ok(0, "session.close", json!({"name":"one","sessionId":old}));
    let until = Instant::now() + Duration::from_secs(5);
    while p.call(0, "session.info", json!({"name":"one"}))["error"].is_null() {
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(20));
    }
    let gone = p.refused(0, "session.close", json!({"name":"one","sessionId":old}));
    assert_eq!(gone["code"], "session_not_found");
    let new = echo(&f, "one");
    assert_ne!(old, new);
    let scope = json!({"name":"one","sessionId":old});
    let change = json!({"key":"example.org/a","base":null,"value":""});
    let resume = json!({"epoch":"1","outputOffset":"0"});
    for (n, method, params) in [
        (0, "session.close", scope.clone()),
        (1, "session.view", scope.clone()),
        (
            0,
            "metadata.apply",
            json!({"scope":scope,"changes":[change]}),
        ),
        (
            1,
            "session.attach",
            json!({"name":"one","sessionId":old,"size":SIZE,"resume":resume}),
        ),
    ] {
        let refusal = p.refused(n, method, params);
        assert_eq!(refusal["code"], "session_replaced", "{method}");
        assert_eq!(refusal["retriable"], false);
    }
    assert_eq!(
        p.ok(0, "session.info", json!({"name":"one"}))["sessionId"],
        new
    );
}

#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_silent_client_loses_its_lease_and_a_speaking_one_does_not() {
    let f = Fixture::new();
    let id = echo(&f, "one");
    let mut p = Peer::new(&f);
    let params = json!({"name":"one","sessionId":id,"size":SIZE,"lease":5});
    p.ok(1, "session.attach", params);
    for _ in 0..3 {
        std::thread::sleep(Duration::from_secs(2));
        p.ok(0, "connection.ping", json!({}));
    }
    let silent = Instant::now();
    assert_eq!(p.ended(1).0["reason"], "lease_expired");
    assert!(
        silent.elapsed() > Duration::from_secs(4),
        "{:?}",
        silent.elapsed()
    );
    p.ok(2, "session.attach", json!({"name":"one","size":SIZE}));
    let zero = json!({"name":"one","size":SIZE,"lease":0});
    assert_eq!(
        p.refused(3, "session.attach", zero)["code"],
        "invalid_request"
    );
}

#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_slow_reader_still_gets_every_reply() {
    let f = Fixture::new();
    f.ok(&[
        "session",
        "create",
        "one",
        "--",
        "/usr/bin/yes",
        "0123456789",
    ]);
    let mut p = Peer::new(&f);
    p.ok(1, "session.attach", json!({"name":"one","size":SIZE}));
    // Reads nothing until everything between the program and it is full.
    std::thread::sleep(Duration::from_secs(1));
    for id in 1000..1020 {
        let ping = json!({"jsonrpc":"2.0","id":id,"method":"connection.ping","params":{}});
        frame(&mut p.s, 0, 0, ping.to_string().as_bytes());
    }
    std::thread::sleep(Duration::from_millis(500));
    let mut next = 1000;
    while next < 1020 {
        let (stream, kind, data) = receive(&mut p.s);
        if (stream, kind) == (0, 0) {
            let reply: Value = serde_json::from_slice(&data).unwrap();
            assert_eq!((&reply["id"], &reply["result"]), (&json!(next), &json!({})));
            next += 1;
        }
    }
}

#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn exits_are_told_apart_and_kept_when_asked() {
    let f = Fixture::new();
    f.ok(&["server", "start"]);
    let mut p = Peer::new(&f);
    let run = |script: &str| json!({"name":"one","argv":["/bin/sh","-c",script],"size":SIZE});
    p.ok(1, "session.run", run("exit 37"));
    let (reason, exit) = p.ended(1);
    assert_eq!(reason, json!({"reason":"exited","code":37}));
    assert_eq!(exit, [37]);

    let retain = json!({"seconds":60,"screen":true});
    let argv = json!(["/bin/sh", "-c", "echo last-words; kill -9 $$"]);
    p.ok(
        0,
        "session.create",
        json!({"name":"two","argv":argv,"retain":retain}),
    );
    let until = Instant::now() + Duration::from_secs(5);
    let row = loop {
        let row = p.ok(0, "session.info", json!({"name":"two"}));
        if !row["exit"].is_null() {
            break row;
        }
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(20));
    };
    assert_eq!(row["exit"], json!({"signal":9}));
    let view = json!({"name":"two","sessionId":row["sessionId"]});
    p.ok(2, "session.view", view.clone());
    p.event(2, "session.ready");
    let text = String::from_utf8_lossy(&p.pending(2)).into_owned();
    assert!(text.contains("last-words"), "{text}");
    assert_eq!(p.ended(2).0, json!({"reason":"signaled","signal":9}));
    p.ok(0, "session.close", view);
}

#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn the_session_answers_queries_with_the_writers_colours() {
    let f = Fixture::new();
    // The program asks once after each of two keys.
    let ask = "stty min 1 time 0; dd bs=1 count=1 2>/dev/null; stty min 0 time 10; \
        printf '\\033]11;?\\007'; dd bs=99 count=1 2>/dev/null | od -An -tx1 | tr -d ' \\n'";
    let script = format!("stty raw -echo; echo up; {ask}; {ask}; echo .");
    f.ok(&["session", "create", "one", "--", "/bin/sh", "-c", &script]);
    let mut p = Peer::new(&f);
    let terminal = json!({"name":"test 1","background":"112233"});
    let params = json!({"name":"one","size":SIZE,"replies":"session","terminal":terminal});
    p.ok(1, "session.attach", params);
    p.event(1, "session.ready");
    p.input(1, b"x");
    let hex = |rgb: &str| -> String {
        let reply = format!("\x1b]11;rgb:{rgb}\x07");
        reply.bytes().map(|b| format!("{b:02x}")).collect()
    };
    p.output(1, &hex("1111/2222/3333"));
    let darker = json!({"terminal":{"background":"000000"}});
    assert_eq!(p.ok(1, "session.terminal", darker)["updated"], true);
    let bad = json!({"terminal":{"name":"a\u{1b}[c"}});
    assert_eq!(
        p.refused(1, "session.terminal", bad)["code"],
        "invalid_request"
    );
    p.input(1, b"x");
    p.output(1, &hex("0000/0000/0000"));
}
