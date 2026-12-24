// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

//! Integration tests use a disposable private broker. Set TAKO_TEST_SESSION to
//! the pinned runtime for the real PTY checks. No SSH or operator sockets.
use serde_json::{Value, json};
use std::fs;
use std::io::{Read, Write};
use std::os::unix::{
    fs::{PermissionsExt, symlink},
    net::UnixStream,
};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::Duration;

struct Fixture(PathBuf);

#[path = "common/attach_signal.rs"]
mod attach_signal;

#[path = "common/reuse.rs"]
mod reuse;

#[path = "common/forget.rs"]
mod forget;

#[path = "common/cli.rs"]
mod cli;

#[path = "common/peer.rs"]
mod peer;

#[path = "common/negotiated.rs"]
mod negotiated;

#[path = "common/refusals.rs"]
mod refusals;

#[path = "common/codes.rs"]
mod codes;

#[path = "common/older.rs"]
mod older;

#[path = "common/metadata.rs"]
mod metadata;

#[path = "common/chaos.rs"]
mod chaos;

#[path = "common/restart.rs"]
mod restart;

#[path = "common/width.rs"]
mod width;

#[path = "common/files.rs"]
mod files;

#[path = "common/viewer.rs"]
mod viewer;

#[path = "common/leave.rs"]
mod leave;

#[path = "common/lost.rs"]
mod lost;

#[path = "common/stalled.rs"]
mod stalled;

#[path = "common/stuck.rs"]
mod stuck;

#[path = "common/pasted.rs"]
mod pasted;

#[path = "common/late.rs"]
mod late;

#[path = "common/piped.rs"]
mod piped;

#[path = "common/silent.rs"]
mod silent;

#[path = "common/identity.rs"]
mod identity;

#[path = "common/tool.rs"]
mod tool;

impl Fixture {
    fn new() -> Self {
        static ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let path = PathBuf::from(format!(
            "/tmp/trp-{}-{}",
            std::process::id(),
            ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        let place = |program: &Path, name| {
            let here = path.join(name);
            // macOS checks every program path before its first start, one at a
            // time. With hard links it can mix up their paths. It kills the
            // process then, as there is no such file.
            if cfg!(target_os = "macos") {
                symlink(program, here).unwrap();
            } else if fs::hard_link(program, &here).is_err() {
                fs::copy(program, here).unwrap();
            }
        };
        place(env!("CARGO_BIN_EXE_tako-server").as_ref(), "tako");
        let runtime = std::env::var_os("TAKO_TEST_SESSION").expect("TAKO_TEST_SESSION required");
        place(runtime.as_ref(), "tako-session");
        Self(path)
    }

    fn command(&self, args: &[&str]) -> Output {
        Command::new(self.0.join("tako"))
            .env("TAKO_SERVER_DIR", self.0.join("run"))
            .env("ZMX_DIR", "/nonexistent")
            .env("TAKO_TEST_SSH", self.0.join("ssh"))
            .args(args)
            .current_dir(&self.0)
            .output()
            .unwrap()
    }

    fn ok(&self, args: &[&str]) -> String {
        let result = self.command(args);
        assert!(result.status.success(), "{args:?} {result:?}");
        String::from_utf8(result.stdout).unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        // No program of a test goes on after it, however the test has ended.
        let list = self.command(&["--json", "session", "list"]).stdout;
        let list: Value = serde_json::from_slice(&list).unwrap_or_default();
        let listed = list["result"].as_array().into_iter().flatten();
        let listed = listed.filter_map(|session| session["name"].as_str());
        for name in ["one", "two"].into_iter().chain(listed) {
            self.command(&["session", "close", name]);
        }
        self.command(&["server", "stop"]);
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn frame(s: &mut UnixStream, channel: u32, kind: u8, data: &[u8]) {
    let mut buf = vec![b'T', b'R', b'1', kind];
    buf.extend(channel.to_be_bytes());
    buf.extend((data.len() as u32).to_be_bytes());
    buf.extend(data);
    s.write_all(&buf).unwrap();
}

fn receive(s: &mut UnixStream) -> (u32, u8, Vec<u8>) {
    let mut h = [0; 12];
    s.read_exact(&mut h).unwrap();
    assert_eq!(&h[..3], b"TR1");
    let mut data = vec![0; u32::from_be_bytes(h[8..].try_into().unwrap()) as usize];
    s.read_exact(&mut data).unwrap();
    (u32::from_be_bytes(h[4..8].try_into().unwrap()), h[3], data)
}

fn rpc(s: &mut UnixStream, n: u32, method: &str, params: Value) -> Value {
    frame(
        s,
        n,
        0,
        json!({"jsonrpc":"2.0","id":n,"method":method,"params":params})
            .to_string()
            .as_bytes(),
    );
    loop {
        let (ch, kind, data) = receive(s);
        if kind == 0 && ch == n {
            return serde_json::from_slice(&data).unwrap();
        }
    }
}

#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn trp_published_hello_and_failure_contract() {
    let f = Fixture::new();
    f.ok(&["server", "start"]);
    let mut s = UnixStream::connect(f.0.join("run/broker.sock")).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    assert_eq!(
        rpc(&mut s, 0, "hello", json!({"version":2}))["error"]["code"],
        -32000
    );
    let vectors: Value =
        serde_json::from_str(include_str!("../../tests/trp-v1-vectors.json")).unwrap();
    frame(
        &mut s,
        0,
        0,
        vectors[0]["payload"].as_str().unwrap().as_bytes(),
    );
    let (ch, kind, bytes) = receive(&mut s);
    assert_eq!((ch, kind), (0, 0));
    let hello: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(hello["id"], 1);
    assert_eq!(hello["result"]["version"], 1);
    assert_eq!(hello["result"]["streams"], 32);
    assert!(
        hello["result"]["features"]
            .as_array()
            .unwrap()
            .contains(&json!("session.run"))
    );
    assert_eq!(
        rpc(&mut s, 0, "unsupported", json!({}))["error"]["code"],
        -32000
    );
    assert_eq!(
        rpc(&mut s, 0, "session.list", json!({}))["result"],
        json!([])
    );
}

#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn detaching_a_running_program_does_not_wait_for_its_exit() {
    let f = Fixture::new();
    f.ok(&["server", "start"]);
    let mut s = UnixStream::connect(f.0.join("run/broker.sock")).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    rpc(&mut s, 0, "hello", json!({"version":1}));
    let params = json!({"name":"one","argv":["/bin/cat"],"size":[24,0,80,0,0,0,0,0]});
    assert_eq!(
        rpc(&mut s, 1, "session.run", params)["result"]["attached"],
        "one"
    );
    frame(&mut s, 1, 4, &[]);
    s.set_read_timeout(Some(Duration::from_millis(750)))
        .unwrap();
    loop {
        let (stream, kind, bytes) = receive(&mut s);
        if kind == 4 {
            assert_eq!(stream, 1);
            assert!(bytes.is_empty());
            break;
        }
    }
    assert_eq!(
        rpc(&mut s, 0, "session.info", json!({"name":"one"}))["result"]["name"],
        "one"
    );
}

#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn two_real_ptys_reconnect_and_survive_broker_restart() {
    let f = Fixture::new();
    let mut pids = vec![];
    for name in ["one", "two"] {
        let result = f.ok(&[
            "session",
            "create",
            name,
            "--",
            "/bin/sh",
            "-c",
            "stty -echo; echo ready; while read line; do echo got-$line; stty size; done",
        ]);
        pids.push(serde_json::from_str::<Value>(&result).unwrap()["pid"].clone());
    }
    assert_ne!(pids[0], pids[1]);
    assert!(!f.command(&["session", "create", "one"]).status.success());
    assert!(
        !f.command(&["session", "attach", "nonexistent"])
            .status
            .success()
    );
    let mut s = UnixStream::connect(f.0.join("run/broker.sock")).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    assert!(rpc(&mut s, 0, "session.list", json!({}))["error"].is_object());
    assert_eq!(
        rpc(&mut s, 0, "hello", json!({"version":1}))["result"]["version"],
        1
    );
    let size = [28, 0, 80, 0, 0, 0, 0, 0];
    let refusal = rpc(
        &mut s,
        1,
        "session.attach",
        json!({"name":"one","size":size,"identity":{"pid":-1}}),
    );
    assert!(
        refusal["error"]["message"]
            .as_str()
            .unwrap()
            .contains("replaced")
    );
    for (n, name) in [(1, "one"), (2, "two")] {
        for _ in 0..50 {
            if f.ok(&["session", "snapshot", name]).contains("ready") {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(
            rpc(
                &mut s,
                n,
                "session.attach",
                json!({"name":name,"size":size})
            )["result"]["attached"],
            name
        );
    }
    assert!(!f.command(&["session", "attach", "one"]).status.success());
    let event = rpc(
        &mut s,
        0,
        "session.signal",
        json!({"name":"two","status":"working"}),
    );
    assert_eq!(event["result"]["queued"], true);
    let list = f.ok(&["--json", "session", "list"]);
    let result = serde_json::from_str::<Value>(&list).unwrap();
    assert_eq!(result["result"][1]["signal"]["status"], "working");
    assert!(result["result"][0]["signal"]["status"].is_null());
    frame(&mut s, 1, 3, &[33, 0, 99, 0, 0, 0, 0, 0]);
    frame(&mut s, 1, 1, b"alpha\n");
    frame(&mut s, 2, 1, b"beta\n");
    let mut text = [String::new(), String::new()];
    while !text[0].contains("33 99") || !text[1].contains("28 80") {
        let (n, kind, bytes) = receive(&mut s);
        if kind == 2 {
            text[n as usize - 1].push_str(&String::from_utf8_lossy(&bytes));
        }
    }
    assert!(text[0].contains("got-alpha") && !text[0].contains("beta"));
    assert!(text[1].contains("got-beta") && !text[1].contains("alpha"));
    drop(s);
    f.ok(&["server", "stop"]);
    for _ in 0..100 {
        if !f.0.join("run/broker.sock").exists() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let list = f.ok(&["--json", "session", "list"]);
    let result = serde_json::from_str::<Value>(&list).unwrap();
    for i in 0..2 {
        assert_eq!(result["result"][i]["pid"], pids[i]);
    }
    assert!(f.ok(&["session", "snapshot", "one"]).contains("got-alpha"));
    assert!(!f.ok(&["session", "snapshot", "two"]).contains("alpha"));
}

#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn run_waits_for_attach_and_delivers_output_and_exit() {
    let f = Fixture::new();
    for i in 0..5 {
        let name = format!("quick-{i}");
        let result = f.command(&[
            "session",
            "run",
            &name,
            "--",
            "/bin/sh",
            "-c",
            "printf '%s' \"$1\"; exit 37",
            "sh",
            "hello $HOME; *",
        ]);
        assert_eq!(result.status.code(), Some(37), "{result:?}");
        let out = String::from_utf8(result.stdout).unwrap();
        assert_eq!(out, "hello $HOME; *");
        let eof = f.command(&["session", "run", &format!("empty-{i}"), "--", "/bin/cat"]);
        assert!(eof.status.success() && eof.stdout.is_empty(), "{eof:?}");
    }
    let event = f.ok(&["session","run","agent","--","/bin/sh","-c",
        r#""$TAKO_REMOTE_CLI" agent event permission_request && "$TAKO_REMOTE_CLI" --json session list"#]);
    assert!(
        event.contains("needs_approval") && event.contains("pause"),
        "{event:?}"
    );
}

#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn run_drains_unterminated_pipe_line() {
    let f = Fixture::new();
    let mut child = Command::new(f.0.join("tako"))
        .env("TAKO_SERVER_DIR", f.0.join("run"))
        .args([
            "session",
            "run",
            "one",
            "--",
            "/bin/sh",
            "-c",
            "cat; printf finished",
        ])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(b"partial").unwrap();
    // A busy machine can take seconds to start the server and the session.
    let begun = std::time::Instant::now();
    while child.try_wait().unwrap().is_none() {
        if begun.elapsed() > Duration::from_secs(15) {
            child.kill().unwrap();
            panic!("still running: {:?}", child.wait_with_output());
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    println!("ended after {:?}", begun.elapsed());
    let result = child.wait_with_output().unwrap();
    assert_eq!(result.stdout, b"partialfinished");
    assert!(result.status.success());
}

#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn first_attach_and_reattach_replay_the_saved_screen_once() {
    let f = Fixture::new();
    f.ok(&[
        "session",
        "create",
        "one",
        "--",
        "/bin/sh",
        "-c",
        "printf 'before-attach\\n'; exec /bin/cat",
    ]);
    for _ in 0..50 {
        if f.ok(&["session", "snapshot", "one"])
            .contains("before-attach")
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(
        f.ok(&["session", "snapshot", "one"])
            .contains("before-attach")
    );
    for _ in 0..2 {
        let mut s = UnixStream::connect(f.0.join("run/broker.sock")).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        rpc(&mut s, 0, "hello", json!({"version":1}));
        let result = rpc(
            &mut s,
            1,
            "session.attach",
            json!({"name":"one","size":[24,0,80,0,0,0,0,0]}),
        );
        assert_eq!(result["result"]["attached"], "one", "{result}");
        frame(&mut s, 1, 1, b"after-attach\n");
        let mut out = String::new();
        while !out.contains("after-attach") {
            let (_, kind, bytes) = receive(&mut s);
            if kind == 2 {
                out.push_str(&String::from_utf8_lossy(&bytes));
            }
        }
        assert_eq!(out.matches("before-attach").count(), 1, "{out:?}");
        drop(s);
        // The next one can attach when the session has seen this one go.
        let used = || {
            f.ok(&["session", "info-live", "one"])
                .contains("\"clients\":1")
        };
        for _ in 0..250 {
            if !used() {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!used());
    }
}
