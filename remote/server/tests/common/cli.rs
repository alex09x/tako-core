// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

//! The command line client on a real terminal: session "two" is the
//! terminal in which `tako` attaches to session "one".
use super::peer::Peer;
use super::*;
use std::time::Instant;

pub fn wait(what: &str, mut ok: impl FnMut() -> bool) {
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

pub fn screen(f: &Fixture, name: &str) -> String {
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

/// The terminal of session "two", this wide.
fn terminal(f: &Fixture, columns: u16) -> Peer {
    let mut p = Peer::new(f);
    let size = json!({"rows":24,"columns":columns});
    let params = json!({"name":"two","size":size,"accepted":true});
    p.ok(1, "session.attach", params);
    p.event(1, "session.ready");
    p
}

pub fn width(p: &mut Peer, columns: u8) {
    frame(&mut p.s, 1, 3, &[24, 0, columns, 0, 0, 0, 0, 0]);
}

/// Changes the width and types something. A size is applied before what
/// follows it on the stream is accepted.
pub fn resize(p: &mut Peer, columns: u8, typed: &[u8]) {
    width(p, columns);
    p.input(1, typed);
    p.event(1, "session.accepted");
}

/// Attaches to "one" on a terminal of 80 columns and waits for `text`.
/// Returns the terminal, and what sends a signal to the client.
fn attach_one(f: &Fixture, text: &str) -> (Peer, impl Fn(i32) + use<>) {
    client(f, f, "session attach one --reconnect", text)
}

/// The same for `tako ARGS`, in a terminal that can be on another server than
/// the session. It has colors, a mode and keyboard flags of its own. In the end
/// the exit code is on its screen, and then a tab, a line feed and a move to
/// the left of the first column, each with a character behind it. `args` can
/// have more for the shell to run: `args ; after` or `before ; args ; after`.
pub fn client(desk: &Fixture, f: &Fixture, args: &str, text: &str) -> (Peer, impl Fn(i32) + use<>) {
    let (dir, pid) = (f.0.display(), f.0.join("pid"));
    let own = format!(
        "echo $$ > {}; export TAKO_SERVER_DIR={dir}/run TAKO_TEST_SSH={dir}/ssh",
        pid.display()
    );
    let [before, args, then] = match args.split(" ; ").collect::<Vec<_>>()[..] {
        [args] => [":", args, ":"],
        [args, then] => [":", args, then],
        [before, args, then] => [before, args, then],
        _ => panic!("{args}"),
    };
    let start = format!("/bin/sh -c '{own}; exec {dir}/tako {args}'");
    let own = "\\033]10;#abcdef\\007\\033]4;2;#fedcba\\007\\033[?2004h\\033[>8u";
    let end = "printf \"code=$code\\t|\\n|\\r\\033[D+\\r\\n\"";
    let end = format!("code=$?; {then}; stty -onlcr; {end}; sleep 60");
    let script = format!("printf '{own}'; read go; {before}; {start}; {end}");
    desk.ok(&["session", "create", "two", "--", "/bin/sh", "-c", &script]);
    let mut p = terminal(desk, 80);
    p.input(1, b"\n");
    // Read here, or `resize` takes it for the answer to its own input.
    p.event(1, "session.accepted");
    p.output(1, text);
    // The text may come from what runs before the client.
    let read = || fs::read_to_string(&pid).unwrap_or_default();
    wait("the client", || read().ends_with('\n'));
    let pid: i32 = read().trim().parse().unwrap();
    // SAFETY: a signal to the client this test has started.
    let client = move |signal| assert_eq!(unsafe { libc::kill(pid, signal) }, 0);
    (p, client)
}

/// Sends a signal to the running server.
pub fn server(f: &Fixture) -> impl Fn(i32) + use<> {
    let status: Value = serde_json::from_str(&f.ok(&["server", "status"])).unwrap();
    let pid = status["pid"].as_i64().unwrap() as i32;
    // SAFETY: a signal to the server this test has started.
    move |signal| assert_eq!(unsafe { libc::kill(pid, signal) }, 0)
}

pub fn listens(f: &Fixture) -> bool {
    UnixStream::connect(f.0.join("run/broker.sock")).is_ok()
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

/// A window made smaller and back while there is no connection has the size
/// the session knows, but maybe not all of the text.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_terminal_resized_without_a_connection_is_drawn_anew() {
    let f = Fixture::new();
    // Draws once, whatever happens to the size later.
    let script = "stty -echo; printf '\\033[?1049h\\033[5;60Hon-the-right'; read x";
    f.ok(&["session", "create", "one", "--", "/bin/sh", "-c", script]);
    let (_, client) = attach_one(&f, "on-the-right");
    // Stops the client between two connections, however slow this machine is.
    loop {
        f.command(&["server", "stop"]);
        client(libc::SIGSTOP);
        if !listens(&f) {
            break;
        }
        client(libc::SIGCONT);
    }
    f.ok(&["server", "start"]);
    let mut p = terminal(&f, 40);
    resize(&mut p, 80, b"-");
    p.pending(1);
    client(libc::SIGCONT);
    p.output(1, "on-the-right");
}

/// Output that was on its way while the window became wider is where the old
/// width put it in the session, and somewhere else in the window. That the
/// session has taken the new size and later input does not change it.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_terminal_resized_before_output_came_is_drawn_anew() {
    let f = Fixture::new();
    let go = f.0.join("go");
    let script = format!(
        "stty -echo; printf '\\033[?1049h\\033[?7lup'
        until [ -e {} ]; do sleep 0.02; done; printf '\\033[5;95HX'
        while read l; do printf '\\033[1;1H<%s>' $l; done",
        go.display()
    );
    f.ok(&["session", "create", "one", "--", "/bin/sh", "-c", &script]);
    let (mut p, client) = attach_one(&f, "up");
    client(libc::SIGSTOP);
    fs::write(&go, "").unwrap();
    wait("the output", || screen(&f, "one").contains('X'));
    resize(&mut p, 100, b"typed\n");
    client(libc::SIGCONT);
    p.output(1, "<typed>");
    let column = |name| screen(&f, name).lines().find_map(|line| line.find('X'));
    assert_eq!((column("one"), column("two")), (Some(79), Some(94)));
    f.ok(&["server", "stop"]);
    wait("the session's screen", || column("two") == Some(79));
}

/// A client that has seen its server go waits before it tries again. While it
/// still has output to show, it does not know yet. It can be left either way,
/// and that is no failure.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_client_can_be_left_without_a_server() {
    for known in [true, false] {
        let (desk, f) = (Fixture::new(), Fixture::new());
        let script = "while :; do echo tick; sleep 0.05; done";
        f.ok(&["session", "create", "one", "--", "/bin/sh", "-c", script]);
        let (mut p, client) = client(&desk, &f, "session attach one --reconnect", "tick");
        if !known {
            client(libc::SIGSTOP);
            std::thread::sleep(Duration::from_millis(300));
        }
        server(&f)(libc::SIGKILL);
        wait("the end of the server", || !listens(&f));
        p.input(1, &[0x1c]);
        if !known {
            p.event(1, "session.accepted");
            client(libc::SIGCONT);
        }
        p.output(1, "code=0");
        assert!(known || !listens(&f), "it started another server");
    }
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

    for flag in ["--takeover", "--reconnect", "--resend"] {
        let refused = f.command(&["session", "view", "one", flag]);
        assert!(!refused.status.success(), "{flag}: {refused:?}");
    }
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

/// What a program draws first is for the size its terminal keeps.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_new_session_starts_with_the_size_it_has_without_a_client() {
    let f = Fixture::new();
    let script = "stty size; read x";
    f.ok(&["session", "create", "one", "--", "/bin/sh", "-c", script]);
    wait("the size", || !screen(&f, "one").trim().is_empty());
    assert_eq!(screen(&f, "one").trim(), "24 80");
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

/// It asks no server for that, and starts none.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn the_tool_tells_its_version() {
    let f = Fixture::new();
    let version = env!("CARGO_PKG_VERSION");
    assert_eq!(f.ok(&["--version"]), format!("tako {version}\n"));
    assert!(!f.0.join("run").exists());
}
