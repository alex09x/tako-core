/*
 * tako-core — remote terminal sessions
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako-core
 * SPDX-License-Identifier: MIT
 */

//! A connection that takes nothing any more, and a user who goes on typing.
//! The test takes the place of the server.
use super::cli::{client, screen};
use super::peer::{self, Peer, number};
use super::stalled::{START, asked, connecting, listen, ready, typed};
use super::*;
use std::os::unix::net::UnixListener;
use std::time::Instant;

/// The client joins the session, which has got none of the input so far.
pub fn joined(server: &UnixListener) -> UnixStream {
    joining(connecting(server, &peer::ALL, 1 << 20), true)
}

/// The same with a session that holds no more input than that. Nobody else has
/// typed into it if this is the `same` writer.
pub fn small(server: &UnixListener, same: bool) -> UnixStream {
    joining(connecting(server, &peer::ALL, 16), same)
}

pub fn joining((mut s, hello): (UnixStream, Vec<u8>), same: bool) -> UnixStream {
    s.write_all(&hello).unwrap();
    let answer = asks(&mut s, same);
    shows(&mut s, &answer);
    s
}

/// The client asks for the session. Returns the answer.
pub fn asks(s: &mut UnixStream, same: bool) -> Vec<u8> {
    let attached = json!({"attached":"one","epoch":"1","ready":true,"sameWriter":same,
        "inputOffset":"0","restore":"screen","rows":24,"columns":80});
    asked(s, "session.attach", attached)
}

fn shows(s: &mut UnixStream, answer: &[u8]) {
    s.write_all(answer).unwrap();
    ready(s);
    frame(s, 1, 2, b"shown");
}

/// More than a socket holds.
fn types_much(p: &mut Peer) -> Vec<u8> {
    let text: Vec<u8> = (0..600_000).map(|i| b'a' + (i % 23) as u8).collect();
    // The line that has started the client counts as well.
    let mut sent = 1;
    for part in text.chunks(8_000) {
        p.input(1, part);
        sent += part.len() as u64;
        while number(&p.event(1, "session.accepted")["offset"]) < sent {}
    }
    std::thread::sleep(Duration::from_millis(100));
    text
}

#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn the_user_can_type_and_leave() {
    let (desk, f) = (Fixture::new(), Fixture::new());
    let server = listen(&f);
    let args = format!("{START}session attach one ; :");
    let (mut p, _) = client(&desk, &f, &args, "go");
    let mut s = joined(&server);
    p.output(1, "shown");
    types_much(&mut p);
    // The other way is still open.
    frame(&mut s, 1, 2, b"more");
    p.output(1, "more");
    let start = Instant::now();
    p.input(1, b"\x1c");
    p.output(1, "code=0");
    assert!(start.elapsed() < Duration::from_secs(5));
    let screen = screen(&desk, "two");
    let said = "tako: detached while the connection was down\n";
    assert!(screen.contains(said), "{screen}");
}

/// It took some time, and nothing was lost.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn what_was_typed_goes_out_as_soon_as_it_can() {
    let (desk, f) = (Fixture::new(), Fixture::new());
    let server = listen(&f);
    let args = format!("{START}session attach one ; :");
    let (mut p, _) = client(&desk, &f, &args, "go");
    let mut s = joined(&server);
    p.output(1, "shown");
    let text = types_much(&mut p);
    let start = Instant::now();
    assert!(typed(&mut s, text.len()) == text);
    assert!(start.elapsed() < Duration::from_secs(5));
}

/// The server may be too old to be asked whether it is there.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_connection_that_takes_nothing_is_lost() {
    let (desk, f) = (Fixture::new(), Fixture::new());
    let server = listen(&f);
    let args = format!("{START}session attach one ; :");
    let (mut p, _) = client(&desk, &f, &args, "go");
    let _s = joined(&server);
    p.output(1, "shown");
    types_much(&mut p);
    let start = Instant::now();
    let limit = Some(Duration::from_secs(40));
    p.s.set_read_timeout(limit).unwrap();
    p.output(1, "code=1");
    assert!((10..30).contains(&start.elapsed().as_secs()));
    let screen = screen(&desk, "two");
    let why = "tako: the connection is lost: the server stopped answering\n";
    assert!(screen.contains(why), "{screen}");
}

/// Also what the user types before the client has another connection. Nobody
/// has told of the break yet.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn what_was_typed_goes_out_again() {
    let (desk, f) = (Fixture::new(), Fixture::new());
    let server = listen(&f);
    let args = format!("{START}session attach one --reconnect --resend ; :");
    let (mut p, _) = client(&desk, &f, &args, "go");
    let s = joined(&server);
    p.output(1, "shown");
    let mut text = types_much(&mut p);
    drop(s);
    std::thread::sleep(Duration::from_millis(200));
    p.input(1, b"in the break\x03");
    text.extend(b"in the break\x03");
    let mut s = joined(&server);
    p.output(1, "shown");
    assert!(typed(&mut s, text.len()) == text);
    p.input(1, b"after");
    assert_eq!(typed(&mut s, 5), b"after");
}

#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn what_was_typed_is_counted_otherwise() {
    let (desk, f) = (Fixture::new(), Fixture::new());
    let server = listen(&f);
    let args = format!("{START}session attach one --reconnect ; :");
    let (mut p, _) = client(&desk, &f, &args, "go");
    let s = joined(&server);
    p.output(1, "shown");
    types_much(&mut p);
    drop(s);
    let mut s = joined(&server);
    p.output(1, "shown");
    p.input(1, b"after");
    assert_eq!(typed(&mut s, 5), b"after");
    p.input(1, b"\x1c");
    p.output(1, "code=0");
    let screen = screen(&desk, "two");
    let lost = "tako: 600000 typed bytes were lost with the connection; --resend";
    assert!(screen.contains(lost), "{screen}");
}

/// The session has room for 16 bytes and has got ten. Now the connection is
/// lost, and the user pastes ten more.
pub fn pasted_in_the_break(options: &str) -> ([Fixture; 2], UnixListener, Peer) {
    let (desk, f) = (Fixture::new(), Fixture::new());
    let server = listen(&f);
    let args = format!("{START}session attach one --reconnect{options} ; :");
    let (mut p, _) = client(&desk, &f, &args, "go");
    let mut s = small(&server, true);
    p.output(1, "shown");
    p.input(1, b"0123456789");
    assert_eq!(typed(&mut s, 10), b"0123456789");
    drop(s);
    std::thread::sleep(Duration::from_millis(200));
    p.input(1, b"abcdefghij");
    ([desk, f], server, p)
}

pub fn accepted(s: &mut UnixStream, offset: &str) {
    accepted_on(s, 1, offset);
}

pub fn accepted_on(s: &mut UnixStream, n: u32, offset: &str) {
    let accepted = json!({"jsonrpc":"2.0","method":"session.accepted","params":{"offset":offset}});
    frame(s, n, 0, accepted.to_string().as_bytes());
}

/// The session gets no more than it has agreed to hold.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_break_makes_no_room_in_the_session() {
    let (_fixtures, server, _p) = pasted_in_the_break(" --resend");
    let mut s = small(&server, true);
    assert_eq!(typed(&mut s, 16), b"0123456789abcdef");
    accepted(&mut s, "16");
    assert_eq!(typed(&mut s, 4), b"ghij");
}

/// Also if the user is told of the break before it is over. What is typed after
/// that is for nobody.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_long_break_keeps_what_was_typed_before_the_user_was_told() {
    let (_fixtures, server, mut p) = pasted_in_the_break(" --resend");
    let (mut s, hello) = connecting(&server, &peer::ALL, 16);
    p.output(1, "to detach)");
    let mut types = || {
        p.input(1, b"dropped");
        p.event(1, "session.accepted");
        std::thread::sleep(Duration::from_millis(100));
    };
    types();
    s.write_all(&hello).unwrap();
    let answer = asks(&mut s, true);
    types();
    shows(&mut s, &answer);
    p.output(1, "shown");
    assert_eq!(typed(&mut s, 16), b"0123456789abcdef");
    accepted(&mut s, "16");
    assert_eq!(typed(&mut s, 4), b"ghij");
    p.input(1, b"after");
    assert_eq!(typed(&mut s, 5), b"after");
}

/// The word on the break says so, and it stays there until there is an answer.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn ctrl_c_stops_a_client_that_waits_for_the_session() {
    let ([desk, _f], server, mut p) = pasted_in_the_break(" --no-detach-key");
    let (mut s, hello) = connecting(&server, &peer::ALL, 16);
    p.output(1, "Ctrl+C to stop)");
    s.write_all(&hello).unwrap();
    asks(&mut s, true);
    p.input(1, b"\x03");
    // Nobody has left the session: it could not be reached.
    p.output(1, "code=1");
    let screen = screen(&desk, "two");
    let why = "tako: the connection is lost: the server hung up\n";
    assert!(screen.contains(why), "{screen}");
}

/// Somebody else has typed into the session, so nothing goes out again. The
/// rest of the text alone could be another command.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_text_goes_out_as_a_whole_or_not_at_all() {
    let ([desk, _f], server, mut p) = pasted_in_the_break(" --resend");
    let mut s = small(&server, false);
    p.output(1, "shown");
    p.input(1, b"after");
    assert_eq!(typed(&mut s, 5), b"after");
    p.input(1, b"\x1c");
    p.output(1, "code=0");
    let screen = screen(&desk, "two");
    let lost = "tako: 20 typed bytes were lost with the connection\n";
    assert!(screen.contains(lost), "{screen}");
}

/// A part of it has not even been read when the server answers.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_long_text_goes_out_as_a_whole_or_not_at_all() {
    let (desk, f) = (Fixture::new(), Fixture::new());
    let server = listen(&f);
    let args = format!("{START}session attach one --reconnect --resend ; :");
    let (mut p, signal) = client(&desk, &f, &args, "go");
    let mut s = small(&server, true);
    p.output(1, "shown");
    p.input(1, b"0123456789");
    assert_eq!(typed(&mut s, 10), b"0123456789");
    drop(s);
    let (mut s, hello) = connecting(&server, &peer::ALL, 16);
    s.write_all(&hello).unwrap();
    let answer = asks(&mut s, false);
    signal(libc::SIGSTOP);
    // More than one read takes, and less than a terminal holds.
    p.input(1, &[b'x'; 10_000]);
    while number(&p.event(1, "session.accepted")["offset"]) < 10_011 {}
    shows(&mut s, &answer);
    signal(libc::SIGCONT);
    p.output(1, "shown");
    p.input(1, b"after");
    assert_eq!(typed(&mut s, 5), b"after");
    p.input(1, b"\x1c");
    p.output(1, "code=0");
    let screen = screen(&desk, "two");
    let lost = "tako: 10010 typed bytes were lost with the connection\n";
    assert!(screen.contains(lost), "{screen}");
}

/// The program there does not read what the user types, and the session has room
/// for nothing more.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_full_session_can_be_left() {
    let (desk, f) = (Fixture::new(), Fixture::new());
    let server = listen(&f);
    let args = format!("{START}session attach one ; :");
    let (mut p, _) = client(&desk, &f, &args, "go");
    let mut s = small(&server, true);
    p.output(1, "shown");
    p.input(1, b"0123456789abcdefghij");
    assert_eq!(typed(&mut s, 16), b"0123456789abcdef");
    p.input(1, b"\x1c");
    p.output(1, "code=0");
    let screen = screen(&desk, "two");
    let rest = "tako: 4 typed bytes were not sent\n";
    assert!(screen.contains(rest), "{screen}");
}

/// The connection is silent again as soon as it is back. The user is told in
/// time, and the client does not wait longer for it than for any other.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn an_attach_without_an_answer_is_tried_again() {
    let start = Instant::now();
    let (_fixtures, server, mut p) = pasted_in_the_break(" --resend");
    let (mut first, hello) = connecting(&server, &peer::ALL, 16);
    first.write_all(&hello).unwrap();
    asks(&mut first, true);
    p.output(1, "to detach)");
    assert!(start.elapsed() < Duration::from_secs(8));
    std::thread::sleep(Duration::from_secs(8));
    let mut s = small(&server, true);
    let took = start.elapsed().as_secs();
    assert!((15..26).contains(&took), "{took} s");
    assert_eq!(typed(&mut s, 16), b"0123456789abcdef");
}

#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn the_user_can_leave_in_the_break() {
    let (desk, f) = (Fixture::new(), Fixture::new());
    let server = listen(&f);
    let args = format!("{START}session attach one --reconnect --resend ; :");
    let (mut p, _) = client(&desk, &f, &args, "go");
    let s = joined(&server);
    p.output(1, "shown");
    drop(s);
    std::thread::sleep(Duration::from_millis(200));
    p.input(1, b"\x1c");
    p.output(1, "code=0");
    let screen = screen(&desk, "two");
    let said = "tako: detached while the connection was down\n";
    assert!(screen.contains(said), "{screen}");
}
