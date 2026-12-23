// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

//! A session that an older version has started, behind today's broker, and a
//! server that is older itself.
use super::cli::{client, wait};
use super::lost::{FULL, cut, host, mend, rows};
use super::peer::*;
use super::stalled::{START, joining, listen, ready, typed};
use super::*;
use std::net::Shutdown;
use std::os::unix::net::UnixListener;
use std::time::Instant;

/// The first request of protocol 4. An older runtime ignores these.
const NEW: u8 = 25;

/// Puts itself between the broker and the session's process, and withholds
/// the requests an older one would ignore.
pub fn age(f: &Fixture, name: &str) {
    let path = f.0.join("run/s").join(name);
    let real = f.0.join("real");
    fs::rename(&path, &real).unwrap();
    let listener = UnixListener::bind(&path).unwrap();
    std::thread::spawn(move || {
        for broker in listener.incoming().map_while(Result::ok) {
            let Ok(session) = UnixStream::connect(&real) else {
                return;
            };
            let (mut from, mut to) = (session.try_clone().unwrap(), broker.try_clone().unwrap());
            std::thread::spawn(move || {
                let _ = std::io::copy(&mut from, &mut to);
                let _ = to.shutdown(Shutdown::Both);
            });
            std::thread::spawn(move || {
                let _ = pass(broker, &session);
                let _ = session.shutdown(Shutdown::Both);
            });
        }
    });
}

fn pass(mut from: UnixStream, mut to: &UnixStream) -> std::io::Result<()> {
    loop {
        let mut frame = vec![0; 8];
        from.read_exact(&mut frame)?;
        let len = u32::from_le_bytes(frame[1..5].try_into().unwrap());
        frame.resize(8 + len as usize, 0);
        from.read_exact(&mut frame[8..])?;
        if frame[0] < NEW {
            to.write_all(&frame)?;
        }
    }
}

/// It has no id to tell them apart.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_later_session_with_the_name_of_an_older_one_is_not_shown() {
    let (desk, f) = (Fixture::new(), host(FULL));
    age(&f, "one");
    let attach = "remote attach box one --reconnect";
    let (mut p, _) = client(&desk, &f, attach, "*");
    cut(&f, "down");
    f.ok(&["session", "close", "one"]);
    fs::remove_file(f.0.join("run/s/one")).unwrap();
    let script = "echo another; sleep 60";
    f.ok(&["session", "create", "one", "--", "/bin/sh", "-c", script]);
    mend(&f, "down");
    p.output(1, "code=1");
    wait("the last row", || {
        rows(&desk).last().is_some_and(|row| row.starts_with('+'))
    });
    let rows = rows(&desk);
    let said = "tako: session replaced; reconnect refused".to_owned();
    assert!(
        rows.contains(&said) && !rows.contains(&"another".to_owned()),
        "{rows:?}"
    );
}

/// It would refuse to type them again.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn keys_that_an_older_server_has_not_got_are_lost() {
    let (desk, f) = (Fixture::new(), Fixture::new());
    let server = listen(&f);
    let args = format!("{START}session attach one --reconnect ; :");
    let (mut p, _) = client(&desk, &f, &args, "go");
    let (s, _) = joining(&server, &[], "session.attach");
    p.input(1, b"early");
    p.event(1, "session.accepted");
    std::thread::sleep(Duration::from_millis(100));
    drop(s);
    let (mut s, answer) = joining(&server, &[], "session.attach");
    s.write_all(&answer).unwrap();
    frame(&mut s, 1, 2, b"screen");
    p.output(1, "screen");
    p.input(1, b"\x1c");
    p.output(1, "code=0");
    let lost = "tako: 5 typed bytes were lost with the connection";
    wait("the end", || rows(&desk).iter().any(|row| row == lost));
}

/// It does not tell what has arrived, so nothing waits for that.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_server_can_have_no_more_than_the_first_extension() {
    let (desk, f) = (Fixture::new(), Fixture::new());
    let server = listen(&f);
    let args = format!("{START}session attach one --reconnect ; :");
    let (mut p, _) = client(&desk, &f, &args, "go");
    let mut last = None;
    for _ in 0..2 {
        drop(last.take());
        let (mut s, answer) = joining(&server, &["attach.ready"], "session.attach");
        s.write_all(&answer).unwrap();
        frame(&mut s, 1, 2, b"screen");
        p.output(1, "screen");
        ready(&mut s);
        // More than the input window that it has named.
        for _ in 0..9 {
            p.input(1, &[b'x'; 8192]);
            p.event(1, "session.accepted");
            assert_eq!(typed(&mut s, 8192), [b'x'; 8192]);
        }
        last = Some(s);
    }
    p.input(1, b"\x1c");
    p.output(1, "code=0");
}

#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn an_older_session_refuses_what_it_cannot_do_and_stays_as_it_was() {
    let f = Fixture::new();
    // Prints every size it gets.
    let script = "trap 'stty size' WINCH; echo up; while :; do sleep 0.05; done";
    f.ok(&["session", "create", "one", "--", "/bin/sh", "-c", script]);
    let screen = || f.ok(&["session", "snapshot", "one"]);
    let until = Instant::now() + Duration::from_secs(10);
    while !screen().contains("up") {
        assert!(Instant::now() < until, "{}", screen());
    }
    age(&f, "one");
    let mut p = Peer::new(&f);
    let row = p.ok(0, "session.info", json!({"name":"one"}));
    assert!(row["sessionId"].is_null() && row["pid"].is_u64(), "{row}");
    let plain = json!({"name":"one","size":{"rows":30,"columns":100}});
    let id = json!("0123456789abcdef0123456789abcdef");
    for (key, value) in [
        ("sessionId", id.clone()),
        ("lease", json!(60)),
        ("replies", json!("session")),
        ("terminal", json!({"dark":true})),
        // Even a terminal that has none of the modes must not be let in
        // unchecked, and nobody can check.
        ("modes", json!([])),
        ("modes", json!(["bracketed-paste"])),
    ] {
        let mut params = plain.clone();
        params[key] = value;
        let refusal = p.refused(1, "session.attach", params);
        assert_eq!(refusal["code"], "unsupported_by_session", "{key}");
        assert_eq!(refusal["effects"], "none", "{key}");
    }
    let view = json!({"name":"one","sessionId":id});
    let refusal = p.refused(1, "session.view", view);
    assert_eq!(refusal["code"], "unsupported_by_session");
    let said = "tako: the session runs an older version; it can only be attached\n";
    for args in [
        &["view", "one"][..],
        &["attach", "one", "--takeover"],
        &["attach", "one", "--reconnect", "--resend"],
    ] {
        let end = f.command(&[&["session"], args].concat());
        assert_eq!(String::from_utf8(end.stderr).unwrap(), said, "{args:?}");
    }
    std::thread::sleep(Duration::from_millis(300));
    assert!(!screen().contains("30 100"), "{}", screen());

    // Reports about the input are a convenience: it works without them.
    let mut params = plain;
    params["accepted"] = json!(true);
    let reply = p.ok(1, "session.attach", params);
    assert_eq!(reply["ready"], false);
    assert!(reply["epoch"].is_null(), "{reply}");
    p.output(1, "30 100");
}
