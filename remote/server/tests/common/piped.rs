/*
 * tako-core — remote terminal sessions
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako-core
 * SPDX-License-Identifier: MIT
 */

//! A client whose input is a file or another program. The test takes the place of
//! the server.
use super::cli::{client, screen, width};
use super::peer::{self, Peer};
use super::stalled::{self, START, asked, connecting, listen, ready, typed};
use super::stuck::{accepted, asks, asks_after, joined, joining, shows, small};
use super::*;
use std::os::unix::net::UnixListener;

/// The client has come back, and gets the answer. It may not wait for more.
fn answered(server: &UnixListener, same: bool) -> UnixStream {
    let (mut s, hello) = connecting(server, &peer::ALL, 1 << 20);
    s.write_all(&hello).unwrap();
    let answer = asks(&mut s, same);
    s.write_all(&answer).unwrap();
    s
}

/// The input comes from a file that is longer than what a socket holds. At its
/// end the client still shows what the session prints, and leaves when the
/// session has all of it.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_script_goes_out_to_its_end() {
    let (desk, f) = (Fixture::new(), Fixture::new());
    let server = listen(&f);
    let text: Vec<u8> = (0..600_000).map(|i| b'a' + (i % 23) as u8).collect();
    fs::write(f.0.join("keys"), &text).unwrap();
    let args = format!("{START}session attach one < {}/keys ; :", f.0.display());
    let (mut p, _) = client(&desk, &f, &args, "go");
    let mut s = joined(&server);
    p.output(1, "shown");
    std::thread::sleep(Duration::from_millis(300));
    frame(&mut s, 1, 2, b"more");
    p.output(1, "more");
    assert!(typed(&mut s, text.len()) == text);
    accepted(&mut s, "600000");
    assert_eq!(receive(&mut s).1, 4);
    p.output(1, "code=0");
}

/// An older server does not say what it has taken, and the end waits behind the
/// input. The terminal changes its size meanwhile.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn nothing_goes_out_behind_the_end() {
    let (desk, f) = (Fixture::new(), Fixture::new());
    let server = listen(&f);
    fs::write(f.0.join("keys"), vec![b'x'; 600_000]).unwrap();
    let args = format!("{START}session attach one < {}/keys ; :", f.0.display());
    let (mut p, _) = client(&desk, &f, &args, "go");
    let (mut s, answer) = stalled::joining(&server, &[], "session.attach");
    s.write_all(&answer).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    width(&mut p, 90);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(typed(&mut s, 600_000).len(), 600_000);
    assert_eq!(receive(&mut s).1, 4);
    p.output(1, "code=0");
    assert_eq!(s.read(&mut [0]).unwrap(), 0);
}

/// The program takes its time with it.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_script_waits_for_room_in_the_session() {
    let (desk, f) = (Fixture::new(), Fixture::new());
    let server = listen(&f);
    fs::write(f.0.join("keys"), "0123456789abcdefghij").unwrap();
    let args = format!("{START}session attach one < {}/keys ; :", f.0.display());
    let (mut p, _) = client(&desk, &f, &args, "go");
    let mut s = small(&server, true);
    assert_eq!(typed(&mut s, 16), b"0123456789abcdef");
    std::thread::sleep(Duration::from_millis(300));
    accepted(&mut s, "3");
    assert_eq!(typed(&mut s, 3), b"ghi");
    accepted(&mut s, "19");
    assert_eq!(typed(&mut s, 1), b"j");
    accepted(&mut s, "20");
    assert_eq!(receive(&mut s).1, 4);
    p.output(1, "code=0");
}

/// The connection is lost behind the last byte, and the session has not got all.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn the_end_of_a_script_goes_out_again() {
    for (options, code) in [(" --resend", 0), ("", 1)] {
        let (desk, f) = (Fixture::new(), Fixture::new());
        let server = listen(&f);
        fs::write(f.0.join("keys"), "0123456789").unwrap();
        let keys = format!("{}/keys", f.0.display());
        let args = format!("{START}session attach one --reconnect{options} < {keys} ; :");
        let (mut p, _) = client(&desk, &f, &args, "go");
        let mut s = small(&server, true);
        assert_eq!(typed(&mut s, 10), b"0123456789");
        std::thread::sleep(Duration::from_millis(300));
        drop(s);
        let (mut s, hello) = connecting(&server, &peer::ALL, 16);
        s.write_all(&hello).unwrap();
        let mut answer: Value = json!({"attached":"one","epoch":"2","ready":true,
            "sameWriter":true,"restore":"screen","rows":24,"columns":80});
        answer["inputOffset"] = json!("8");
        let answer = asked(&mut s, "session.attach", answer);
        s.write_all(&answer).unwrap();
        if code == 0 {
            ready(&mut s);
            assert_eq!(typed(&mut s, 2), b"89");
            accepted(&mut s, "10");
            assert_eq!(receive(&mut s).1, 4);
        }
        p.output(1, &format!("code={code}"));
        let told = screen(&desk, "two").contains("tako: 2 bytes of the input were lost\n");
        assert_eq!(told, code == 1);
    }
}

/// What the client cannot keep any more stays in the file, also if the user is
/// told of the break.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_long_break_costs_a_long_script_nothing() {
    let (desk, f) = (Fixture::new(), Fixture::new());
    let server = listen(&f);
    let text: Vec<u8> = (0..6_000_000).map(|i| b'a' + (i % 23) as u8).collect();
    fs::write(f.0.join("keys"), &text).unwrap();
    let options = "--reconnect --resend";
    let args = format!(
        "{START}session attach one {options} < {}/keys ; :",
        f.0.display()
    );
    let (mut p, _) = client(&desk, &f, &args, "go");
    let s = joined(&server);
    p.output(1, "shown");
    std::thread::sleep(Duration::from_millis(500));
    drop(s);
    let answer = connecting(&server, &peer::ALL, 1 << 20);
    p.output(1, "to detach)");
    let mut s = joining(answer, true);
    let mut taken = 0;
    for part in text.chunks(1 << 20) {
        assert!(typed(&mut s, part.len()) == part);
        taken += part.len();
        accepted(&mut s, &taken.to_string());
    }
    assert_eq!(receive(&mut s).1, 4);
    p.output(1, "code=0");
}

#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_session_that_ends_before_the_script_is_no_success() {
    // The program has read all of it, or a part.
    for (taken, code) in [("20", 0), ("18", 1), ("10", 1)] {
        let (desk, f) = (Fixture::new(), Fixture::new());
        let server = listen(&f);
        fs::write(f.0.join("keys"), "0123456789abcdefghij").unwrap();
        // The input has no end that the client could tell before the session.
        let file = format!("{}/keys", f.0.display());
        let name = std::ffi::CString::new(format!("{file}.open")).unwrap();
        // SAFETY: a new file with a name that ends with a zero.
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        let args = format!("{START}session attach one < {file}.open ; :");
        let (mut p, _) = client(&desk, &f, &args, "go");
        let mut script = fs::OpenOptions::new()
            .write(true)
            .open(format!("{file}.open"))
            .unwrap();
        script.write_all(&fs::read(&file).unwrap()).unwrap();
        let mut s = small(&server, true);
        assert_eq!(typed(&mut s, 16), b"0123456789abcdef");
        if taken != "10" {
            accepted(&mut s, "16");
            assert_eq!(typed(&mut s, 4), b"ghij");
        }
        accepted(&mut s, taken);
        let end = json!({"jsonrpc":"2.0","method":"session.end","params":{"reason":"exited"}});
        frame(&mut s, 1, 0, end.to_string().as_bytes());
        frame(&mut s, 1, 4, b"");
        p.output(1, &format!("code={code}"));
        let rest = 20 - taken.parse::<usize>().unwrap();
        let why = format!("the session ended before it got {rest} bytes of the input\n");
        assert_eq!(screen(&desk, "two").contains(&why), code == 1);
    }
}

/// Nothing of the script is lost, but the session is not what it was: somebody
/// else has written, or it has less of the input than it has reported.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_script_does_not_go_on_after_somebody_else() {
    for same in [false, true] {
        let ([desk, _f], server, mut p, _script) = script_with_a_break(" --resend");
        let _s = answered(&server, same);
        p.output(1, "code=1");
        let screen = screen(&desk, "two");
        assert!(screen.contains(UNSURE), "{screen}");
    }
}

/// The break fell between two parts of it.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_script_without_a_hole_goes_on() {
    for resend in ["", " --resend"] {
        let (_fixtures, server, mut p, mut script) = script_with_a_break(resend);
        // The client reads no more of it as soon as it knows of the break.
        std::thread::sleep(Duration::from_millis(300));
        script.write_all(b"the rest").unwrap();
        drop(script);
        let (mut s, hello) = connecting(&server, &peer::ALL, 1 << 20);
        s.write_all(&hello).unwrap();
        let answer = asks_after(&mut s, true, "10");
        shows(&mut s, &answer);
        assert_eq!(typed(&mut s, 8), b"the rest");
        accepted(&mut s, "18");
        assert_eq!(receive(&mut s).1, 4);
        p.output(1, "code=0");
    }
}

pub const UNSURE: &str =
    "tako: the session can have missed some of the input, or got another one\n";

/// The session has all that a script has said so far, and there is more to come.
/// Then the connection is lost.
pub fn script_with_a_break(resend: &str) -> ([Fixture; 2], UnixListener, Peer, fs::File) {
    let (desk, f) = (Fixture::new(), Fixture::new());
    let server = listen(&f);
    let keys = f.0.join("keys");
    let name = std::ffi::CString::new(keys.to_str().unwrap()).unwrap();
    // SAFETY: a new file with a name that ends with a zero.
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    let args = format!(
        "{START}session attach one --reconnect{resend} < {} ; :",
        keys.display()
    );
    let (p, _) = client(&desk, &f, &args, "go");
    let mut script = fs::OpenOptions::new().write(true).open(&keys).unwrap();
    let mut s = small(&server, true);
    script.write_all(b"0123456789").unwrap();
    assert_eq!(typed(&mut s, 10), b"0123456789");
    accepted(&mut s, "10");
    drop(s);
    ([desk, f], server, p, script)
}

/// What comes after a hole in a script is another script.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_script_with_a_hole_is_stopped() {
    for (options, same) in [("", true), (" --resend", false)] {
        let (desk, f) = (Fixture::new(), Fixture::new());
        let server = listen(&f);
        fs::write(f.0.join("keys"), vec![b'x'; 600_000]).unwrap();
        let keys = format!("{}/keys", f.0.display());
        let args = format!("{START}session attach one --reconnect{options} < {keys} ; :");
        let (mut p, _) = client(&desk, &f, &args, "go");
        let s = joined(&server);
        p.output(1, "shown");
        std::thread::sleep(Duration::from_millis(300));
        drop(s);
        let mut s = answered(&server, same);
        p.output(1, "code=1");
        let screen = screen(&desk, "two");
        let why = "tako: 600000 bytes of the input were lost\n";
        assert!(screen.contains(why), "{screen}");
        // It has sent nothing more.
        assert_ne!(s.read(&mut [0]).ok(), Some(1));
    }
}
