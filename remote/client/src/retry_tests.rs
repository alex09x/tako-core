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
use crate::wire::{Frame, VERSION};
use serde_json::json;
use std::io::Write;

#[test]
fn the_last_failure_ends_the_tries() {
    let mut place = Place::default();
    let mut retry = Retry::default();
    let start = Instant::now();
    let open = || Err("no such host".into());
    let next = retry.next(&mut place, "first".into(), open).unwrap();
    assert_eq!(next.unwrap().err().unwrap(), "no such host");
    assert!(start.elapsed() >= Duration::from_secs(1));
    assert_eq!(retry.count, 1);
    for (count, failure) in [
        (SECONDS.len(), "cannot reach the server: ssh: no route"),
        (
            0,
            "cannot reach the server: me@box: Permission denied (publickey).",
        ),
        (1, "cannot reach the server: Host key verification failed."),
    ] {
        retry.count = count;
        let open = || panic!("another try");
        let end = retry.next(&mut place, failure.into(), open);
        assert_eq!(end.err().unwrap(), failure);
        assert_eq!(retry.count, count);
    }
}

/// Goes on as soon as there is an answer, and waits for none longer than any
/// other request does.
#[test]
fn a_server_answers_or_does_not() {
    let answer = |version| {
        let hello = json!({"version":version,"enabled":["attach.ready"]});
        Frame::reply(0, &json!(0), Ok(hello))
    };
    let silent = "cannot reach the server: the server does not answer";
    let gone = "cannot reach the server: the server hung up";
    for (frame, open, end) in [
        (Some(answer(VERSION)), true, Ok(true)),
        (
            Some(answer(VERSION + 1)),
            true,
            Err("unsupported TRP version"),
        ),
        (None, true, Err(silent)),
        (None, false, Err(gone)),
    ] {
        let (stream, mut server) = UnixStream::pair().unwrap();
        let limit = Duration::from_millis(500);
        stream.set_read_timeout(Some(limit)).unwrap();
        if let Some(frame) = frame {
            frame.write(&mut server).unwrap();
        }
        server.flush().unwrap();
        let server = open.then_some(server);
        let (mut place, mut opened) = (Place::default(), None);
        let next = Retry::default().next(&mut place, "first".into(), || {
            opened = Some(Instant::now());
            Ok(Client::over(stream, None))
        });
        let took = opened.unwrap().elapsed();
        let next = next.unwrap().unwrap();
        let next = next.map(|client| client.enabled("attach.ready"));
        assert_eq!(next, end.map_err(str::to_owned));
        assert_eq!(took >= limit, end == Err(silent), "{end:?}: {took:?}");
        assert!(took < limit * 2, "{end:?}: {took:?}");
        drop(server);
    }
}
