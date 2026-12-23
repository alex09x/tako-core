/*
 * tako-core — remote terminal sessions
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako-core
 * SPDX-License-Identifier: MIT
 */

use super::*;
use std::collections::VecDeque;
use std::os::unix::net::UnixStream;
use std::sync::mpsc;
use std::time::Instant;

/// The reason of an ssh that is quiet from the start.
fn said(text: &[u8]) -> Option<String> {
    let (source, mut ssh) = UnixStream::pair().unwrap();
    let (mut terminal, out) = UnixStream::pair().unwrap();
    let messages = Messages::of(source, out, true).unwrap();
    ssh.write_all(text).unwrap();
    drop(ssh);
    let reason = messages.reason();
    let mut printed = Vec::new();
    terminal.read_to_end(&mut printed).unwrap();
    assert_eq!(printed, b"");
    reason
}

#[test]
fn the_reason_is_the_last_line_that_says_something() {
    let two = b"kex_exchange_identification: closed\r\nConnection closed by box port 22\r\n \r\n";
    assert_eq!(said(two).unwrap(), "Connection closed by box port 22");
    // The far end can have written it, too.
    assert_eq!(said(b"no\x1b[2J\x07 way").unwrap(), "no[2J way");
    assert_eq!(said(b""), None);
    assert_eq!(said(b"\r\n \r\n"), None);
    let long = ["line\r\n".repeat(20_000), "the end".into()].concat();
    assert_eq!(said(long.as_bytes()).unwrap(), "the end");
}

/// It is printed unless it is to be quiet, and is the reason in both cases.
#[test]
fn a_text_is_printed_once() {
    let (source, mut ssh) = UnixStream::pair().unwrap();
    let (mut terminal, out) = UnixStream::pair().unwrap();
    let messages = Messages::of(source, out, false).unwrap();
    ssh.write_all(b"one\r\n").unwrap();
    let mut seen = [0; 5];
    terminal.read_exact(&mut seen).unwrap();
    assert_eq!(&seen, b"one\r\n");
    messages.next(true);
    ssh.write_all(b"two\r\n").unwrap();
    drop(ssh);
    assert_eq!(messages.reason().unwrap(), "two");
    let mut rest = Vec::new();
    terminal.read_to_end(&mut rest).unwrap();
    assert_eq!(rest, b"");
}

/// Takes nothing until it may go on.
struct Stopped(mpsc::Receiver<()>);

impl Write for Stopped {
    fn write(&mut self, part: &[u8]) -> io::Result<usize> {
        let _ = self.0.recv();
        Ok(part.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// A text that has begun is printed before the session is shown.
#[test]
fn nothing_is_printed_into_a_session() {
    let (go, stopped) = mpsc::channel();
    let messages = Messages::of(&b"a warning\r\n"[..], Stopped(stopped), false).unwrap();
    while messages.text().kept.is_empty() {
        std::thread::yield_now();
    }
    // It is on its way to a file or to another terminal.
    messages.next(false);
    let own = messages.clone();
    let (done, shown) = mpsc::channel();
    std::thread::spawn(move || {
        own.next(true);
        done.send(()).unwrap();
    });
    assert!(shown.recv_timeout(REST / 5).is_err());
    drop(go);
    shown.recv_timeout(REST * 10).unwrap();
    assert!(messages.quiet());
}

/// Nobody reads what is printed, and the client goes on.
#[test]
fn a_terminal_that_is_stopped_stops_nothing_else() {
    let (go, stopped) = mpsc::channel();
    let messages = Messages::of(&b"the end\r\n"[..], Stopped(stopped), false).unwrap();
    let own = messages.clone();
    let (done, looked) = mpsc::channel();
    std::thread::spawn(move || {
        while own.text().kept.is_empty() {
            std::thread::yield_now();
        }
        done.send(own.reason()).unwrap();
    });
    assert_eq!(looked.recv_timeout(REST * 10).unwrap(), None);
    drop(go);
    assert_eq!(messages.reason().unwrap(), "the end");
}

/// It has said something about another time.
#[test]
fn what_was_said_before_is_no_reason() {
    let (source, mut ssh) = UnixStream::pair().unwrap();
    let messages = Messages::of(source, io::sink(), true).unwrap();
    ssh.write_all(b"Authorized use only\r\n").unwrap();
    while messages.text().kept.is_empty() {
        std::thread::yield_now();
    }
    messages.next(true);
    drop(ssh);
    assert_eq!(messages.reason(), None);
}

/// What a living ssh has said earlier is no reason for a failure.
#[test]
fn an_ssh_that_goes_on_has_no_reason() {
    let (source, mut ssh) = UnixStream::pair().unwrap();
    let messages = Messages::of(source, io::sink(), true).unwrap();
    ssh.write_all(b"a warning\r\n").unwrap();
    let start = Instant::now();
    assert_eq!(messages.reason(), None);
    assert!(start.elapsed() >= REST);
    let late = std::thread::spawn(move || {
        std::thread::sleep(REST / 5);
        ssh.write_all(b"it is over\r\n").unwrap();
    });
    let start = Instant::now();
    assert_eq!(messages.reason().unwrap(), "it is over");
    assert!(start.elapsed() < REST);
    late.join().unwrap();
}

/// The signal for another size can come at any time.
#[test]
fn a_signal_does_not_end_the_text() {
    struct Signals(VecDeque<&'static [u8]>);
    impl Read for Signals {
        fn read(&mut self, part: &mut [u8]) -> io::Result<usize> {
            match self.0.pop_front() {
                Some(b"") => Err(io::ErrorKind::Interrupted.into()),
                next => next.unwrap_or(b"").read(part),
            }
        }
    }
    let source = Signals([&b"one"[..], b"", b" line"].into());
    let messages = Messages::of(source, io::sink(), true).unwrap();
    assert_eq!(messages.reason().unwrap(), "one line");
}

#[test]
fn only_the_end_of_a_long_text_is_kept() {
    let messages = Messages(Arc::default());
    messages.next(true);
    for part in [&[b'a'; 3000][..], &[b'b'; 3000]] {
        assert!(!messages.keep(part));
    }
    let kept = &messages.text().kept;
    let count = |letter| kept.iter().filter(|byte| **byte == letter).count();
    assert_eq!((count(b'a'), count(b'b')), (MOST - 3000, 3000));
}
