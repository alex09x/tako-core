// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

use super::*;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

#[test]
fn output_keeps_reading_after_a_signal() {
    static SEEN: AtomicBool = AtomicBool::new(false);
    let (stream, mut peer) = UnixStream::pair().unwrap();
    let mut client = Client::over(stream, None)
        .with_signals(|p| SEEN.store(p["status"] == "working", Ordering::Relaxed));
    (client.channel, client.attached) = (1, true);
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

/// What the system calls it depends on the moment and on the system.
#[test]
fn a_connection_that_ends_has_one_name() {
    use io::ErrorKind::*;
    let (stream, _peer) = UnixStream::pair().unwrap();
    for (kinds, text) in [
        (&[UnexpectedEof, ConnectionReset, BrokenPipe][..], "hung up"),
        (&[WouldBlock, TimedOut], "does not answer"),
    ] {
        for kind in kinds {
            let mut c = Client::over(stream.try_clone().unwrap(), None);
            assert_eq!(c.broken((*kind).into()), format!("the server {text}"));
            assert!(c.lost);
        }
    }
}

#[test]
fn second_attach_cannot_steal_the_active_stream() {
    let (stream, mut peer) = UnixStream::pair().unwrap();
    let mut c = Client::over(stream, None);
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

/// The server ends the session's stream, and the client can ask for more.
#[test]
fn a_session_can_be_left_before_the_answer() {
    let (stream, mut peer) = UnixStream::pair().unwrap();
    let limit = Some(Duration::from_secs(1));
    peer.set_read_timeout(limit).unwrap();
    let mut c = Client::over(stream, None);
    let n = c.ask("session.attach", json!({"name":"a"})).unwrap();
    let left = c.answer_or_leave("session.attach", n, |_, _| Ok(Pause::Left));
    assert_eq!(left, Ok(None));
    for kind in [JSON, END] {
        let frame = Frame::read(&mut peer).unwrap();
        assert_eq!((frame.kind, frame.stream), (kind, 1));
    }
    // It was attached by then.
    for frame in [
        Frame::reply(1, &json!(1), Ok(json!({"attached":"a"}))),
        Frame::packet(1, OUTPUT, b"late"),
        Frame::packet(1, END, &[]),
        Frame::reply(0, &json!(2), Ok(json!(["a"]))),
        Frame::reply(2, &json!(3), Ok(json!({"attached":"a"}))),
        Frame::packet(2, OUTPUT, b"new"),
    ] {
        frame.write(&mut peer).unwrap();
    }
    assert_eq!(c.list(), Ok(json!(["a"])));
    c.call("session.attach", json!({"name":"a"})).unwrap();
    assert_eq!(c.output().unwrap(), b"new");
}

#[test]
fn a_notification_before_a_reply_is_kept_not_taken_for_it() {
    let (stream, mut peer) = UnixStream::pair().unwrap();
    let mut c = Client::over(stream, None);
    let changed = json!({"jsonrpc":"2.0","method":"metadata.changed","params":{"watch":1}});
    Frame::json(0, changed.clone()).write(&mut peer).unwrap();
    let refusal = json!({"code":-32000,"message":"no","data":{"code":"conflict"}});
    Frame::json(0, json!({"jsonrpc":"2.0","id":1,"error":refusal}))
        .write(&mut peer)
        .unwrap();
    assert_eq!(c.call("metadata.apply", json!({})).unwrap_err(), "no");
    assert_eq!(c.refusal["code"], "conflict");
    assert!(!c.lost, "a refusal is not a lost connection");
    assert_eq!(c.notice().unwrap(), changed);
    // Waiting for a notice must not leave the next call without a limit.
    c.notices.clear();
    Frame::json(0, changed.clone()).write(&mut peer).unwrap();
    assert_eq!(c.notice().unwrap(), changed);
    assert_eq!(c.stream.read_timeout().unwrap(), REPLY_LIMIT);
    drop(peer);
    assert!(c.notice().is_err() && c.lost);
}

/// Any program can print a request for another size. This one is the client's.
#[test]
fn the_grid_of_a_viewer_is_told_until_it_stops() {
    use super::super::{Options, resume::Place};
    static TOLD: Mutex<Vec<Option<Grid>>> = Mutex::new(Vec::new());
    let _own = crate::tests::TERMINAL.lock();
    let callbacks = Callbacks {
        grid: |grid| TOLD.lock().unwrap().push(grid),
        ..Callbacks::default()
    };
    let enabled: &[_] = &[
        "attach.ready",
        "attach.resume",
        "session.id",
        "session.view",
    ];
    let client = || {
        let (stream, peer) = UnixStream::pair().unwrap();
        std::thread::spawn(move || server(peer, enabled));
        let mut c = Client::over(stream, None).with_callbacks(callbacks);
        c.hello = json!({"enabled":enabled});
        c
    };
    let mut place = Place::default();
    for shown in [json!({"rows":24,"columns":80}), json!({"columns":80})] {
        client().aim(&mut place, &shown);
    }
    // This server refuses each view, and has no other way in.
    let view = Options {
        view: true,
        ..Options::default()
    };
    assert_eq!(client().join(None, "one", view).unwrap_err(), "no");
    assert!(client().join(None, "one", Options::default()).is_err());
    assert_eq!(*TOLD.lock().unwrap(), [Some((24, 80)), None]);
}

/// A peer that answers hello and session.info, enabling `features`, and
/// returns the methods it was asked for after that.
fn server(mut peer: UnixStream, features: &'static [&'static str]) -> Vec<String> {
    let mut asked = Vec::new();
    while let Ok(frame) = Frame::read(&mut peer) {
        let v: Value = serde_json::from_slice(&frame.data).unwrap();
        let method = v["method"].as_str().unwrap().to_owned();
        let result = match method.as_str() {
            "session.info" => Ok(json!({"sessionId":"11"})),
            _ => Err("no".to_owned()),
        };
        Frame::reply(frame.stream, &v["id"], result)
            .write(&mut peer)
            .unwrap();
        asked.push(format!("{method} {}", v["params"]));
    }
    assert!(!features.is_empty());
    asked
}

#[test]
fn nothing_is_asked_of_a_server_that_did_not_enable_it() {
    use super::super::Options;
    let _own = crate::tests::TERMINAL.lock();
    let takeover = Options {
        takeover: true,
        ..Options::default()
    };
    let view = Options {
        view: true,
        ..Options::default()
    };
    // Each lacks one feature that makes the request safe or possible.
    let all = ["attach.ready", "session.id", "attach.resume"];
    let cases: [(&'static [&'static str], Options); 5] = [
        (
            &["attach.resume", "session.id", "attach.takeover"],
            takeover,
        ),
        (
            &["attach.ready", "attach.resume", "attach.takeover"],
            takeover,
        ),
        (&["attach.ready", "session.id", "attach.resume"], takeover),
        (&["attach.ready", "session.view"], view),
        (&["attach.ready", "session.id", "attach.resume"], view),
    ];
    for (enabled, options) in cases {
        let (stream, peer) = UnixStream::pair().unwrap();
        let task = std::thread::spawn(move || server(peer, enabled));
        let mut c = Client::over(stream, None);
        c.hello = json!({"enabled":enabled});
        assert!(c.join(None, "one", options).is_err());
        let asked = task.join().unwrap();
        let harmless = |a: &String| a.starts_with("session.info");
        assert!(asked.iter().all(harmless), "{enabled:?}: {asked:?}");
    }
    let (stream, peer) = UnixStream::pair().unwrap();
    let task = std::thread::spawn(move || server(peer, &["all"]));
    let mut c = Client::over(stream, None);
    c.hello = json!({"enabled":all});
    assert!(c.join(None, "one", Options::default()).is_err());
    let asked = task.join().unwrap();
    assert!(
        asked[1].starts_with("session.attach") && !asked[1].contains("lease"),
        "{asked:?}"
    );
}
