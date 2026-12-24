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
use crate::wire::INPUT;

/// A client with an open stream, and a server that reads nothing.
fn stuck() -> (Client, UnixStream) {
    let (stream, server) = UnixStream::pair().unwrap();
    let limit = Some(Duration::from_secs(10));
    server.set_read_timeout(limit).unwrap();
    let mut client = Client::over(stream, None);
    (client.attached, client.channel) = (true, 1);
    (client, server)
}

/// Frames of different sizes, more than a socket holds.
fn many(client: &mut Client) -> Vec<Vec<u8>> {
    let all: Vec<_> = (0..300).map(|n| vec![n as u8; n * 13 % 7000]).collect();
    for data in &all {
        client.put(Frame::packet(1, INPUT, data)).unwrap();
    }
    all
}

/// The data of the next frames, in a thread of its own.
fn reads(
    mut server: UnixStream,
    count: usize,
) -> std::thread::JoinHandle<(Vec<Vec<u8>>, UnixStream)> {
    std::thread::spawn(move || {
        let all = (0..count).map(|_| Frame::read(&mut server).unwrap().data);
        (all.collect(), server)
    })
}

#[test]
fn nobody_waits_for_a_server_that_reads_nothing() {
    let (mut client, server) = stuck();
    let start = Instant::now();
    let all = many(&mut client);
    assert!(client.flush().unwrap());
    let sent = client.unsent.sent;
    assert!(sent > 0);
    assert!(start.elapsed() < Duration::from_secs(1));
    assert!(client.unsent.room() < MOST);
    // It reads after all. Every frame comes once, whole and in its place.
    let reader = reads(server, all.len());
    while client.flush().unwrap() {
        wait_for_room(&client.stream, Duration::from_secs(10));
    }
    let (got, mut server) = reader.join().unwrap();
    assert!(got == all);
    assert!(client.unsent.sent > sent);
    assert_eq!(client.unsent.room(), MOST);
    // Nothing is left of them for the next one.
    client.send(Frame::packet(1, INPUT, b"last")).unwrap();
    assert_eq!(Frame::read(&mut server).unwrap().data, b"last");
}

/// The one that waits comes after those that did not.
#[test]
fn the_order_stays() {
    let (mut client, server) = stuck();
    let mut all = many(&mut client);
    assert!(client.flush().unwrap());
    let reader = reads(server, all.len() + 1);
    client.send(Frame::packet(1, INPUT, b"last")).unwrap();
    all.push(b"last".to_vec());
    assert!(reader.join().unwrap().0 == all);
}

#[test]
fn a_user_who_leaves_waits_a_second_at_most() {
    let (mut client, server) = stuck();
    many(&mut client);
    let start = Instant::now();
    assert_eq!(client.leave().unwrap_err(), "the server does not answer");
    assert!((FAREWELL..FAREWELL * 3).contains(&start.elapsed()));
    assert!(client.lost);
    drop(server);
    // The server that has gone is another matter.
    let (mut client, server) = stuck();
    drop(server);
    assert_eq!(client.leave().unwrap_err(), "the server hung up");
    // A server that reads hears of it.
    let (mut client, mut server) = stuck();
    client.leave().unwrap();
    assert_eq!(Frame::read(&mut server).unwrap().kind, END);
}
