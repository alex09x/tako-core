/*
 * tako-session — session runtime for Tako
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako-core
 * SPDX-License-Identifier: MIT
 */

//! Protocol 4 against real daemons: identity, exclusive writers, viewers,
//! resuming output and input by offset, query replies and exit reasons.

mod common;

use common::p4::{attach, end, join, ready, request, start, status};
use common::{Dir, Peer, process_gone, wait_until};
use std::time::{Duration, Instant};
use tako_core::terminal::{GraphemeWidthMethod, Terminal};
use tako_session::ipc::{
    Attached, End, Exit, Info, Tag, Verdict, attach_flags as flag, decode_offset,
};

#[test]
fn a_wrong_id_or_a_busy_session_refuses_before_any_effect() {
    let dir = Dir::new("p4id");
    start(&dir, "a", &[], "exec cat");
    start(&dir, "b", &[], "exec cat");
    let (a, b) = (status(&dir, "a"), status(&dir, "b"));
    assert_eq!((a.protocol, a.writer, a.exit), (4, false, None));
    assert_ne!(a.id, b.id);
    assert_eq!(status(&dir, "a").id, a.id, "stable while the PTY lives");

    let mut wrong = request(30, 100, 0);
    wrong.id = b.id;
    let mut p = Peer::connect(&dir.socket("a"));
    assert_eq!(attach(&mut p, &wrong).verdict, Verdict::WrongId);
    assert!(!status(&dir, "a").writer);

    let mut right = request(30, 100, 0);
    right.id = a.id;
    let (mut writer, first, _) = join(&dir, "a", &right);
    assert_eq!((first.rows, first.cols), (30, 100));
    assert_ne!(first.epoch, 0);
    let mut other = Peer::connect(&dir.socket("a"));
    assert_eq!(
        attach(&mut other, &request(10, 10, 0)).verdict,
        Verdict::Busy
    );
    let mut bad = request(0, 80, flag::TAKEOVER);
    assert_eq!(attach(&mut other, &bad).verdict, Verdict::Invalid);
    bad.size.rows = 24;
    bad.persona = b"name=a\x1b[c\n".to_vec();
    assert_eq!(attach(&mut other, &bad).verdict, Verdict::Invalid);
    writer.send(Tag::INPUT, b"still-mine\r");
    writer.wait_output("still-mine");
}

/// How many others are attached, as every listing of the sessions asks.
fn clients(dir: &Dir, name: &str) -> u64 {
    let mut p = Peer::connect(&dir.socket(name));
    p.send(Tag::INFO, b"");
    Info::decode(&p.expect(Tag::INFO)).unwrap().clients_len
}

#[test]
fn whoever_only_asks_does_not_count_as_a_client() {
    let dir = Dir::new("p4count");
    dir.create("n");
    // Another program that asks at the same time, and one that has not said
    // yet what it wants.
    let mut asking = Peer::connect(&dir.socket("n"));
    asking.send(Tag::STATUS, b"");
    asking.expect(Tag::STATUS);
    let _silent = Peer::connect(&dir.socket("n"));
    assert_eq!(clients(&dir, "n"), 0);
    let mut terminal = Peer::connect(&dir.socket("n"));
    terminal.init(24, 80);
    terminal.expect(Tag::RESIZE);
    assert_eq!(clients(&dir, "n"), 1);
    // One that is attached itself hears of the others.
    terminal.send(Tag::INFO, b"");
    let others = Info::decode(&terminal.expect(Tag::INFO)).unwrap();
    assert_eq!(others.clients_len, 0);
}

#[test]
fn a_viewer_never_leads_resizes_or_types() {
    let dir = Dir::new("p4view");
    // Prints its size at the start and on every SIGWINCH.
    start(
        &dir,
        "v",
        &[],
        "size() { echo \"[$1 $(stty size)]\"; }; trap 'size winch' WINCH; size start; \
         while :; do read line && echo \"<$line>\"; done",
    );
    let (mut viewer, seen, _) = join(&dir, "v", &request(5, 5, flag::VIEW));
    let before = (seen.rows, seen.cols);
    viewer.wait_output("[start");
    viewer.send(Tag::INPUT, b"typed-by-viewer\r");
    viewer.send(Tag::RESIZE, &request(7, 7, 0).size.encode());
    viewer.send(Tag::KILL, b"");
    let s = status(&dir, "v");
    assert_eq!((s.viewers, s.writer), (1, false));
    assert_eq!(clients(&dir, "v"), 0);

    for round in 0..2 {
        let (mut writer, _, _) = join(&dir, "v", &request(30 + round, 100, 0));
        let again = Attached::decode(&viewer.expect(Tag::ATTACHED)).unwrap();
        assert_eq!(
            (again.rows, again.cols, again.delta),
            (30 + round, 100, false)
        );
        ready(&mut viewer);
        assert_eq!(clients(&dir, "v"), 1);
        let line = format!("round-{round}\r");
        writer.send(Tag::INPUT, line.as_bytes());
        writer.wait_output(&format!("<round-{round}>"));
        viewer.wait_output(&format!("<round-{round}>"));
        writer.send(Tag::DETACH, b"");
        wait_until(Duration::from_secs(5), || !status(&dir, "v").writer);
        assert_eq!(status(&dir, "v").viewers, 1);
    }
    let text = String::from_utf8_lossy(&viewer.output).into_owned();
    assert!(!text.contains("typed-by-viewer"), "{text}");
    assert!(!text.contains("winch 5 5") && !text.contains("winch 7 7"));
    assert_ne!(before, (5, 5));
}

#[test]
fn queries_get_one_reply_whoever_is_attached() {
    let dir = Dir::new("p4reply");
    // Asks on demand and prints what came back within a second, in hex.
    start(
        &dir,
        "q",
        &[],
        "stty raw -echo; while :; do c=$(dd bs=1 count=1 2>/dev/null); \
         stty min 0 time 10; printf '\\033['; sleep 0.1; printf 'c\\033]11;?\\007'; \
         r=$(dd bs=200 count=9 2>/dev/null | od -An -tx1 | tr -d ' \\n'); \
         stty min 1 time 0; printf '{%s}' \"$r\"; done",
    );
    let da1 = "1b5b3f36323b323263";
    let dark = "1b5d31313b7267623a313131312f323232322f3333333307";
    let mut p = Peer::connect(&dir.socket("q"));
    // Detached, before any terminal has said what its colours are.
    p.send(Tag::SEND, b"x");
    let (mut viewer, _, _) = join(&dir, "q", &request(24, 80, flag::VIEW));
    viewer.wait_output(&format!("{{{da1}}}"));

    let mut req = request(24, 80, flag::REPLIES);
    req.persona = b"bg=112233\n".to_vec();
    let (mut writer, _, _) = join(&dir, "q", &req);
    writer.output.clear();
    writer.send(Tag::INPUT, b"x");
    writer.wait_output(&format!("{{{da1}{dark}}}"));
    writer.send(Tag::DETACH, b"");

    // A writer whose own terminal answers: the daemon stays silent.
    wait_until(Duration::from_secs(5), || !status(&dir, "q").writer);
    let (mut writer, _, _) = join(&dir, "q", &request(24, 80, 0));
    writer.output.clear();
    writer.send(Tag::INPUT, b"x");
    writer.wait_output("{}");
}

/// The default of mode 2027 is another one in their terminals. The program is
/// silent when they come. It resets the terminal later, and then a client does.
#[test]
fn every_client_places_characters_like_the_session() {
    // Two characters that take two cells together, and one without the mode.
    let heart = "printf '\\342\\235\\244\\357\\270\\217X'";
    let script = format!("stty -echo; read x; {heart}; read x; printf '\\033c'; {heart}; read x");
    let handed_back = "\x1bc\u{2764}\u{fe0f}X";
    let dir = Dir::new("p4width");
    for (name, width, other, column) in [
        ("a", "legacy", GraphemeWidthMethod::Unicode, 1),
        ("b", "unicode", GraphemeWidthMethod::Legacy, 2),
    ] {
        let mut create = dir.command(&dir.bin, &["attach", "--create-only", name]);
        create.args(["/bin/sh", "-c", &script]);
        let created = create.env("TAKO_GRAPHEME_WIDTH", width).output().unwrap();
        assert!(created.status.success(), "{created:?}");

        let (early, _, _) = join(&dir, name, &request(1, 1, flag::VIEW));
        // What the client that a session was started for gets may go to a file.
        let (first, _, offset) = join(&dir, name, &request(24, 80, 0));
        assert_eq!((first.output.as_slice(), offset), (&b""[..], 0));
        drop(first);
        wait_until(Duration::from_secs(5), || !status(&dir, name).writer);

        let (writer, _, _) = join(&dir, name, &request(24, 80, 0));
        let (viewer, _, _) = join(&dir, name, &request(1, 1, flag::VIEW));
        let mut old = Peer::connect(&dir.socket(name));
        old.init(24, 80);
        let mut clients = [writer, viewer, old, early].map(|peer| {
            let mut terminal = Terminal::new(80, 24);
            terminal.set_grapheme_width_method(other);
            (peer, terminal)
        });
        for (step, (tag, data)) in [
            (Tag::INPUT, "\r"),
            (Tag::INPUT, "\r"),
            (Tag::OUTPUT, handed_back),
        ]
        .into_iter()
        .enumerate()
        {
            clients[0].0.send(tag, data.as_bytes());
            for (peer, terminal) in &mut clients {
                peer.wait_output("X");
                terminal.feed(&std::mem::take(&mut peer.output));
                let (row, _) = terminal.cursor();
                let x = |col| terminal.active_grid().get(row, col).unwrap().char == 'X';
                let at = (0..80).position(x);
                assert_eq!(at, Some(column), "{width}, step {step}");
            }
        }
    }
}

#[test]
fn a_returning_writer_gets_only_what_it_missed() {
    let dir = Dir::new("p4delta");
    start(
        &dir,
        "d",
        &[],
        "stty -echo; while read l; do echo \"<$l>\"; done",
    );
    let (mut old, first, offset) = join(&dir, "d", &request(24, 80, flag::RESUME));
    old.output.clear();
    old.send(Tag::INPUT, b"one\r");
    old.wait_output("<one>\r\n");
    let seen = offset + old.output.len() as u64;
    old.send(Tag::INPUT, b"two\r");
    wait_until(Duration::from_secs(5), || status(&dir, "d").output > seen);
    std::thread::sleep(Duration::from_millis(100));

    let mut back = request(24, 80, flag::RESUME);
    back.epoch = first.epoch;
    back.output = seen;
    let (mut new, again, now) = join(&dir, "d", &back);
    assert!(again.delta && again.same_writer, "{again:?}");
    assert_eq!(new.output, b"<two>\r\n");
    assert_eq!(now, seen + new.output.len() as u64);
    assert_eq!(end(&mut old), End::Superseded);
    old.stream.set_nonblocking(true).unwrap();
    let late = tako_session::ipc::encode_frame(Tag::INPUT, b"late\r");
    let _ = std::io::Write::write_all(&mut old.stream, &late);
    new.send(Tag::INPUT, b"three\r");
    new.wait_output("<three>");
    assert!(!String::from_utf8_lossy(&new.output).contains("late"));

    // The old epoch no longer opens anything while somebody writes.
    let mut stale = Peer::connect(&dir.socket("d"));
    assert_eq!(attach(&mut stale, &back).verdict, Verdict::Busy);
    // Another size makes the missed bytes useless: the whole screen comes.
    back.epoch = again.epoch;
    back.size.cols = 90;
    let (resized, third, _) = join(&dir, "d", &back);
    assert!(!third.delta && third.same_writer);
    let text = String::from_utf8_lossy(&resized.output).into_owned();
    assert!(text.contains("<one>") && text.contains("<three>"), "{text}");
}

#[test]
fn input_continues_from_the_accepted_byte_without_loss_or_repeat() {
    let dir = Dir::new("p4input");
    // Reads nothing for a while, so most of the input waits in the daemon.
    start(
        &dir,
        "i",
        &[],
        "stty raw -echo; echo up; sleep 2; dd bs=1000 count=2000 2>/dev/null | cksum",
    );
    let flags = flag::RESUME | flag::ACK;
    let (mut old, first, _) = join(&dir, "i", &request(24, 80, flags));
    old.wait_output("up");
    let text: Vec<u8> = (0..20_000u32)
        .flat_map(|n| format!("{n:07}\n").into_bytes())
        .collect();
    old.send(Tag::INPUT, &text[..60_000]);
    old.send(Tag::INPUT, &text[60_000..120_000]);
    std::thread::sleep(Duration::from_millis(300));
    let mut back = request(24, 80, flags);
    back.epoch = first.epoch;
    let (mut new, again, _) = join(&dir, "i", &back);
    assert!(again.same_writer);
    let accepted = (again.input - first.input) as usize;
    assert!(accepted < 120_000, "the program reads nothing yet");
    for chunk in text[accepted..].chunks(50_000) {
        new.send(Tag::INPUT, chunk);
    }
    let mut last = 0;
    let limit = Instant::now() + Duration::from_secs(20);
    while last < first.input + text.len() as u64 {
        assert!(Instant::now() < limit, "accepted only {last}");
        if let Some((Tag::INPUT_ACK, b)) = new.next(Duration::from_millis(200)) {
            let next = decode_offset(&b).unwrap();
            assert!(next > last);
            last = next;
        }
    }
    drop(new);
    assert_eq!(status(&dir, "i").input, text.len() as u64);
}

#[test]
fn a_writer_over_its_window_is_told_so_and_a_takeover_works() {
    let dir = Dir::new("p4window");
    start(&dir, "w", &[], "stty raw -echo; echo up; exec sleep 60");
    let (mut greedy, _, _) = join(&dir, "w", &request(24, 80, 0));
    greedy.wait_output("up");
    for _ in 0..6 {
        // The daemon may hang up before it has read all of this.
        let _ = greedy.try_send(Tag::INPUT, &[b'x'; 60_000]);
    }
    assert_eq!(end(&mut greedy), End::InputOverflow);
    let (mut first, _, _) = join(&dir, "w", &request(24, 80, 0));
    let mut old = Peer::connect(&dir.socket("w"));
    old.init(24, 80);
    let (mut taker, taken, _) = join(&dir, "w", &request(24, 80, flag::TAKEOVER));
    assert!(!taken.same_writer);
    assert_eq!(end(&mut first), End::Superseded);
    taker.send(Tag::DETACH_ALL, b"");
    assert_eq!(end(&mut taker), End::Detached);
}

#[test]
fn the_end_says_how_the_program_ended() {
    let dir = Dir::new("p4end");
    for (name, script, expected) in [
        ("code", "read x; exit 37", End::Exited(37)),
        ("sig", "read x; kill -9 $$", End::Signaled(9)),
    ] {
        start(&dir, name, &[], script);
        let (mut viewer, _, _) = join(&dir, name, &request(24, 80, flag::VIEW));
        let (mut writer, _, _) = join(&dir, name, &request(24, 80, 0));
        writer.send(Tag::INPUT, b"\r");
        assert_eq!(end(&mut writer), expected);
        assert_eq!(end(&mut viewer), expected);
    }
    start(&dir, "kill", &[], "exec cat");
    let (mut writer, _, _) = join(&dir, "kill", &request(24, 80, 0));
    assert!(dir.run(&["kill", "kill"]).status.success());
    assert_eq!(end(&mut writer), End::Closed);
}

#[test]
fn an_ended_session_keeps_its_status_only_when_asked() {
    let dir = Dir::new("p4keep");
    start(&dir, "gone", &[], "sleep 0.5; exit 3");
    wait_until(Duration::from_secs(5), || {
        std::os::unix::net::UnixStream::connect(dir.socket("gone")).is_err()
    });
    let script = "echo last-words; exit 5";
    start(&dir, "status", &["--retain", "60"], script);
    start(&dir, "screen", &["--retain", "3,screen"], script);
    for (name, shows) in [("status", false), ("screen", true)] {
        wait_until(Duration::from_secs(5), || status(&dir, name).exit.is_some());
        assert_eq!(status(&dir, name).exit, Some(Exit::Code(5)));
        let mut req = request(24, 80, 0);
        req.id = status(&dir, name).id;
        for flags in [0, flag::VIEW] {
            req.flags = flags;
            let (mut p, _, _) = join(&dir, name, &req);
            let text = String::from_utf8_lossy(&p.output).into_owned();
            assert_eq!(text.contains("last-words"), shows, "{text}");
            assert_eq!(text.is_empty(), !shows, "{text}");
            assert_eq!(end(&mut p), End::Exited(5));
        }
    }
    // Its time is up, or it is closed: the daemon goes away by itself.
    wait_until(Duration::from_secs(5), || {
        std::os::unix::net::UnixStream::connect(dir.socket("screen")).is_err()
    });
    let mut p = Peer::connect(&dir.socket("status"));
    p.send(Tag::INFO, b"");
    let pid = Info::decode(&p.expect(Tag::INFO)).unwrap().pid;
    assert!(process_gone(pid));
    p.send(Tag::KILL, b"");
    wait_until(Duration::from_secs(5), || {
        std::os::unix::net::UnixStream::connect(dir.socket("status")).is_err()
    });
    for bad in ["0", "x", "5,all"] {
        let out = dir.run(&["attach", "--create-only", "--retain", bad, "bad"]);
        assert!(!out.status.success());
    }
}
