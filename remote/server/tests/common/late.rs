/*
 * tako-core — remote terminal sessions
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako-core
 * SPDX-License-Identifier: MIT
 */

//! A connection is back, but the answer of the session takes its time, and the
//! user has been told of the break by then. The test takes the place of the server.
use super::cli::screen;
use super::peer::{self, Peer};
use super::piped::{UNSURE, script_with_a_break};
use super::stalled::{connecting, typed};
use super::stuck::{accepted_on, pasted_in_the_break, small};
use super::*;
use std::os::unix::net::UnixListener;

/// The client has asked for what it has missed. Before the answer comes, the
/// user is told of the break, and that is in the picture then.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_late_answer_does_not_leave_the_word_in_the_picture() {
    let ([desk, _f], server, mut p) = pasted_in_the_break(" --resend");
    let (mut s, n) = late_answer(&server, &mut p, "to detach)");
    p.input(1, b"dropped");
    p.event(1, "session.accepted");
    std::thread::sleep(Duration::from_millis(100));
    given_back(&mut s, n);
    let (n, answer, offset) = asks_for(&mut s, "screen", true);
    assert_eq!(offset, u64::MAX.to_string());
    frame(&mut s, n, 0, answer.to_string().as_bytes());
    frame(&mut s, n, 0, READY.as_bytes());
    frame(&mut s, n, 2, b"whole screen");
    p.output(1, "whole screen");
    assert_eq!(typed(&mut s, 16), b"0123456789abcdef");
    accepted_on(&mut s, n, "16");
    assert_eq!(typed(&mut s, 4), b"ghij");
    let screen = screen(&desk, "two");
    assert_eq!(screen.trim_end(), "whole screen");
}

/// What the user reads is true until there is a picture again.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_late_answer_does_not_take_ctrl_c_away() {
    for second in [false, true] {
        let ([desk, _f], server, mut p) = pasted_in_the_break(" --resend --no-detach-key");
        let (mut s, n) = late_answer(&server, &mut p, "Ctrl+C to stop)");
        if second {
            given_back(&mut s, n);
            asks_for(&mut s, "screen", true);
        }
        p.input(1, b"\x03");
        p.output(1, "code=1");
        let screen = screen(&desk, "two");
        let why = "tako: the connection is lost: the server hung up\n";
        assert!(screen.contains(why), "{screen}");
    }
}

/// Somebody else has typed into the session. The answer to the next request
/// would not say so any more.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_late_answer_stops_a_script_after_somebody_else() {
    let ([desk, _f], server, mut p, mut script) = script_with_a_break(" --resend");
    let (mut s, hello) = connecting(&server, &peer::ALL, 16);
    s.write_all(&hello).unwrap();
    let (n, answer, _) = asks_for(&mut s, "delta", false);
    p.output(1, "to detach)");
    frame(&mut s, n, 0, answer.to_string().as_bytes());
    p.output(1, "code=1");
    let screen = screen(&desk, "two");
    assert!(screen.contains(UNSURE), "{screen}");
    let _ = script.write_all(b"rest");
    assert_ne!(s.read(&mut [0]).ok(), Some(1));
}

/// The session has ended in the meantime, and there is nothing to join.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_late_answer_of_a_session_that_has_ended_is_its_end() {
    let (_fixtures, server, mut p) = pasted_in_the_break(" --resend");
    let (mut s, n) = late_answer(&server, &mut p, "to detach)");
    let end = json!({"jsonrpc":"2.0","method":"session.end","params":{"reason":"exited"}});
    frame(&mut s, n, 0, end.to_string().as_bytes());
    frame(&mut s, n, 4, b"");
    p.output(1, "code=0");
}

/// The server does not end the stream. The client looks for another connection.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_stream_that_cannot_be_given_back_is_left() {
    let (_fixtures, server, mut p) = pasted_in_the_break(" --resend");
    let (_first, _) = late_answer(&server, &mut p, "to detach)");
    std::thread::sleep(Duration::from_secs(8));
    let mut s = small(&server, true);
    assert_eq!(typed(&mut s, 16), b"0123456789abcdef");
}

const READY: &str = r#"{"jsonrpc":"2.0","method":"session.ready","params":{"offset":"5"}}"#;

/// The client asks for the session after a break. Returns the stream, an answer
/// that brings this back, and from where on the client wants the output.
fn asks_for(s: &mut UnixStream, restore: &str, same: bool) -> (u32, Value, Value) {
    let (n, _, data) = receive(s);
    let request: Value = serde_json::from_slice(&data).unwrap();
    assert_eq!(request["method"], "session.attach");
    let attached = json!({"attached":"one","epoch":"2","ready":true,"sameWriter":same,
        "inputOffset":"0","restore":restore,"rows":24,"columns":80});
    let answer = json!({"jsonrpc":"2.0","id":request["id"],"result":attached});
    (
        n,
        answer,
        request["params"]["resume"]["outputOffset"].clone(),
    )
}

/// The server says that the picture can go on, but the user has read the `word`
/// by then. The client gives the stream back.
fn late_answer(server: &UnixListener, p: &mut Peer, word: &str) -> (UnixStream, u32) {
    let (mut s, hello) = connecting(server, &peer::ALL, 16);
    s.write_all(&hello).unwrap();
    let (n, answer, offset) = asks_for(&mut s, "delta", true);
    assert_eq!(offset, "5");
    p.output(1, word);
    frame(&mut s, n, 0, answer.to_string().as_bytes());
    frame(&mut s, n, 0, READY.as_bytes());
    let (left, kind, _) = receive(&mut s);
    assert_eq!((left, kind), (n, 4));
    (s, n)
}

fn given_back(s: &mut UnixStream, n: u32) {
    let end = json!({"jsonrpc":"2.0","method":"session.end","params":{"reason":"detached"}});
    frame(s, n, 0, end.to_string().as_bytes());
    frame(s, n, 4, b"");
}
