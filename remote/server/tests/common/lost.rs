/*
 * tako-core — remote terminal sessions
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako-core
 * SPDX-License-Identifier: MIT
 */

//! What the user sees when the connection to a host is lost. A script takes
//! the place of ssh, and its host is this one.
use super::cli::{client, screen, wait};
use super::leave::restored;
use super::older::age;
use super::*;
use std::time::Instant;

/// It does what the files beside it say, and talks as the real one does. The
/// shell itself says nothing: it may tell that its child was killed.
const SSH: &str = r#"#!/bin/sh
exec 4>&2 2> /dev/null
cd "$(dirname "$0")" || exit 1
echo "$*" >> calls
says() { printf '%s\r\n' "$*" >&4; }
fails() { says "$*"; echo "$*" >> failures; exit 255; }
[ -e waits ] && says 'ssh: a warning'
while [ -e waits ]; do sleep 0.1; done
[ -e down ] && fails 'ssh: connect to host box port 22: Connection refused'
[ -e asks ] && fails 'me@box: Permission denied (publickey,password).'
says 'Authorized use only'
exec 3<&0
./tako server connect <&3 3<&- 2>&4 4>&- &
echo $! > bridge
wait $!
fails 'Connection to box closed by remote host.'
"#;
const LOST: &str = "tako: the connection is lost, trying again (Ctrl+\\ to detach)";
const CLOSED: &str = "tako: the connection is lost: Connection to box closed by remote host.";
/// It is longer than a row.
const REFUSED: [&str; 2] = [
    "tako: cannot reach the server: ssh: connect to host box port 22: Connection refu",
    "sed",
];
const DENIED: &str =
    "tako: cannot reach the server: me@box: Permission denied (publickey,password).";
/// The cursor is in a part of the screen that scrolls by itself.
pub const FULL: &str = "\\033[?1049h\\033[Htop\\033[24;1Hstatus\\033[4;9r\\033[?6h\\033[2;3H*";
/// The cursor is above some text, and keyboard flags are set.
const PLAIN: &str = "one\\n\\n%079d\\nfour\\033[2;1H\\033[>3u\\033[7mtwo three ";

/// A host with a session "one" that shows `picture`.
pub fn host(picture: &str) -> Fixture {
    if !cfg!(debug_assertions) {
        panic!("a release starts no stand-in for ssh");
    }
    let f = Fixture::new();
    let ssh = f.0.join("ssh");
    fs::write(&ssh, SSH).unwrap();
    fs::set_permissions(&ssh, fs::Permissions::from_mode(0o755)).unwrap();
    let script = format!("printf '{picture}'; while read -r x; do echo more; done");
    f.ok(&["session", "create", "one", "--", "/bin/sh", "-c", &script]);
    f
}

/// Ends the connection. The next ones meet what `then` says.
pub fn cut(f: &Fixture, then: &str) {
    if !then.is_empty() {
        fs::write(f.0.join(then), "").unwrap();
    }
    let bridge = f.0.join("bridge");
    wait("the process of the connection", || {
        fs::read_to_string(&bridge).is_ok_and(|pid| pid.ends_with('\n'))
    });
    let pid = fs::read_to_string(&bridge).unwrap().trim().parse().unwrap();
    fs::remove_file(bridge).unwrap();
    // SAFETY: a signal to a process of this test's own script.
    assert_eq!(unsafe { libc::kill(pid, libc::SIGKILL) }, 0);
}

/// Nothing stands in the way of the next connection any more.
pub fn mend(f: &Fixture, then: &str) {
    fs::remove_file(f.0.join(then)).unwrap();
}

/// The lines of a file that the script has written.
fn lines(f: &Fixture, name: &str) -> Vec<String> {
    let lines = fs::read_to_string(f.0.join(name)).unwrap();
    lines.lines().map(str::to_owned).collect()
}

/// The rows of the user's terminal down to the last one with text.
pub fn rows(desk: &Fixture) -> Vec<String> {
    let rows = screen(desk, "two");
    rows.trim_end()
        .lines()
        .map(|row| row.trim_end().to_owned())
        .collect()
}

/// Two long breaks in `tako ARGS`. The terminal shows `told` while there is no
/// connection, and its picture before and after.
fn breaks(f: &Fixture, args: &str, end: &str, told: Vec<String>) {
    let desk = Fixture::new();
    let (mut p, _) = client(&desk, f, args, end);
    let before = rows(&desk);
    let start = Instant::now();
    cut(f, "waits");
    p.output(1, "to detach)");
    assert!(start.elapsed() < Duration::from_secs(5));
    assert_eq!(rows(&desk), told);
    mend(f, "waits");
    wait("the picture", || rows(&desk) == before);
    // Another one is told again. Here the first try fails.
    cut(f, "down");
    wait("the first try", || lines(f, "failures").len() == 3);
    mend(f, "down");
    p.output(1, "to detach)");
    wait("the picture again", || rows(&desk) == before);
    // Only the first ssh may ask the user for something.
    let calls = lines(f, "calls");
    let batch: Vec<_> = calls.iter().map(|c| c.contains("BatchMode=yes")).collect();
    assert_eq!(batch, [false, true, true, true]);
}

fn a_full_screen_moves_up(f: &Fixture) {
    let mut told = vec![String::new(); 24];
    (told[3], told[22], told[23]) = ("  *".into(), "status".into(), LOST.into());
    breaks(f, "remote attach box one --reconnect", "*", told);
}

#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_long_break_moves_a_full_screen_up() {
    a_full_screen_moves_up(&host(FULL));
}

/// It cannot say what the client has missed, and gives its whole screen again.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn an_older_session_comes_back_like_any_other() {
    let f = host(FULL);
    age(&f, "one");
    a_full_screen_moves_up(&f);
}

#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_long_break_is_told_below_the_cursor() {
    let told = ["one", "two three", LOST, "four"]
        .map(str::to_owned)
        .to_vec();
    // It is the same terminal by another name.
    let args = "remote view box one 2>/dev/tty";
    breaks(&host(PLAIN), args, "three ", told);
}

/// Neither ssh nor the client writes anything, and the screen goes on.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_short_break_leaves_no_trace() {
    let (desk, f) = (Fixture::new(), host(FULL));
    let (mut p, _) = client(&desk, &f, "remote attach box one --reconnect", "*");
    // Its echo shows that the client has got everything up to here. The letter
    // is not in the picture, of which a part can still be on its way.
    p.input(1, b"z");
    p.output(1, "z");
    for _ in 0..10 {
        let start = Instant::now();
        cut(&f, "");
        wait("the next connection", || f.0.join("bridge").exists());
        // What is typed before that is for nobody.
        wait("the client", || {
            let info = f.ok(&["--json", "session", "info-live", "one"]);
            serde_json::from_str::<Value>(&info).unwrap()["result"]["writer"] == true
        });
        p.input(1, b"\n");
        let output = String::from_utf8(p.output(1, "more")).unwrap();
        // On a slow machine it was not that short.
        if start.elapsed() < Duration::from_millis(2900) {
            assert_eq!(output.trim_end(), "\r\nmore");
            return;
        }
        p.input(1, b"\x1c");
        p.output(1, "code=0");
    }
    panic!("each break was long");
}

#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn the_user_can_leave_while_the_client_connects_or_waits() {
    let said = "tako: detached while the connection was down";
    let end = ["code=0  |", "+        |"];
    let full = [&["", said], &end[..]].concat();
    let plain = [&["one", "two three", LOST, said], &end[..]].concat();
    for (picture, text, then, left) in
        [(FULL, "*", "waits", full), (PLAIN, "three ", "down", plain)]
    {
        let (desk, f) = (Fixture::new(), host(picture));
        let attach = "remote attach box one --reconnect";
        let (mut p, _) = client(&desk, &f, attach, text);
        cut(&f, then);
        p.output(1, "to detach)");
        if then == "down" {
            // The next pause has begun, and the user is not told again.
            wait("the second try", || lines(&f, "failures").len() == 3);
            std::thread::sleep(Duration::from_millis(100));
        }
        let start = Instant::now();
        p.input(1, b"\x1c");
        p.output(1, "code=0");
        assert!(start.elapsed() < Duration::from_secs(5));
        assert_eq!(rows(&desk), left);
        // The user's own keyboard flags, and none of the program's.
        let state = restored(&desk, "code=0");
        assert!(state.contains("[>8u") && !state.contains("[>3u"));
    }
}

/// It has its own way to leave, so the client does not end as if the user had
/// left.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_host_hears_of_tries_that_the_user_has_stopped() {
    let told = LOST.replace("Ctrl+\\ to detach", "Ctrl+C to stop");
    for (then, key, said) in [
        ("waits", b"\x03", &[CLOSED][..]),
        ("down", b"\x1c", &REFUSED),
    ] {
        let (desk, f) = (Fixture::new(), host(PLAIN));
        let attach = "remote attach box one --reconnect --no-detach-key";
        let (mut p, _) = client(&desk, &f, attach, "three ");
        cut(&f, then);
        p.output(1, "to stop)");
        p.input(1, key);
        p.output(1, "code=1");
        wait("the last row", || {
            rows(&desk).last().is_some_and(|row| row.starts_with('+'))
        });
        let end = ["code=1  |", "+        |"];
        let all = [&["one", "two three", &told], said, &end[..]].concat();
        assert_eq!(rows(&desk), all);
    }
}

/// The picture is above it, and the shell goes on below.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn the_reason_for_a_failure_has_its_own_row() {
    let attach = "remote attach box one --reconnect";
    for (args, picture, end, then, last, said) in [
        ("remote attach box one", FULL, "*", "", "status", CLOSED),
        (
            "remote attach box one",
            PLAIN,
            "three ",
            "",
            "two three",
            CLOSED,
        ),
        // Another try would not help.
        (attach, FULL, "*", "asks", "status", DENIED),
    ] {
        let (desk, f) = (Fixture::new(), host(picture));
        let (mut p, _) = client(&desk, &f, args, end);
        cut(&f, then);
        p.output(1, "code=1");
        let rows = rows(&desk);
        let at = rows.iter().position(|row| row == last).expect(last);
        let next: Vec<_> = rows[at + 1..].iter().map(String::as_str).collect();
        assert_eq!(next[..2], [said, "code=1  |"], "{args}: {rows:?}");
        assert_eq!(lines(&f, "calls").len(), 1 + usize::from(!then.is_empty()));
    }
}

/// Until the session is shown everything that ssh says is printed.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn what_ssh_says_before_is_for_the_user() {
    let (desk, f) = (Fixture::new(), host(""));
    let program = f.0.join("program");
    fs::write(&program, "printf 'text '; read x").unwrap();
    let args = format!("remote run box three -- /bin/sh {}", program.display());
    let (mut p, _) = client(&desk, &f, &args, "text");
    cut(&f, "down");
    p.output(1, "code=1");
    let rows = rows(&desk);
    let title = "Session three (Ctrl+\\ to detach)";
    let said = ["Authorized use only", title, "text", CLOSED, "code=1  |"];
    assert_eq!(rows[1..6], said, "{rows:?}");

    // They go where the user wants them, and tell the client that it cannot
    // come back.
    mend(&f, "down");
    let log = f.0.join("log");
    let desk = Fixture::new();
    let args = format!("remote attach box one --reconnect 2>{}", log.display());
    let (mut p, _) = client(&desk, &f, &args, "\x1b[H");
    let before = lines(&f, "calls").len();
    cut(&f, "asks");
    p.output(1, "code=1");
    assert_eq!(lines(&f, "calls").len(), before + 1);
    let said = "Authorized use only\r\nConnection to box closed by remote host.\r\n\
        me@box: Permission denied (publickey,password).\r\n";
    assert_eq!(
        fs::read_to_string(log).unwrap(),
        format!("{said}{DENIED}\n")
    );
    mend(&f, "asks");

    fs::write(f.0.join("down"), "").unwrap();
    let list = f.command(&["remote", "list", "box"]);
    let said = "ssh: connect to host box port 22: Connection refused\r\n\
        tako: cannot reach the server: \
        ssh: connect to host box port 22: Connection refused\n";
    assert_eq!(String::from_utf8(list.stderr).unwrap(), said);
}

/// New clients end up in a shared connection until ssh has given it up.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_dead_connection_that_is_shared_ends_sooner() {
    let f = host("");
    f.ok(&["remote", "list", "box"]);
    // The arguments of the Swift library.
    f.ok(&["--share-ssh", "--json", "remote", "list", "box"]);
    let calls = lines(&f, "calls");
    for (call, shared, alive) in [(&calls[0], false, [15, 3]), (&calls[1], true, [5, 2])] {
        assert_eq!(call.contains("ControlMaster=auto"), shared, "{call}");
        let [seconds, count] = alive;
        let alive = format!("ServerAliveInterval={seconds} -o ServerAliveCountMax={count}");
        assert!(call.contains(&alive), "{call}");
    }
}

/// Errors that go to another terminal are no trouble for the picture.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn another_terminal_gets_everything_that_ssh_says() {
    let (desk, other, f) = (Fixture::new(), Fixture::new(), host(FULL));
    let show = ["--", "/bin/sh", "-c", "tty; sleep 60"];
    other.ok(&[&["session", "create", "two"], &show[..]].concat());
    wait("the other terminal", || rows(&other).len() == 1);
    let name = rows(&other).remove(0);
    let args = format!("remote attach box one --reconnect 2>{name}");
    let (mut p, _) = client(&desk, &f, &args, "*");
    cut(&f, "asks");
    p.output(1, "code=1");
    let closed = "Connection to box closed by remote host.";
    let said = [&name, "Authorized use only", closed, &DENIED[31..], DENIED];
    assert_eq!(rows(&other), said);
}
