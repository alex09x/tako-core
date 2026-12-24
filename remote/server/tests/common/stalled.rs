/*
 * tako-core — remote terminal sessions
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako-core
 * SPDX-License-Identifier: MIT
 */

//! A connection that stops in the middle of something. The user can type and
//! leave all the same. The test takes the place of the server.
use super::cli::{client, screen, wait};
use super::peer::Peer;
use super::*;
use std::io::ErrorKind::WouldBlock;
use std::os::unix::net::UnixListener;

const END: u8 = 4;
/// Tells that the client is about to start.
pub const START: &str = "printf go ; ";

/// Where the client looks for its server.
pub fn listen(f: &Fixture) -> UnixListener {
    let run = f.0.join("run");
    fs::create_dir(&run).unwrap();
    fs::set_permissions(&run, fs::Permissions::from_mode(0o700)).unwrap();
    let server = UnixListener::bind(run.join("broker.sock")).unwrap();
    server.set_nonblocking(true).unwrap();
    server
}

/// Takes a request for `method`. Returns its answer, not sent yet. The client
/// may ask about the session first.
pub fn asked(s: &mut UnixStream, method: &str, mut result: Value) -> Vec<u8> {
    let (n, _, data) = receive(s);
    let request: Value = serde_json::from_slice(&data).unwrap();
    let info = request["method"] == "session.info";
    let after = info.then(|| std::mem::replace(&mut result, json!({"sessionId":"11"})));
    assert!(info || request["method"] == method, "{request}");
    // Only a session with an id is resumed.
    let params = &request["params"];
    assert!(params["resume"].is_null() || params["sessionId"].is_string());
    let answer = json!({"jsonrpc":"2.0","id":request["id"],"result":result});
    let (mut to, mut from) = UnixStream::pair().unwrap();
    frame(&mut to, n, 0, answer.to_string().as_bytes());
    drop(to);
    let mut bytes = Vec::new();
    from.read_to_end(&mut bytes).unwrap();
    if let Some(result) = after {
        s.write_all(&bytes).unwrap();
        return asked(s, method, result);
    }
    bytes
}

fn connected(server: &UnixListener, features: &[&str]) -> (UnixStream, Vec<u8>) {
    connecting(server, features, 65_536)
}

/// The next connection, and the answer to its `hello`. The session holds this
/// much input that its program has not taken.
pub fn connecting(
    server: &UnixListener,
    features: &[&str],
    window: usize,
) -> (UnixStream, Vec<u8>) {
    let mut next = None;
    wait("a connection", || {
        next = match server.accept() {
            Ok((s, _)) => Some(s),
            Err(e) if e.kind() == WouldBlock => None,
            Err(e) => panic!("{e}"),
        };
        next.is_some()
    });
    let mut s = next.unwrap();
    s.set_nonblocking(false).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let hello = json!({"version":1,"enabled":features,"limits":{"inputWindow":window}});
    let answer = asked(&mut s, "hello", hello);
    (s, answer)
}

/// The client asks for the session. Returns the answer.
pub fn joining(server: &UnixListener, features: &[&str], method: &str) -> (UnixStream, Vec<u8>) {
    let (mut s, hello) = connected(server, features);
    s.write_all(&hello).unwrap();
    let attached = json!({"attached":"one","epoch":"1","ready":!features.is_empty(),
        "inputOffset":"0","restore":"screen","rows":24,"columns":80,"sameWriter":true});
    let answer = asked(&mut s, method, attached);
    (s, answer)
}

pub fn ready(s: &mut UnixStream) {
    let ready = json!({"jsonrpc":"2.0","method":"session.ready","params":{"offset":"0"}});
    frame(s, 1, 0, ready.to_string().as_bytes());
}

/// What the client has typed.
pub fn typed(s: &mut UnixStream, count: usize) -> Vec<u8> {
    let mut all = Vec::new();
    while all.len() < count {
        let (_, kind, data) = receive(s);
        assert_eq!(kind, 1);
        all.extend(data);
    }
    all
}

/// The client sends nothing of its own now.
fn silent(s: &mut UnixStream) {
    s.set_read_timeout(Some(Duration::from_millis(100)))
        .unwrap();
    assert!(s.read(&mut [0]).is_err());
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
}

/// Nothing of an answer, a part of its header, and a part of the rest. What the
/// user has typed first changes nothing.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn the_user_can_leave_before_there_is_an_answer() {
    for (command, method, sent, keys) in [
        ("attach", "session.attach", 0, ""),
        ("attach", "session.attach", 5, "ls"),
        ("view", "session.view", 40, ""),
    ] {
        let (desk, f) = (Fixture::new(), Fixture::new());
        let server = listen(&f);
        let args = format!("{START}session {command} one ; :");
        let (mut p, _) = client(&desk, &f, &args, "go");
        let (mut s, answer) = joining(&server, &peer::ALL, method);
        s.write_all(&answer[..sent]).unwrap();
        p.input(1, keys.as_bytes());
        std::thread::sleep(Duration::from_millis(100));
        p.input(1, b"\x1c");
        let end = String::from_utf8(p.output(1, "code=0")).unwrap();
        let told = end.contains("tako: 2 typed bytes were not sent");
        assert_eq!((told, end.contains("tako:")), (!keys.is_empty(), told));
    }
}

/// The same for a connection that has come back.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn the_user_can_leave_while_the_client_comes_back() {
    for (welcome, sent, keys) in [
        // Without a session it can only be meant for the client.
        (false, 40, &b"ls\r\x03"[..]),
        (true, 0, b"\x1c"),
        (true, 40, b"\x1c"),
    ] {
        let (desk, f) = (Fixture::new(), Fixture::new());
        let server = listen(&f);
        let args = format!("{START}session attach one --reconnect ; :");
        let (mut p, _) = client(&desk, &f, &args, "go");
        let (mut s, answer) = joining(&server, &peer::ALL, "session.attach");
        s.write_all(&answer).unwrap();
        ready(&mut s);
        frame(&mut s, 1, 2, b"shown");
        p.output(1, "shown");
        drop(s);
        let (mut s, mut answer) = connected(&server, &peer::ALL);
        if welcome {
            s.write_all(&answer).unwrap();
            answer = asked(&mut s, "session.attach", json!({"attached":"one"}));
        }
        s.write_all(&answer[..sent]).unwrap();
        p.input(1, keys);
        p.output(1, "code=0");
        let left = "shown\ntako: detached while the connection was down\ncode=0";
        assert!(screen(&desk, "two").contains(left));
    }
}

/// There is an answer, but the screen of the session does not come to its end.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn the_user_can_leave_before_the_session_is_ready() {
    for (command, method) in [
        ("attach one", "session.attach"),
        ("view one", "session.view"),
        ("run one -- it", "session.run"),
    ] {
        let (desk, f) = (Fixture::new(), Fixture::new());
        let server = listen(&f);
        let args = format!("{START}session {command} ; :");
        let (mut p, _) = client(&desk, &f, &args, "go");
        let (mut s, answer) = joining(&server, &peer::ALL, method);
        s.write_all(&answer).unwrap();
        frame(&mut s, 1, 2, b"first row");
        p.output(1, "first row");
        s.write_all(b"TR1\x02\0\0\0\x01\0\0\0\x0asecond").unwrap();
        p.input(1, b"typed");
        p.event(1, "session.accepted");
        std::thread::sleep(Duration::from_millis(100));
        silent(&mut s);
        p.input(1, b"\x1c");
        let end = String::from_utf8(p.output(1, "code=0")).unwrap();
        let told = end.contains("tako: 5 typed bytes were not sent");
        assert_eq!(told, method != "session.view");
        assert_eq!(end.contains("tako:"), told, "{end}");
        assert_eq!(receive(&mut s).1, END, "{method}");
    }
}

/// It has no key that leaves. Its end is the end of the stream, or of the
/// program's input: Ctrl+D ends a line first if there is one.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_pipe_is_read_when_the_session_is_ready() {
    for (command, method, sent) in [
        ("attach one", "session.attach", &b"typed"[..]),
        ("run one -- it", "session.run", b"typed\x04\x04"),
    ] {
        let (desk, f) = (Fixture::new(), Fixture::new());
        let server = listen(&f);
        fs::write(f.0.join("keys"), "typed").unwrap();
        let keys = format!("{}/keys", f.0.display());
        let args = format!("{START}session {command} < {keys} ; :");
        let (mut p, _) = client(&desk, &f, &args, "go");
        let (mut s, answer) = joining(&server, &peer::ALL, method);
        s.write_all(&answer).unwrap();
        frame(&mut s, 1, 2, b"screen");
        p.output(1, "screen");
        silent(&mut s);
        ready(&mut s);
        assert_eq!(typed(&mut s, sent.len()), sent);
        if method == "session.run" {
            // The end of the input is told once.
            silent(&mut s);
            frame(&mut s, 1, END, &[7]);
            p.output(1, "code=7");
        } else {
            // The client waits until the session's terminal has it.
            silent(&mut s);
            let taken =
                json!({"jsonrpc":"2.0","method":"session.accepted","params":{"offset":"5"}});
            frame(&mut s, 1, 0, taken.to_string().as_bytes());
            assert_eq!(receive(&mut s).1, END);
            p.output(1, "code=0");
        }
    }
}

/// Also Ctrl+C, which is for the program there, and a text with the character
/// of Ctrl+\ in it.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn what_is_typed_early_is_for_the_session() {
    // The second server does not report what it accepts, and the last one takes
    // everything at once.
    for features in [&peer::ALL[..], &["attach.ready"], &[]] {
        let (desk, f) = (Fixture::new(), Fixture::new());
        let server = listen(&f);
        let args = format!("{START}session attach one ; :");
        let (mut p, _) = client(&desk, &f, &args, "go");
        let (mut s, answer) = joining(&server, features, "session.attach");
        p.input(1, b"\x03");
        p.event(1, "session.accepted");
        std::thread::sleep(Duration::from_millis(100));
        p.input(1, b"sec\x1cond");
        p.event(1, "session.accepted");
        std::thread::sleep(Duration::from_millis(100));
        s.write_all(&answer).unwrap();
        frame(&mut s, 1, 2, b"screen");
        p.output(1, "screen");
        p.input(1, b"third");
        p.event(1, "session.accepted");
        std::thread::sleep(Duration::from_millis(100));
        if !features.is_empty() {
            // Not before the session can take it.
            silent(&mut s);
            ready(&mut s);
        }
        assert_eq!(typed(&mut s, 13), b"\x03sec\x1condthird");
        p.input(1, b"last");
        assert_eq!(typed(&mut s, 4), b"last");
        silent(&mut s);
    }
}

/// The connection breaks twice before the session is ready, with and without an
/// answer. What was typed by then was never sent.
fn typed_before_two_breaks(options: &str) -> ([Fixture; 2], UnixListener, Peer, UnixStream) {
    let (desk, f) = (Fixture::new(), Fixture::new());
    let server = listen(&f);
    let args = format!("{START}session attach one --reconnect{options} ; :");
    let (mut p, _) = client(&desk, &f, &args, "go");
    for (answered, keys) in [(false, b"first"), (true, b"after")] {
        let (mut s, answer) = joining(&server, &peer::ALL, "session.attach");
        if answered {
            s.write_all(&answer).unwrap();
            frame(&mut s, 1, 2, b"screen");
            p.output(1, "screen");
        }
        p.input(1, keys);
        p.event(1, "session.accepted");
        std::thread::sleep(Duration::from_millis(100));
        silent(&mut s);
    }
    let (mut s, answer) = joining(&server, &peer::ALL, "session.attach");
    s.write_all(&answer).unwrap();
    ready(&mut s);
    ([desk, f], server, p, s)
}

#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn early_keys_are_for_the_next_connection_if_they_shall_be_sent_again() {
    let (_fixtures, server, _p, mut s) = typed_before_two_breaks(" --resend");
    assert_eq!(typed(&mut s, 10), b"firstafter");
    drop(s);
    // Now they were sent, but the program there has not got them.
    let (mut s, answer) = joining(&server, &peer::ALL, "session.attach");
    s.write_all(&answer).unwrap();
    ready(&mut s);
    assert_eq!(typed(&mut s, 10), b"firstafter");
    silent(&mut s);
}

#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn early_keys_are_lost_with_the_connection_otherwise() {
    let ([desk, _f], _server, mut p, mut s) = typed_before_two_breaks("");
    silent(&mut s);
    p.input(1, b"\x1c");
    p.output(1, "code=0");
    let lost = "tako: 10 typed bytes were lost with the connection; --resend types them again\n";
    let screen = screen(&desk, "two");
    assert!(screen.contains(lost), "{screen}");
}

/// Whoever only watches a session cannot type into it, nor leave if the host has
/// another way for that.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_viewer_types_nothing() {
    for (option, keys) in [("", &b"typed"[..]), (" --no-detach-key", b"\x1c")] {
        let (desk, f) = (Fixture::new(), Fixture::new());
        let server = listen(&f);
        let args = format!("{START}session view one{option} ; :");
        let (mut p, _) = client(&desk, &f, &args, "go");
        let (mut s, answer) = joining(&server, &peer::ALL, "session.view");
        let mut types = || {
            p.input(1, keys);
            p.event(1, "session.accepted");
            std::thread::sleep(Duration::from_millis(100));
        };
        types();
        s.write_all(&answer).unwrap();
        ready(&mut s);
        types();
        silent(&mut s);
        frame(&mut s, 1, 2, b"shown");
        p.output(1, "shown");
    }
}

/// A host with its own way to leave gives the session every key. The servers in
/// the middle can do no more than a plain attach.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn every_key_can_be_for_the_session() {
    for (command, method, features) in [
        ("attach one", "session.attach", &peer::ALL[..]),
        ("attach one", "session.attach", &[]),
        ("attach one --reconnect", "session.attach", &[]),
        ("run one", "session.run", &peer::ALL),
    ] {
        let (desk, f) = (Fixture::new(), Fixture::new());
        let server = listen(&f);
        let program = if method == "session.run" { "-- it" } else { "" };
        let args = format!("{START}session {command} --no-detach-key {program} ; :");
        let (mut p, _) = client(&desk, &f, &args, "go");
        let (mut s, answer) = joining(&server, features, method);
        let mut all = Vec::<u8>::new();
        let mut types = |p: &mut Peer, key: &[u8]| {
            all.extend(key);
            p.input(1, key);
            p.event(1, "session.accepted");
            std::thread::sleep(Duration::from_millis(100));
        };
        if program.is_empty() {
            // There is no answer yet.
            types(&mut p, b"\x1c");
        }
        s.write_all(&answer).unwrap();
        frame(&mut s, 1, 2, b"screen");
        let shown = String::from_utf8(p.output(1, "screen")).unwrap();
        assert!(!shown.contains("detach"), "{shown:?}");
        types(&mut p, b"\x1c");
        if !features.is_empty() {
            ready(&mut s);
        }
        types(&mut p, b"\x1b[92;5u");
        assert_eq!(typed(&mut s, all.len()), all);
        silent(&mut s);
    }
}

/// Not more goes out than the session has agreed to hold.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_long_text_can_be_pasted_early() {
    let (desk, f) = (Fixture::new(), Fixture::new());
    let server = listen(&f);
    let args = format!("{START}session attach one ; :");
    let (mut p, _) = client(&desk, &f, &args, "go");
    let (mut s, answer) = joining(&server, &peer::ALL, "session.attach");
    let text: Vec<u8> = (0..70_000).map(|i| b'a' + (i % 23) as u8).collect();
    for part in text.chunks(5_000) {
        p.input(1, part);
        p.event(1, "session.accepted");
    }
    std::thread::sleep(Duration::from_millis(100));
    s.write_all(&answer).unwrap();
    ready(&mut s);
    assert_eq!(typed(&mut s, 65_536), text[..65_536]);
    silent(&mut s);
    let accepted = json!({"jsonrpc":"2.0","method":"session.accepted","params":{"offset":"65536"}});
    frame(&mut s, 1, 0, accepted.to_string().as_bytes());
    assert_eq!(typed(&mut s, 70_000 - 65_536), text[65_536..]);
}

/// The keyboard is not raw before the program runs, and Ctrl+D is the end of
/// its input.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn the_input_can_end_before_the_program_begins() {
    let (desk, f) = (Fixture::new(), Fixture::new());
    let server = listen(&f);
    let args = format!("{START}session run one -- it ; :");
    let (mut p, _) = client(&desk, &f, &args, "go");
    let (mut s, hello) = connected(&server, &peer::ALL);
    s.write_all(&hello).unwrap();
    let answer = asked(&mut s, "session.run", json!({"attached":"one"}));
    p.input(1, b"\x04");
    p.event(1, "session.accepted");
    std::thread::sleep(Duration::from_millis(100));
    s.write_all(&answer).unwrap();
    frame(&mut s, 1, END, &[7]);
    p.output(1, "code=7");
}

#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn output_that_stops_in_the_middle_stops_nothing_else() {
    let (desk, f) = (Fixture::new(), Fixture::new());
    let server = listen(&f);
    let args = format!("{START}session attach one ; :");
    let (mut p, _) = client(&desk, &f, &args, "go");
    let (mut s, answer) = joining(&server, &peer::ALL, "session.attach");
    s.write_all(&answer).unwrap();
    ready(&mut s);
    let output = b"TR1\x02\0\0\0\x01\0\0\0\x0dall of a line";
    for sent in [5, 12, 20] {
        s.write_all(&output[..sent]).unwrap();
        p.input(1, b"typed");
        assert_eq!(typed(&mut s, 5), b"typed");
        s.write_all(&output[sent..]).unwrap();
        p.output(1, "all of a line");
    }
    s.write_all(&output[..20]).unwrap();
    p.input(1, b"\x1c");
    p.output(1, "code=0");
    assert_eq!(receive(&mut s).1, END);
}

/// Some programs start the client like that. macOS cannot poll it.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn the_keyboard_can_be_opened_by_its_other_name() {
    let f = Fixture::new();
    let go = f.0.join("go");
    let script = format!(
        "stty -echo; echo up; until [ -e {} ]; do sleep 0.02; done; echo later
        while read -r x; do echo \"<$x>\"; done",
        go.display()
    );
    f.ok(&["session", "create", "one", "--", "/bin/sh", "-c", &script]);
    let (mut p, _) = client(&f, &f, "session attach one </dev/tty", "up");
    fs::write(&go, "").unwrap();
    // Without a key.
    p.output(1, "later");
    p.input(1, b"typed\n");
    p.output(1, "<typed>");
    p.input(1, b"\x1c");
    p.output(1, "code=0");
}
