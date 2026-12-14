// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

use super::*;
use std::sync::atomic::{AtomicBool, Ordering};

#[test]
fn output_keeps_reading_after_a_signal() {
    static SEEN: AtomicBool = AtomicBool::new(false);
    let (stream, mut peer) = UnixStream::pair().unwrap();
    let mut client = Client {
        stream,
        child: None,
        id: 1,
        channel: 1,
        attached: true,
        hello: Value::Null,
        lost: false,
        on_signal: |p| SEEN.store(p["status"] == "working", Ordering::Relaxed),
    };
    Frame::json(
        1,
        json!({"jsonrpc":"2.0","method":"session.signal","params":{"status":"working"}}),
    )
    .write(&mut peer)
    .unwrap();
    Frame::packet(1, OUTPUT, b"alive").write(&mut peer).unwrap();
    Frame::packet(1, END, &[]).write(&mut peer).unwrap();
    assert_eq!(client.output().unwrap(), b"alive");
    assert!(SEEN.load(Ordering::Relaxed));
    assert_eq!(client.output().unwrap_err(), "session ended");
}

#[test]
fn second_attach_cannot_steal_the_active_stream() {
    let (stream, mut peer) = UnixStream::pair().unwrap();
    let mut c = Client {
        stream,
        child: None,
        id: 0,
        channel: 0,
        attached: false,
        hello: Value::Null,
        lost: false,
        on_signal: |_| {},
    };
    Frame::reply(1, &json!(1), Ok(json!({"attached":"a"})))
        .write(&mut peer)
        .unwrap();
    c.call("session.attach", json!({"name":"a"})).unwrap();
    assert_eq!(Frame::read(&mut peer).unwrap().stream, 1);
    Frame::packet(1, OUTPUT, b"still-a")
        .write(&mut peer)
        .unwrap();
    assert!(c.call("session.attach", json!({"name":"b"})).is_err());
    c.input(b"a").unwrap();
    let frame = Frame::read(&mut peer).unwrap();
    assert_eq!((frame.kind, frame.stream), (INPUT, 1));
    assert_eq!(c.output().unwrap(), b"still-a");
    Frame::packet(1, END, &[]).write(&mut peer).unwrap();
    assert!(c.output().is_err());
    Frame::reply(2, &json!(2), Ok(json!({"attached":"b"})))
        .write(&mut peer)
        .unwrap();
    c.call("session.attach", json!({"name":"b"})).unwrap();
    assert_eq!(Frame::read(&mut peer).unwrap().stream, 2);
}
