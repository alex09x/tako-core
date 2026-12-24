/*
 * tako-core — remote terminal sessions
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako-core
 * SPDX-License-Identifier: MIT
 */

//! A long text that is pasted while the connection breaks, or comes back. It goes
//! out in one piece or not at all. The test takes the place of the server.
use super::cli::{client, screen};
use super::peer::{self, Peer, number};
use super::stalled::{START, connecting, listen, typed};
use super::stuck::{asks, joined, shows, small};
use super::*;
use std::time::Instant;

/// More than a terminal holds, so that it comes in parts. The client reads none
/// of it before it goes on.
const TEXT: usize = 100_000;

fn pastes(p: &mut Peer) {
    pastes_all(p, &[b'x'; TEXT]);
}

fn pastes_all(p: &mut Peer, text: &[u8]) {
    for part in text.chunks(5_000) {
        p.input(1, part);
    }
    // The session that is the terminal has it then.
    std::thread::sleep(Duration::from_millis(300));
}

/// Everything that was `sent` has been read by then, and what comes next is another
/// text.
fn is_read(p: &mut Peer, sent: usize) {
    while number(&p.event(1, "session.accepted")["offset"]) < sent as u64 {}
    std::thread::sleep(Duration::from_millis(500));
}

/// The time to tell the user of the break has come before the client can read the
/// text, or even before the text. It was typed before the word all the same.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn the_word_on_the_break_does_not_cut_a_text_in_two() {
    // Ctrl+C would stop the client then, but this is no key.
    let mut text = [b'x'; TEXT + 5];
    text[TEXT / 2] = 3;
    text[TEXT..].copy_from_slice(b"after");
    for (resend, late) in [(" --resend", false), (" --resend", true), ("", false)] {
        let (desk, f) = (Fixture::new(), Fixture::new());
        let server = listen(&f);
        let args = format!("{START}session attach one --reconnect{resend} ; :");
        let (mut p, signal) = client(&desk, &f, &args, "go");
        let s = joined(&server);
        p.output(1, "shown");
        drop(s);
        let (mut s, hello) = connecting(&server, &peer::ALL, 1 << 20);
        signal(libc::SIGSTOP);
        let stop = Duration::from_millis(2700);
        if late {
            std::thread::sleep(stop);
        }
        match resend {
            "" => pastes(&mut p),
            _ => pastes_all(&mut p, &text[..TEXT]),
        }
        if !late {
            std::thread::sleep(stop);
        }
        signal(libc::SIGCONT);
        p.output(1, "to detach)");
        is_read(&mut p, 1 + TEXT);
        s.write_all(&hello).unwrap();
        let answer = asks(&mut s, true);
        shows(&mut s, &answer);
        p.output(1, "shown");
        p.input(1, b"after");
        if resend.is_empty() {
            assert_eq!(typed(&mut s, 5), b"after");
        } else {
            assert!(typed(&mut s, TEXT + 5) == text);
        }
    }
}

/// The user has read of the break, and pastes a text. While a part of it is being
/// dropped, the session is back.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn the_end_of_a_break_does_not_cut_a_text_in_two() {
    // Before the answer to `hello` without --resend, and before the one to the
    // attach.
    for (options, attach) in [("", false), ("", true), (" --resend", true)] {
        let (desk, f) = (Fixture::new(), Fixture::new());
        let server = listen(&f);
        let args = format!("{START}session attach one --reconnect{options} ; :");
        let (mut p, signal) = client(&desk, &f, &args, "go");
        drop(joined(&server));
        p.output(1, "shown");
        let (mut s, hello) = connecting(&server, &peer::ALL, 1 << 20);
        if attach {
            p.output(1, "to detach)");
            s.write_all(&hello).unwrap();
            let answer = asks(&mut s, true);
            signal(libc::SIGSTOP);
            pastes(&mut p);
            shows(&mut s, &answer);
            signal(libc::SIGCONT);
        } else {
            signal(libc::SIGSTOP);
            pastes(&mut p);
            s.write_all(&hello).unwrap();
            signal(libc::SIGCONT);
            let answer = asks(&mut s, true);
            shows(&mut s, &answer);
        }
        p.output(1, "shown");
        is_read(&mut p, 1 + TEXT);
        p.input(1, b"after");
        assert_eq!(typed(&mut s, 5), b"after");
    }
}

/// It was typed right before the word, and the user goes on after reading that.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_key_before_the_word_takes_no_later_one_with_it() {
    let (desk, f) = (Fixture::new(), Fixture::new());
    let server = listen(&f);
    let args = format!("{START}session attach one --reconnect --resend ; :");
    let (mut p, signal) = client(&desk, &f, &args, "go");
    drop(joined(&server));
    p.output(1, "shown");
    let (mut s, hello) = connecting(&server, &peer::ALL, 1 << 20);
    signal(libc::SIGSTOP);
    p.input(1, b"before");
    std::thread::sleep(Duration::from_secs(3));
    signal(libc::SIGCONT);
    p.output(1, "to detach)");
    is_read(&mut p, 7);
    p.input(1, b"dropped");
    is_read(&mut p, 14);
    s.write_all(&hello).unwrap();
    let answer = asks(&mut s, true);
    shows(&mut s, &answer);
    p.output(1, "shown");
    p.input(1, b"after");
    assert_eq!(typed(&mut s, 11), b"beforeafter");
}

/// It is a part of a text that has begun before the word, and no key.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_byte_of_a_text_does_not_stop_the_client() {
    let (desk, f) = (Fixture::new(), Fixture::new());
    let server = listen(&f);
    let args = format!("{START}session attach one --reconnect --resend ; :");
    let (mut p, _) = client(&desk, &f, &args, "go");
    drop(joined(&server));
    p.output(1, "shown");
    let (mut s, hello) = connecting(&server, &peer::ALL, 1 << 20);
    let mut keys = p.s.try_clone().unwrap();
    let (told, word) = std::sync::mpsc::channel();
    let typist = std::thread::spawn(move || {
        let mut text = Vec::new();
        let mut types = |key| {
            frame(&mut keys, 1, 1, &[key]);
            text.push(key);
            std::thread::sleep(Duration::from_millis(5));
        };
        while word.try_recv().is_err() {
            types(b'x');
        }
        for key in *b"yyy\x03zzz" {
            types(key);
        }
        text
    });
    p.output(1, "to detach)");
    told.send(()).unwrap();
    let text = typist.join().unwrap();
    is_read(&mut p, 1 + text.len());
    s.write_all(&hello).unwrap();
    let answer = asks(&mut s, true);
    shows(&mut s, &answer);
    assert!(typed(&mut s, text.len()) == text);
}

/// Somebody holds a key down, or it is no user at all.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn endless_typing_delays_nothing() {
    let (desk, f) = (Fixture::new(), Fixture::new());
    let server = listen(&f);
    let args = format!("{START}session attach one --reconnect ; :");
    let (mut p, _) = client(&desk, &f, &args, "go");
    drop(joined(&server));
    p.output(1, "shown");
    let start = Instant::now();
    let mut keys = p.s.try_clone().unwrap();
    let typist = std::thread::spawn(move || {
        let mut typed = 1;
        while start.elapsed() < Duration::from_secs(7) {
            frame(&mut keys, 1, 1, b"x");
            typed += 1;
            std::thread::sleep(Duration::from_millis(3));
        }
        typed
    });
    // Without a lease the client does not ask whether the server is there.
    let features = peer::ALL.map(|name| if name == "attach.lease" { "" } else { name });
    let (mut s, hello) = connecting(&server, &features, 1 << 20);
    p.output(1, "to detach)");
    s.write_all(&hello).unwrap();
    let answer = asks(&mut s, true);
    shows(&mut s, &answer);
    p.output(1, "shown");
    assert!(!typist.is_finished());
    // Nothing of it goes to the program, which has not got its beginning.
    is_read(&mut p, typist.join().unwrap());
    p.input(1, b"after");
    assert_eq!(typed(&mut s, 5), b"after");
}

/// A part of it has not even been read when the server answers.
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
    pastes(&mut p);
    shows(&mut s, &answer);
    signal(libc::SIGCONT);
    p.output(1, "shown");
    is_read(&mut p, 11 + TEXT);
    p.input(1, b"after");
    assert_eq!(typed(&mut s, 5), b"after");
    p.input(1, b"\x1c");
    p.output(1, "code=0");
    let screen = screen(&desk, "two");
    let lost = "tako: 100010 typed bytes were lost with the connection\n";
    assert!(screen.contains(lost), "{screen}");
}

/// The client keeps 4 MiB, and the rest of the text is still in the terminal when
/// somebody else has typed into the session, or the user is told of the break.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_text_that_is_too_long_to_keep_does_not_go_out_in_part() {
    for same in [false, true] {
        let (desk, f) = (Fixture::new(), Fixture::new());
        let server = listen(&f);
        let args = format!("{START}session attach one --reconnect --resend ; :");
        let (mut p, _) = client(&desk, &f, &args, "go");
        drop(joined(&server));
        p.output(1, "shown");
        let (mut s, hello) = connecting(&server, &peer::ALL, 1 << 20);
        s.write_all(&hello).unwrap();
        let answer = asks(&mut s, same);
        let (mut sent, mut read) = (1, 0);
        while sent < (4 << 20) + 30_000 {
            p.input(1, &[b'x'; 5_000]);
            sent += 5_000;
            while read + 100_000 < sent {
                read = number(&p.event(1, "session.accepted")["offset"]) as usize;
            }
        }
        if same {
            p.output(1, "to detach)");
        }
        shows(&mut s, &answer);
        p.output(1, "shown");
        is_read(&mut p, sent);
        p.input(1, b"after");
        assert_eq!(typed(&mut s, 5), b"after");
        p.input(1, b"\x1c");
        p.output(1, "code=0");
        let screen = screen(&desk, "two");
        let lost = format!(
            "tako: {} typed bytes were lost with the connection\n",
            sent - 1
        );
        assert!(screen.contains(&lost), "{screen}");
    }
}
