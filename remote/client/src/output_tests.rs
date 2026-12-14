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
