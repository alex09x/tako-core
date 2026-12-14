// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

//! Opt-in capacity test. Isolate the broker, keep real PTYs open together,
//! measure list latency and check input/output on one session at each step.
use serde_json::{Value, json};
use std::{
    fs,
    io::{Read, Write},
    os::unix::{fs::PermissionsExt, net::UnixStream},
    path::PathBuf,
    process::Command,
    time::{Duration, Instant},
};

struct Pool {
    root: PathBuf,
    names: Vec<String>,
    broker: UnixStream,
}

fn call(s: &mut UnixStream, method: &str, params: Value) -> Value {
    let body = json!({"jsonrpc":"2.0","id":1,"method":method,"params":params}).to_string();
    let mut h = *b"TR1\0\0\0\0\0\0\0\0\0";
    h[8..].copy_from_slice(&(body.len() as u32).to_be_bytes());
    s.write_all(&h).unwrap();
    s.write_all(body.as_bytes()).unwrap();
    s.read_exact(&mut h).unwrap();
    assert_eq!(&h[..8], b"TR1\0\0\0\0\0");
    let len = u32::from_be_bytes(h[8..].try_into().unwrap()) as usize;
    assert!(len <= 1_048_576);
    let mut buf = vec![0; len];
    s.read_exact(&mut buf).unwrap();
    let v: Value = serde_json::from_slice(&buf).unwrap();
    assert!(v["error"].is_null(), "{method}: {v}");
    v["result"].clone()
}

impl Drop for Pool {
    fn drop(&mut self) {
        let cli = self.root.join("tako");
        let cleanup = |args: &[&str]| {
            Command::new(&cli)
                .env("TAKO_SERVER_DIR", &self.root)
                .args(args)
                .output()
                .is_ok_and(|v| v.status.success())
        };
        for name in &self.names {
            if !cleanup(&["session", "close", name]) {
                eprintln!("check remaining session {name} in {}", self.root.display());
                return;
            }
        }
        if cleanup(&["server", "stop"]) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }
}

#[test]
#[ignore = "explicit isolated load test only"]
fn scale_real_ptys() {
    let limit: usize = std::env::var("TAKO_SCALE").unwrap().parse().unwrap();
    assert!((1..=500).contains(&limit));
    let root = PathBuf::from(format!("/tmp/trp-load-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
    let cli = root.join("tako");
    fs::copy(env!("CARGO_BIN_EXE_tako-server"), &cli).unwrap();
    fs::copy(
        std::env::var_os("TAKO_TEST_SESSION").unwrap(),
        root.join("tako-session"),
    )
    .unwrap();
    let command = || {
        let mut c = Command::new(&cli);
        c.env("TAKO_SERVER_DIR", &root).current_dir(&root);
        c
    };
    assert!(
        command()
            .args(["server", "start"])
            .output()
            .unwrap()
            .status
            .success()
    );
    let broker = UnixStream::connect(root.join("broker.sock")).unwrap();
    broker
        .set_read_timeout(Some(Duration::from_secs(30)))
        .unwrap();
    let mut pool = Pool {
        root: root.clone(),
        names: vec![],
        broker,
    };
    call(&mut pool.broker, "hello", json!({"version":1}));
    for i in 1..=limit {
        let name = format!("load-{i}");
        call(
            &mut pool.broker,
            "session.create",
            json!({"name":name,"argv":["/bin/cat"]}),
        );
        pool.names.push(name);
        if ![1, 10, 50, 100, 500, limit].contains(&i) {
            continue;
        }
        let mut times = vec![];
        for _ in 0..10 {
            let start = Instant::now();
            let items = call(&mut pool.broker, "session.list", json!({}));
            times.push(start.elapsed().as_micros());
            assert_eq!(items.as_array().unwrap().len(), i);
        }
        times.sort_unstable();
        let sample = command().args(["server", "bench", "20"]).output().unwrap();
        assert!(sample.status.success(), "{sample:?}");
        let value: Value = serde_json::from_slice(&sample.stdout).unwrap();
        println!(
            "{}",
            json!({"idle_sessions":i,"list_median_us":(times[4]+times[5])/2,
            "list_max_us":times[9],"pty_extra":value["pty_cat_round_trip"]})
        );
    }
}
