// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

//! A broker that may not open many files.
use super::*;
use std::os::unix::process::CommandExt;

/// A broker that is given `soft` files and can take `hard`.
fn broker(f: &Fixture, soft: libc::rlim_t, hard: libc::rlim_t) {
    let limit = libc::rlimit {
        rlim_cur: soft,
        rlim_max: hard,
    };
    let mut start = Command::new(f.0.join("tako"));
    start
        .env("TAKO_SERVER_DIR", f.0.join("run"))
        .env("ZMX_DIR", "/nonexistent")
        .args(["server", "start"])
        .current_dir(&f.0);
    // SAFETY: setrlimit may be called between fork and exec.
    unsafe {
        start.pre_exec(move || {
            assert_eq!(libc::setrlimit(libc::RLIMIT_NOFILE, &limit), 0);
            Ok(())
        });
    }
    let started = start.output().unwrap();
    assert!(started.status.success(), "{started:?}");
}

fn connect(f: &Fixture) -> UnixStream {
    let s = UnixStream::connect(f.0.join("run/broker.sock")).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    s
}

#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_broker_without_files_keeps_its_connections() {
    let f = Fixture::new();
    broker(&f, 40, 40);
    let mut first = connect(&f);
    rpc(&mut first, 0, "hello", json!({"version":1}));
    let others: Vec<_> = (0..40).map(|_| connect(&f)).collect();
    std::thread::sleep(Duration::from_millis(300));
    let unknown = rpc(&mut first, 0, "nothing", json!({}));
    assert_eq!(unknown["error"]["code"], -32000);
    drop(others);
    // Before they have gone, macOS closes the connection of a new client.
    let until = std::time::Instant::now() + Duration::from_secs(5);
    while !f.command(&["server", "status"]).status.success() {
        assert!(std::time::Instant::now() < until);
        std::thread::sleep(Duration::from_millis(20));
    }
    rpc(&mut first, 0, "nothing", json!({}));
}

/// One with 64 files could not answer half of these. A program in a session
/// still finds the limit that it knows.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_broker_takes_more_files_and_its_sessions_do_not() {
    let f = Fixture::new();
    broker(&f, 64, 1024);
    let mut all: Vec<_> = (0..60).map(|_| connect(&f)).collect();
    for s in &mut all {
        let hello = rpc(s, 0, "hello", json!({"version":1}));
        assert_eq!(hello["result"]["version"], 1);
    }
    let argv = ["/bin/sh", "-c", "echo files $(ulimit -n); sleep 30"];
    let create = json!({"name":"one","argv":argv});
    let created = rpc(&mut all[0], 0, "session.create", create);
    assert_eq!(created["result"]["name"], "one", "{created}");
    let until = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        let screen = rpc(&mut all[0], 0, "session.snapshot", json!({"name":"one"}));
        let text = screen["result"]["text"].as_str().unwrap();
        if text.trim_end() == "files 64" {
            break;
        }
        assert!(std::time::Instant::now() < until, "{text:?}");
        std::thread::sleep(Duration::from_millis(20));
    }
}
