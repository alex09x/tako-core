// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

//! The command line client that only watches, in a window whose size somebody
//! changes.
use super::cli::{client, listens, resize, screen, server, wait, width};
use super::peer::Peer;
use super::*;

/// Asks the terminal for the grid of session "one".
const ASK: &str = "\x1b[8;24;80t";

/// Session "one" draws its screen once, and then does what it is told.
fn session(f: &Fixture) {
    let script = "stty -echo; echo on-the-screen; while read x; do eval \"$x\"; done";
    f.ok(&["session", "create", "one", "--", "/bin/sh", "-c", script]);
}

/// Types into session "one", which gets this many columns.
fn writer(f: &Fixture, columns: u16) -> Peer {
    let mut w = Peer::new(f);
    let size = json!({"rows":24,"columns":columns});
    let params = json!({"name":"one","size":size,"accepted":true});
    w.ok(1, "session.attach", params);
    w.event(1, "session.ready");
    w
}

fn detach(p: &mut Peer) {
    p.input(1, &[0x1c]);
    p.output(1, "code=0");
}

/// A picture drawn on another grid would stay broken.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_viewer_keeps_the_grid_of_the_session() {
    let f = Fixture::new();
    session(&f);
    let (mut p, client) = client(&f, &f, "session view one", "on-the-screen");

    // Somebody moves the edge of the window for longer than a viewer waits.
    for columns in [70, 60, 50, 60, 70] {
        width(&mut p, columns);
        p.output(1, ASK);
        std::thread::sleep(Duration::from_millis(400));
    }
    width(&mut p, 80);
    p.output(1, "on-the-screen");
    let text = screen(&f, "two");
    assert_eq!(text.lines().next(), Some("on-the-screen"), "{text:?}");

    // Smaller for a moment, and back before the viewer can look. It shows the
    // output it has not read by then on its new screen only.
    client(libc::SIGSTOP);
    let mut writer = writer(&f, 80);
    for line in ["first", "second"] {
        writer.input(1, format!("echo {line}\n").as_bytes());
        writer.output(1, line);
        std::thread::sleep(Duration::from_millis(50));
    }
    resize(&mut p, 70, b"-");
    resize(&mut p, 80, b"-");
    p.pending(1);
    client(libc::SIGCONT);
    let shown = String::from_utf8(p.output(1, "second")).unwrap();
    let (before, _) = shown.split_once("second").unwrap();
    assert!(before.contains("\x1bc"), "{shown:?}");
    detach(&mut p);
}

/// The picture stays until the terminal has the new grid, too.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_viewer_follows_the_session_to_another_grid() {
    let f = Fixture::new();
    session(&f);
    let (mut p, _) = client(&f, &f, "session view one", "on-the-screen");
    let _writer = writer(&f, 70);
    let before = p.output(1, "\x1b[8;24;70t");
    assert!(!String::from_utf8_lossy(&before).contains("\x1bc"));
    width(&mut p, 70);
    p.output(1, "on-the-screen");
    detach(&mut p);
    // A pipe has no grid.
    let text = f.ok(&["session", "view", "one"]);
    assert!(!text.contains("\x1b[8;"), "{text:?}");
}

/// The session does not wait for a viewer. One that has missed output gets
/// the screen as it is now, in place of the old one.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_viewer_that_fell_behind_gets_a_new_screen() {
    let f = Fixture::new();
    session(&f);
    let (p, client) = client(&f, &f, "session view one", "on-the-screen");
    // Nobody has to read what its terminal shows.
    drop(p);
    client(libc::SIGSTOP);
    let mut writer = writer(&f, 80);
    // More than the session and the server keep for a viewer.
    writer.input(1, b"head -c 12000000 /dev/zero; clear; echo the-end\n");
    writer.event(1, "session.accepted");
    drop(writer);
    let shown = |name| screen(&f, name).trim_end().to_owned();
    wait("the end of the output", || shown("one") == "the-end");
    client(libc::SIGCONT);
    wait("the last screen", || shown("two") == "the-end");
}

/// The key that leaves works all the same, though the size never settles. It
/// needs no server either: a viewer that starts another one is still there.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_viewer_can_be_left_while_somebody_changes_the_window() {
    for alive in [true, false] {
        let (desk, f) = (Fixture::new(), Fixture::new());
        session(&f);
        let (mut p, _) = client(&desk, &f, "session view one", "on-the-screen");
        let server = server(&f);
        width(&mut p, 70);
        // From here on the viewer does not listen to the server, until its
        // terminal has the grid.
        p.output(1, ASK);
        if !alive {
            server(libc::SIGKILL);
        }
        for change in 0..20 {
            width(&mut p, 60 + change % 2);
            // Early: on a slow machine every size lasts long enough for the
            // viewer to ask again, and after ten times it ends by itself.
            if change == 3 {
                p.input(1, &[0x1c]);
            }
            std::thread::sleep(Duration::from_millis(30));
        }
        p.output(1, "code=0");
        assert_eq!(listens(&f), alive);
    }
}

/// The viewer has asked for the end of its stream, to begin anew, when the
/// server goes away. It begins anew just once.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_viewer_that_was_leaving_when_the_server_died_can_be_left() {
    let (desk, f) = (Fixture::new(), Fixture::new());
    session(&f);
    let (mut p, _) = client(&desk, &f, "session view one", "on-the-screen");
    let server = server(&f);
    server(libc::SIGSTOP);
    width(&mut p, 70);
    std::thread::sleep(Duration::from_millis(500));
    server(libc::SIGKILL);

    p.output(1, ASK);
    width(&mut p, 80);
    p.output(1, "on-the-screen");
    detach(&mut p);
}
