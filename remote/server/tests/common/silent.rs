/*
 * tako-core — remote terminal sessions
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako-core
 * SPDX-License-Identifier: MIT
 */

//! A connection without any sign of life. The test takes the place of the
//! server.
use super::cli::{client, width};
use super::stalled::{START, joining, listen, ready};
use super::*;
use std::os::unix::net::UnixListener;

/// The next connection of the client gets this output.
fn show(server: &UnixListener, text: &str) -> UnixStream {
    let (mut s, answer) = joining(server, &peer::ALL, "session.attach");
    s.write_all(&answer).unwrap();
    ready(&mut s);
    frame(&mut s, 1, 2, text.as_bytes());
    s
}

/// The client asks whether the server is still there.
fn pinged(s: &mut UnixStream) -> Value {
    let (stream, _, data) = receive(s);
    let ping: Value = serde_json::from_slice(&data).unwrap();
    assert_eq!((stream, &ping["method"]), (0, &json!("connection.ping")));
    ping["id"].clone()
}

fn answer(s: &mut UnixStream, id: Value) {
    let pong = json!({"jsonrpc":"2.0","id":id,"result":{}});
    frame(s, 0, 0, pong.to_string().as_bytes());
}

/// A network can swallow everything and never say that the connection is gone.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_connection_that_is_only_silent_counts_as_lost() {
    let (desk, f) = (Fixture::new(), Fixture::new());
    let server = listen(&f);
    let args = format!("{START}session attach one --reconnect ; :");
    let (mut p, _) = client(&desk, &f, &args, "go");
    let mut s = show(&server, "shown");
    p.output(1, "shown");
    let id = pinged(&mut s);
    answer(&mut s, id);
    // From now on there is no answer.
    pinged(&mut s);
    pinged(&mut s);
    let _next = show(&server, " again");
    p.output(1, "again");
    // The old one is closed.
    s.read_to_end(&mut Vec::new()).unwrap();
}

/// Somebody stops the client. The answer comes meanwhile, and the window gets
/// another size, which is the first that the client hears of.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_client_that_was_stopped_keeps_its_connection() {
    let (desk, f) = (Fixture::new(), Fixture::new());
    let server = listen(&f);
    let args = format!("{START}session attach one --reconnect ; :");
    let (mut p, signal) = client(&desk, &f, &args, "go");
    let mut s = show(&server, "shown");
    p.output(1, "shown");
    let id = pinged(&mut s);
    signal(libc::SIGSTOP);
    answer(&mut s, id);
    width(&mut p, 70);
    std::thread::sleep(Duration::from_secs(11));
    signal(libc::SIGCONT);
    assert_eq!(receive(&mut s), (1, 3, vec![24, 0, 70, 0, 0, 0, 0, 0]));
    pinged(&mut s);
    frame(&mut s, 1, 2, b" again");
    p.output(1, "again");
}
