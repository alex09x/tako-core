// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

//! One broker ends and another one starts.
use super::peer::Peer;
use super::*;
use std::fs::File;
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixListener;
use std::process::Stdio;
use std::time::{Duration, Instant};

#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_broker_can_start_as_soon_as_the_last_one_is_stopped() {
    let f = Fixture::new();
    let socket = f.0.join("run/broker.sock");
    for _ in 0..20 {
        f.ok(&["server", "start"]);
        let mut s = UnixStream::connect(&socket).unwrap();
        rpc(&mut s, 0, "hello", json!({"version":1}));
        rpc(&mut s, 0, "server.stop", json!({}));
        assert!(!socket.exists());
    }
}

/// It has removed its socket, but its process is still there with the lock.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_broker_waits_until_the_last_one_has_ended() {
    let f = Fixture::new();
    f.ok(&["server", "start"]);
    f.ok(&["server", "stop"]);
    let lock = File::open(f.0.join("run/broker.lock")).unwrap();
    // SAFETY: the file is open.
    assert_eq!(unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX) }, 0);
    let ending = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        drop(lock);
    });
    f.ok(&["server", "start"]);
    ending.join().unwrap();
}

#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_second_broker_ends_while_one_is_at_work() {
    let f = Fixture::new();
    f.ok(&["server", "start"]);
    let start = Instant::now();
    let second = f.command(&["server", "serve"]);
    let said = String::from_utf8(second.stderr).unwrap();
    assert_eq!(
        (second.status.code(), said.as_str()),
        (Some(1), "tako-server: already in use\n")
    );
    assert!(start.elapsed() < Duration::from_secs(4));
    f.ok(&["server", "status"]);
}

/// On Linux a connection to a broker that takes no more of them waits.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_second_broker_does_not_wait_for_a_busy_one() {
    let f = Fixture::new();
    f.ok(&["server", "start"]);
    f.ok(&["server", "stop"]);
    let run = f.0.join("run");
    let busy = File::open(run.join("broker.lock")).unwrap();
    let socket = run.join("broker.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    // SAFETY: both files are open.
    unsafe {
        assert_eq!(libc::flock(busy.as_raw_fd(), libc::LOCK_EX), 0);
        assert_eq!(libc::listen(listener.as_raw_fd(), 0), 0);
    }
    let _waiting = UnixStream::connect(&socket).unwrap();
    let mut second = Command::new(f.0.join("tako"))
        .env("TAKO_SERVER_DIR", &run)
        .args(["server", "serve"])
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let until = Instant::now() + Duration::from_secs(4);
    while second.try_wait().unwrap().is_none() {
        if Instant::now() >= until {
            second.kill().unwrap();
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(second.wait().unwrap().code(), Some(1));
}

/// A client can ask for more than its socket takes, and for a stop after that.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_broker_that_stops_gives_all_its_answers() {
    let f = Fixture::new();
    f.ok(&["server", "start"]);
    let mut p = Peer::new(&f);
    let layout = json!({"version":1,"windows":[],"note":"x".repeat(500_000)});
    p.ok(0, "layout.set", json!({"base":0,"layout":layout}));
    p.ok(0, "metadata.watch", json!({"scope":"server","since":"0"}));
    let start = Instant::now();
    let methods = ["layout.get", "layout.get", "layout.get", "server.stop"];
    for (id, method) in methods.iter().enumerate() {
        let ask = json!({"jsonrpc":"2.0","id":id,"method":method}).to_string();
        frame(&mut p.s, 0, 0, ask.as_bytes());
    }
    for id in 0..methods.len() {
        let (_, _, data) = receive(&mut p.s);
        let reply: Value = serde_json::from_slice(&data).unwrap();
        assert_eq!(reply["id"], id);
        assert_eq!(reply["result"]["layout"] == layout, id < 3);
    }
    assert_eq!(p.s.read(&mut [0]).unwrap(), 0);
    assert!(start.elapsed() < Duration::from_secs(4));
}

/// Nobody waits for a broker that has ended without one.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_broker_that_cannot_start_is_reported() {
    let f = Fixture::new();
    f.ok(&["server", "start"]);
    f.ok(&["server", "stop"]);
    let lock = f.0.join("run/broker.lock");
    fs::remove_file(&lock).unwrap();
    symlink("/dev/null", &lock).unwrap();
    let start = Instant::now();
    let failed = f.command(&["server", "start"]);
    let said = String::from_utf8(failed.stderr).unwrap();
    assert_eq!(
        (failed.status.success(), said.as_str()),
        (false, "tako: broker startup failed\n")
    );
    assert!(start.elapsed() < Duration::from_secs(8));
}
