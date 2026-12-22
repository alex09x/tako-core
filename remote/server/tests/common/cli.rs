// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

//! The command line client on a real terminal: session "two" is the
//! terminal in which `tako` attaches to session "one".
use super::*;
use std::time::Instant;

fn wait(what: &str, mut ok: impl FnMut() -> bool) {
    let until = Instant::now() + Duration::from_secs(15);
    while !ok() {
        assert!(Instant::now() < until, "timed out: {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Runs `tako ARGS` in session "two" and leaves the exit code on its screen.
fn inside(f: &Fixture, args: &str) {
    let script = format!("{}/tako {args}; echo \"code=$?\"; sleep 60", f.0.display());
    f.ok(&["session", "create", "two", "--", "/bin/sh", "-c", &script]);
}

fn screen(f: &Fixture, name: &str) -> String {
    f.ok(&["session", "snapshot", name])
}

fn attached(f: &Fixture) -> (UnixStream, u32) {
    let mut s = UnixStream::connect(f.0.join("run/broker.sock")).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    rpc(&mut s, 0, "hello", json!({"version":1}));
    let size = [24, 0, 80, 0, 0, 0, 0, 0];
    let reply = rpc(
        &mut s,
        1,
        "session.attach",
        json!({"name":"two","size":size}),
    );
    assert!(reply["error"].is_null(), "{reply}");
    (s, 1)
}

/// The numbers of whole "tick_N," marks on a screen, in order. A mark may
/// go on in the next row.
fn ticks(text: &str) -> Vec<u32> {
    let text = text.replace(['\r', '\n'], "");
    let after = text.split("tick_").skip(1);
    after
        .filter_map(|t| t.split_once(',')?.0.parse().ok())
        .collect()
}

#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn attach_continues_the_same_screen_after_the_broker_went_away() {
    let f = Fixture::new();
    let script = "i=0; while :; do i=$((i+1)); printf 'tick_%s,' $i; sleep 0.1; done";
    f.ok(&["session", "create", "one", "--", "/bin/sh", "-c", script]);
    inside(&f, "session attach one --reconnect");
    wait("the first output", || ticks(&screen(&f, "two")).len() > 5);
    let before = *ticks(&screen(&f, "two")).last().unwrap();
    f.ok(&["server", "stop"]);
    wait("output after the break", || {
        ticks(&screen(&f, "two"))
            .last()
            .is_some_and(|last| *last > before + 15)
    });
    let seen = ticks(&screen(&f, "two"));
    assert!(seen.windows(2).all(|w| w[1] == w[0] + 1), "{seen:?}");
    assert!(seen[0] <= before, "the earlier screen is still there");
}

#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_takeover_ends_the_first_client_and_a_view_types_nothing() {
    let f = Fixture::new();
    let script = "stty -echo; echo up; while read l; do echo \"<$l>\"; done";
    f.ok(&["session", "create", "one", "--", "/bin/sh", "-c", script]);
    inside(&f, "session attach one --reconnect");
    let (mut two, n) = attached(&f);
    frame(&mut two, n, 1, b"typed\n");
    wait("the echo", || screen(&f, "one").contains("<typed>"));

    let refused = f.command(&["session", "attach", "one"]);
    let why = String::from_utf8_lossy(&refused.stderr).into_owned();
    assert!(
        !refused.status.success() && why.contains("already"),
        "{why}"
    );
    assert!(!screen(&f, "two").contains("code="), "still attached");
    // Standard input is empty here, so this client leaves right after.
    let taken = f.command(&["session", "attach", "one", "--takeover"]);
    assert!(taken.status.success(), "{taken:?}");
    wait("the end of the first client", || {
        screen(&f, "two").contains("code=1")
    });
    assert!(screen(&f, "two").contains("another client took over"));
    drop(two);
    f.ok(&["session", "close", "two"]);
    // The socket file stays; nobody listening on it is what frees the name.
    wait("the name", || {
        UnixStream::connect(f.0.join("run/s/two")).is_err()
    });

    inside(&f, "session view one");
    let (mut two, n) = attached(&f);
    wait("the screen", || screen(&f, "two").contains("<typed>"));
    frame(&mut two, n, 1, b"from-the-viewer\n");
    std::thread::sleep(Duration::from_millis(300));
    assert!(!screen(&f, "one").contains("from-the-viewer"));
    frame(&mut two, n, 1, &[0x1c]);
    wait("leaving the view", || screen(&f, "two").contains("code=0"));
    drop(two);
    f.ok(&["session", "close", "two"]);
    wait("the name again", || {
        UnixStream::connect(f.0.join("run/s/two")).is_err()
    });

    // Another width would wrap the lines elsewhere: better no picture.
    let mut one = UnixStream::connect(f.0.join("run/broker.sock")).unwrap();
    rpc(&mut one, 0, "hello", json!({"version":1}));
    let wide = json!({"name":"one","size":[24, 0, 100, 0, 0, 0, 0, 0]});
    assert!(rpc(&mut one, 1, "session.attach", wide)["error"].is_null());
    inside(&f, "session view one");
    wait("the refusal", || screen(&f, "two").contains("code=1"));
    let text = screen(&f, "two").replace('\n', "");
    assert!(text.contains("the session is 100x24"), "{text}");
    assert!(!text.contains("<typed>"), "{text}");
}

#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_large_piped_input_arrives_whole() {
    let f = Fixture::new();
    f.ok(&["server", "start"]);
    let script = "stty -icanon -echo; echo up; head -c 600000 | cksum";
    let mut run = Command::new(f.0.join("tako"))
        .env("TAKO_SERVER_DIR", f.0.join("run"))
        .args(["session", "run", "one", "--", "/bin/sh", "-c", script])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let data: Vec<u8> = (0..600_000)
        .map(|i| b"0123456789abcdef"[i * 7 % 16])
        .collect();
    // Until "up" the terminal is in line mode and drops long lines itself.
    let mut stdout = run.stdout.take().unwrap();
    let mut text = Vec::new();
    while !text.ends_with(b"up\r\n") {
        let mut byte = [0];
        stdout.read_exact(&mut byte).unwrap();
        text.push(byte[0]);
    }
    run.stdin.take().unwrap().write_all(&data).unwrap();
    stdout.read_to_end(&mut text).unwrap();
    assert!(run.wait().unwrap().success());
    let mut sum = Command::new("cksum")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    sum.stdin.take().unwrap().write_all(&data).unwrap();
    let sum = String::from_utf8(sum.wait_with_output().unwrap().stdout).unwrap();
    let text = String::from_utf8_lossy(&text).into_owned();
    assert!(text.contains(sum.trim()), "{sum} in {text}");
}

#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn metadata_and_retention_from_the_command_line() {
    let f = Fixture::new();
    let words = ["/bin/sh", "-c", "echo bye; exit 3"];
    let create = ["session", "create", "one", "--retain", "60,screen", "--"];
    f.ok(&[&create[..], &words[..]].concat());
    wait("the exit", || {
        f.ok(&["session", "info-live", "one"])
            .contains("\"code\":3")
    });
    assert!(screen(&f, "one").contains("bye"));

    let on = |args: &[&str]| {
        let base = ["server", "metadata", "--session", "one"];
        f.command(&[&base[..], args].concat())
    };
    let key = "example.org/title";
    assert!(on(&["set", key, "Build ✓"]).status.success());
    assert_eq!(on(&["get", key]).stdout, "Build ✓".as_bytes());
    let clash = on(&["set", key, "other", "--base", "new"]);
    assert!(!clash.status.success());
    assert!(String::from_utf8_lossy(&clash.stderr).contains("changed"));
    assert!(on(&["set", key, "second"]).status.success());
    assert_eq!(on(&["get", key]).stdout, b"second");
    let list = String::from_utf8(on(&["list", "example.org/"]).stdout).unwrap();
    assert!(
        list.contains(key) && list.contains("\"revision\":\"2\""),
        "{list}"
    );
    assert!(on(&["delete", key]).status.success());
    assert!(!on(&["get", key]).status.success());
    // The server's own values are another scope.
    assert!(
        !f.command(&["server", "metadata", "get", key])
            .status
            .success()
    );
}
