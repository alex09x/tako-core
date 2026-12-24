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
use std::result::Result;

#[test]
fn the_last_failure_ends_the_tries() {
    let mut place = Place::default();
    let options = Options::default();
    let mut retry = Retry::default();
    let start = Instant::now();
    let open = || Err("no such host".into());
    let next = retry.next(&mut place, &options, "first", open).unwrap();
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
        let end = retry.next(&mut place, &options, failure, open);
        assert_eq!(end.err().unwrap(), failure);
        assert_eq!(retry.count, count);
    }
}

/// Somebody who waits for the rest of an answer asks again with the same end.
#[test]
fn an_answer_in_parts_has_no_more_time() {
    let (stream, mut server) = UnixStream::pair().unwrap();
    server.write_all(b"a part").unwrap();
    let now = Instant::now();
    let (mut place, options) = (Place::default(), Options::default());
    let mut wait = |until| wait(&mut place, &options, true, Some(&stream), until);
    assert!(matches!(wait(now), Ok(Pause::Over)));
    let later = now + Duration::from_secs(60);
    assert!(matches!(wait(later), Ok(Pause::Ready)));
}

/// Goes on as soon as there is an answer, and waits for none longer than any
/// other request does.
#[test]
fn a_server_answers_or_does_not() {
    let answer = |version| {
        let hello = json!({"version":version,"enabled":["attach.ready"]});
        let mut bytes = Vec::new();
        let frame = Frame::reply(0, &json!(0), Ok(hello));
        frame.write(&mut bytes).unwrap();
        bytes
    };
    let part = |count| answer(VERSION)[..count].to_vec();
    let mut refusal = Vec::new();
    let error = json!({"jsonrpc":"2.0","id":0,"error":{"message":"no such version"}});
    Frame::json(0, error).write(&mut refusal).unwrap();
    let silent = "cannot reach the server: the server does not answer";
    let gone = "cannot reach the server: the server hung up";
    let other = "unsupported TRP version";
    std::thread::scope(|all| {
        for (bytes, open, end) in [
            (answer(VERSION), true, Ok(true)),
            (answer(VERSION + 1), true, Err(other)),
            (refusal, true, Err("no such version")),
            (vec![], true, Err(silent)),
            (vec![], false, Err(gone)),
            // It has stopped in the middle.
            (part(5), true, Err(silent)),
            (part(12), true, Err(silent)),
            (part(40), true, Err(silent)),
            (part(40), false, Err(gone)),
        ] {
            all.spawn(move || answers(&bytes, open, end));
        }
    });
}

/// A server sends `bytes`, and stays or goes. This is the `end` of the try.
fn answers(bytes: &[u8], stays: bool, end: Result<bool, &str>) {
    let (stream, mut server) = UnixStream::pair().unwrap();
    let limit = Duration::from_millis(500);
    stream.set_read_timeout(Some(limit)).unwrap();
    server.write_all(bytes).unwrap();
    let server = stays.then_some(server);
    let (mut place, mut opened) = (Place::default(), None);
    let options = Options::default();
    let next = Retry::default().next(&mut place, &options, "first", || {
        opened = Some(Instant::now());
        Ok(Client::over(stream, None))
    });
    let took = opened.unwrap().elapsed();
    let next = next.unwrap().unwrap();
    let next = next.map(|client| client.enabled("attach.ready"));
    assert_eq!(next, end.map_err(str::to_owned));
    let silent = stays && end.is_err_and(|e| e.ends_with("does not answer"));
    assert_eq!(took >= limit, silent, "{end:?}: {took:?}");
    assert!(took < limit * 2, "{end:?}: {took:?}");
    drop(server);
}
