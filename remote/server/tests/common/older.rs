// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

//! A session that an older version has started, behind today's broker.
use super::peer::*;
use super::*;
use std::net::Shutdown;
use std::os::unix::net::UnixListener;
use std::time::Instant;

/// The first request of protocol 4. An older runtime ignores these.
const NEW: u8 = 25;

/// Puts itself between the broker and the session's process, and withholds
/// the requests an older one would ignore.
fn age(f: &Fixture, name: &str) {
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
