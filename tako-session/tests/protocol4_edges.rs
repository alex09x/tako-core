/*
 * tako-session — session runtime for Tako
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako-core
 * SPDX-License-Identifier: MIT
 */

//! Protocol 4 where it is easy to get wrong: what must not be resumed, what
//! nobody else may know, and clients that do not read.

mod common;

use common::p4::{attach, end, join, ready, request, start, status};
use common::{Dir, Peer, wait_until};
use std::time::Duration;
use tako_core::terminal::Terminal;
use tako_session::ipc::{Attached, End, Tag, Verdict, attach_flags as flag, mode_bits as mode};

const ECHO: &str = "stty -echo; while read l; do echo \"<$l>\"; done";

fn no_writer(dir: &Dir, name: &str) {
    wait_until(Duration::from_secs(5), || !status(dir, name).writer);
}

#[test]
fn a_silent_resize_and_back_is_not_a_delta() {
    let dir = Dir::new("p4cut");
    start(&dir, "c", &[], ECHO);
    let (mut old, first, _) = join(&dir, "c", &request(24, 80, flag::RESUME));
    old.send(Tag::INPUT, b"one\r");
    old.wait_output("<one>\r\n");
    let seen = status(&dir, "c").output;
    // Nothing is printed, so the offset still is the one the client knows.
    for cols in [40, 80] {
        old.send(Tag::RESIZE, &request(24, cols, 0).size.encode());
    }
    old.send(Tag::DETACH, b"");
    no_writer(&dir, "c");
    assert_eq!(status(&dir, "c").output, seen);
    let mut back = request(24, 80, flag::RESUME);
    (back.epoch, back.output) = (first.epoch, seen);
    let (_new, again, _) = join(&dir, "c", &back);
    assert!(again.same_writer && !again.delta, "{again:?}");
}

#[test]
fn only_the_writer_learns_its_epoch() {
    let dir = Dir::new("p4epoch");
    start(&dir, "e", &[], ECHO);
    // Nobody has written: no number may claim to have.
    let (writer, first, _) = join(&dir, "e", &request(24, 80, flag::RESUME));
    assert!(!first.same_writer && first.epoch != 0);
    let (_viewer, seen, _) = join(&dir, "e", &request(24, 80, flag::VIEW));
    assert_eq!((seen.epoch, seen.input, seen.same_writer), (0, 0, false));
    drop(writer);
    no_writer(&dir, "e");
    let mut back = request(24, 80, flag::RESUME);
    back.epoch = first.epoch;
    let (writer, second, _) = join(&dir, "e", &back);
    assert!(second.same_writer);
    assert_ne!(second.epoch, first.epoch);
    drop(writer);
    no_writer(&dir, "e");
    let logs: String = std::fs::read_dir(dir.path.join("logs"))
        .unwrap()
        .map(|f| std::fs::read_to_string(f.unwrap().path()).unwrap())
        .collect();
    assert!(logs.contains("writer attached"));
    assert!(!logs.contains(&second.epoch.to_string()));

    // An older terminal typed in between: the input count goes on, and the
    // writer must know that it was not alone.
    let mut old = Peer::connect(&dir.socket("e"));
    old.init(24, 80);
    old.send(Tag::INPUT, b"old\r");
    old.wait_output("<old>");
    old.send(Tag::DETACH, b"");
    no_writer(&dir, "e");
    back.epoch = second.epoch;
    let (_writer, third, _) = join(&dir, "e", &back);
    assert!(!third.same_writer);
}

#[test]
fn what_an_older_terminal_typed_does_not_follow_a_takeover() {
    let dir = Dir::new("p4typed");
    // Reads nothing at first, so most of the input waits in the daemon.
    start(&dir, "t", &[], "stty raw -echo; echo up; sleep 2; exec cat");
    let mut old = Peer::connect(&dir.socket("t"));
    old.init(24, 80);
    wait_until(Duration::from_secs(5), || status(&dir, "t").output > 0);
    old.send(Tag::INPUT, &[b'o'; 100_000]);
    std::thread::sleep(Duration::from_millis(300));
    let (mut taker, _, _) = join(&dir, "t", &request(24, 80, flag::TAKEOVER));
    taker.output.clear();
    taker.send(Tag::INPUT, &[b'n'; 1000]);
    taker.send(Tag::INPUT, b".");
    taker.wait_output(".");
    let count = |byte| taker.output.iter().filter(|b| **b == byte).count();
    assert!(count(b'o') < 100_000, "all of it arrived");
    assert_eq!(count(b'n'), 1000);
    let first_new = taker.output.iter().position(|b| *b == b'n').unwrap();
    assert!(!taker.output[first_new..].contains(&b'o'));
    assert_eq!(status(&dir, "t").input, 1001, "only the writer's count");
}

#[test]
fn what_a_lost_writer_typed_does_not_reach_an_older_terminals_program() {
    let dir = Dir::new("p4lost");
    let (go, got) = (dir.path.join("go"), dir.path.join("got"));
    let script = format!(
        "stty raw -echo; echo up; while [ ! -e {} ]; do sleep 0.05; done; exec cat > {}",
        go.display(),
        got.display()
    );
    start(&dir, "k", &[], &script);
    let (mut lost, _, _) = join(&dir, "k", &request(24, 80, 0));
    lost.wait_output("up");
    // More than the PTY takes, so that the end waits in the daemon.
    lost.send(
        Tag::INPUT,
        &[vec![b'a'; 100_000], b"MARK".to_vec()].concat(),
    );
    // An answer proves that the daemon has it.
    lost.send(Tag::STATUS, b"");
    lost.expect(Tag::STATUS);
    drop(lost);
    no_writer(&dir, "k");
    let mut old = Peer::connect(&dir.socket("k"));
    old.init(24, 80);
    old.send(Tag::INPUT, b"new");
    status(&dir, "k");
    std::fs::write(&go, "").unwrap();
    let mut text = String::new();
    wait_until(Duration::from_secs(10), || {
        text = std::fs::read_to_string(&got).unwrap_or_default();
        text.ends_with("new")
    });
    assert!(!text.contains("MARK"), "{} bytes", text.len());
}

#[test]
fn a_blocked_viewer_does_not_cost_the_writer_the_end_of_the_output() {
    let dir = Dir::new("p4last");
    const LINE: &str = "0123456789012345678901234567890";
    let script = format!("read x; yes {LINE} | head -n 90000; exit 3");
    start(&dir, "e", &[], &script);
    let (_viewer, _, _) = join(&dir, "e", &request(24, 80, flag::VIEW));
    let (mut writer, _, _) = join(&dir, "e", &request(24, 80, 0));
    writer.send(Tag::INPUT, b"\r");
    // Below what holds the program up: it ends with nobody reading.
    wait_until(Duration::from_secs(20), || {
        std::os::unix::net::UnixStream::connect(dir.socket("e")).is_err()
    });
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(end(&mut writer), End::Exited(3));
    let text = String::from_utf8_lossy(&writer.output).into_owned();
    assert_eq!(text.matches(LINE).count(), 90_000);
}

#[test]
fn a_session_kept_without_its_screen_keeps_no_output_either() {
    let dir = Dir::new("p4tail");
    let script = "read x; echo last-words; exit 5";
    start(&dir, "k", &["--retain", "60"], script);
    let (mut writer, first, offset) = join(&dir, "k", &request(24, 80, flag::RESUME));
    writer.send(Tag::INPUT, b"\r");
    assert_eq!(end(&mut writer), End::Exited(5));
    let mut back = request(24, 80, flag::RESUME);
    (back.epoch, back.output) = (first.epoch, offset);
    let (p, again, _) = join(&dir, "k", &back);
    assert!(!again.delta);
    assert_eq!(String::from_utf8_lossy(&p.output), "");
}

#[test]
fn an_answered_query_reaches_no_terminal_that_answers() {
    let dir = Dir::new("p4twice");
    start(
        &dir,
        "q",
        &[],
        "stty -echo; while read l; do printf '\\033[c<%s>' done; done",
    );
    let (mut writer, mut last, _) = join(&dir, "q", &request(24, 80, flag::RESUME | flag::REPLIES));
    writer.send(Tag::INPUT, b"\r");
    writer.wait_output("<done>");
    let offset = status(&dir, "q").output;
    writer.output.clear();
    writer.send(Tag::INPUT, b"\r");
    writer.wait_output("<done>");
    for (flags, delta) in [(flag::REPLIES, true), (0, false)] {
        let mut back = request(24, 80, flag::RESUME | flags);
        (back.epoch, back.output) = (last.epoch, offset);
        let (p, again, _) = join(&dir, "q", &back);
        assert_eq!(again.delta, delta);
        let asked = p.output.windows(3).any(|w| w == b"\x1b[c");
        assert_eq!(asked, delta, "{:?}", String::from_utf8_lossy(&p.output));
        last = again;
    }
}

#[test]
fn a_restore_inside_a_sequence_continues_it() {
    let dir = Dir::new("p4split");
    start(
        &dir,
        "s",
        &[],
        "stty -echo; printf 'a\\033[3'; read x; printf '1mb\\033]2;ti'; read x; \
         printf 'tle\\007c\\321'; read x; printf '\\204d\\033[0m.'; read x",
    );
    let mut viewers = Vec::new();
    for _ in 0..3 {
        std::thread::sleep(Duration::from_millis(300));
        viewers.push(join(&dir, "s", &request(24, 80, flag::VIEW)).0);
        let mut p = Peer::connect(&dir.socket("s"));
        p.send(Tag::SEND, b"\r");
    }
    for viewer in &mut viewers {
        viewer.wait_output("\x1b[0m.");
        let mut screen = Terminal::new(80, 24);
        screen.feed(&viewer.output);
        let text =
            String::from_utf8_lossy(&screen.history(tako_core::terminal::HistoryFormat::Plain))
                .into_owned();
        assert_eq!(text.trim_end(), "abc\u{444}d.");
    }
}

/// Counts the restores a viewer gets from here to its end.
fn restores(viewer: &mut Peer) -> usize {
    let mut n = 0;
    loop {
        match viewer.next(Duration::from_secs(10)) {
            Some((Tag::ATTACHED, _)) => {
                viewer.output.clear();
                n += 1;
            }
            Some((Tag::END, _)) => return n,
            Some(_) => {}
            None => panic!("no end after {n} restores"),
        }
    }
}

#[test]
fn a_viewer_that_fell_behind_ends_on_the_last_screen() {
    let dir = Dir::new("p4lag");
    start(
        &dir,
        "l",
        &["--retain", "30,screen"],
        "read x; yes 0123456789012345678901234567890 | head -n 300000; echo last-words",
    );
    let (mut viewer, _, _) = join(&dir, "l", &request(24, 80, flag::VIEW));
    let mut p = Peer::connect(&dir.socket("l"));
    p.send(Tag::SEND, b"\r");
    wait_until(Duration::from_secs(30), || status(&dir, "l").exit.is_some());
    assert_eq!(restores(&mut viewer), 1);
    let text = String::from_utf8_lossy(&viewer.output).into_owned();
    assert!(text.contains("last-words"), "{} bytes", text.len());
}

/// A daemon that does nothing as long as this exists.
struct Stopped(i32);

impl Stopped {
    fn new(pid: i32) -> Self {
        // SAFETY: a signal to the daemon that a test has started.
        assert_eq!(unsafe { libc::kill(pid, libc::SIGSTOP) }, 0);
        Self(pid)
    }
}

impl Drop for Stopped {
    fn drop(&mut self) {
        // SAFETY: the same daemon. It cannot have ended meanwhile.
        unsafe { libc::kill(self.0, libc::SIGCONT) };
    }
}

/// The session gets another size while there is output on its way to a viewer,
/// and then nothing happens any more.
#[test]
fn a_viewer_gets_the_new_screen_without_waiting_for_anything_else() {
    let dir = Dir::new("p4owed");
    let file = |name| dir.path.join("logs").join(name);
    let script = "stty -echo; cd logs; echo $PPID > pid; until [ -e go ]; do sleep 0.02; done; \
                  echo printed; : > done; read x";
    start(&dir, "o", &[], script);
    let (mut writer, _, _) = join(&dir, "o", &request(24, 80, 0));
    let (mut viewer, _, _) = join(&dir, "o", &request(24, 80, flag::VIEW));
    let mut pid = 0;
    wait_until(Duration::from_secs(10), || {
        // The shell may not have come to it, or be in the middle of it.
        let text = std::fs::read_to_string(file("pid")).unwrap_or_default();
        pid = (text.strip_suffix('\n')).map_or(0, |pid| pid.parse().unwrap());
        pid > 0
    });
    // It finds both at once: the output and the size.
    let stopped = Stopped::new(pid);
    std::fs::write(file("go"), "").unwrap();
    wait_until(Duration::from_secs(10), || file("done").exists());
    writer.send(Tag::RESIZE, &request(24, 60, 0).size.encode());
    drop(stopped);
    let again = Attached::decode(&viewer.expect(Tag::ATTACHED)).unwrap();
    assert_eq!(again.cols, 60);
}

#[test]
fn a_writer_that_does_not_read_holds_the_program_and_loses_nothing() {
    let dir = Dir::new("p4hold");
    start(
        &dir,
        "h",
        &["--retain", "30,screen"],
        "read x; yes 0123456789012345678901234567890 | head -n 400000",
    );
    let (mut writer, _, offset) = join(&dir, "h", &request(24, 80, 0));
    writer.send(Tag::INPUT, b"\r");
    let mut last = 0;
    wait_until(Duration::from_secs(30), || {
        std::thread::sleep(Duration::from_millis(300));
        let now = status(&dir, "h").output;
        // 4 MiB with the frame headers, which the offset does not count.
        now > offset + 3 * 1024 * 1024 && now == std::mem::replace(&mut last, now)
    });
    assert!(status(&dir, "h").exit.is_none(), "it ran on to {last}");
    assert_eq!(end(&mut writer), End::Exited(0));
    let printed = status(&dir, "h").output - offset;
    assert!(printed > 400_000 * 33, "{printed}");
    assert_eq!(writer.output.len() as u64, printed);
}

#[test]
fn resizing_does_not_pile_up_restores_for_a_viewer_that_does_not_read() {
    let dir = Dir::new("p4pile");
    let lines = "i=0; while [ $i -lt 4000 ]; do echo \"line $i 0123456789012345678901234567890 \
                 0123456789012345678901234567890\"; i=$((i+1)); done; echo printed; read x";
    start(&dir, "r", &["--retain", "30"], lines);
    let (mut writer, _, _) = join(&dir, "r", &request(24, 80, 0));
    writer.wait_output("printed");
    let mut viewer = Peer::connect(&dir.socket("r"));
    let seen: Attached = attach(&mut viewer, &request(24, 80, flag::VIEW));
    assert_eq!(seen.cols, 80);
    ready(&mut viewer);
    for n in 0..100 {
        writer.send(Tag::RESIZE, &request(24, 81 + n, 0).size.encode());
    }
    // An answer proves that the daemon has handled all of them.
    writer.send(Tag::STATUS, b"");
    writer.expect(Tag::STATUS);
    writer.send(Tag::INPUT, b"\r");
    let n = restores(&mut viewer);
    assert!((1..10).contains(&n), "{n} restores");
}

#[test]
fn only_a_mode_in_use_keeps_a_terminal_out() {
    let dir = Dir::new("p4mode");
    let steps = "stty -echo; for m in '[>4;2m' '[>4m' '[?1006h' '[?1000h' '[?1000l' '[?2004h' \
                 '[?2004l' '[>1u' '[<u'; do read x; printf \"\\033$m<done>\"; done; read x";
    start(&dir, "m", &["--retain", "30"], steps);
    let mut bare = request(24, 80, 0);
    bare.modes = Some(0);
    let mut typist = Peer::connect(&dir.socket("m"));
    let mut p = Peer::connect(&dir.socket("m"));
    for missing in [
        mode::MODIFY_OTHER_KEYS,
        0,
        0,
        mode::SGR_MOUSE,
        0,
        mode::BRACKETED_PASTE,
        0,
        mode::KITTY_KEYBOARD,
        0,
    ] {
        let before = status(&dir, "m").output;
        typist.send(Tag::SEND, b"\r");
        wait_until(Duration::from_secs(5), || {
            status(&dir, "m").output > before + 6
        });
        if missing == 0 {
            let (mut own, _, _) = join(&dir, "m", &bare);
            own.send(Tag::DETACH, b"");
            no_writer(&dir, "m");
            continue;
        }
        let refusal = attach(&mut p, &bare);
        assert_eq!(refusal, Attached::without(missing));
        assert_eq!(refusal.verdict, Verdict::Modes);
        let mut able = request(24, 80, 0);
        able.modes = Some(missing);
        let (mut own, _, _) = join(&dir, "m", &able);
        own.send(Tag::DETACH, b"");
        no_writer(&dir, "m");
    }
}
