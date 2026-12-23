/*
 * tako-core — remote terminal sessions
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako-core
 * SPDX-License-Identifier: MIT
 */

//! The user's terminal after `tako session attach`: session "two" is the
//! terminal, and session "one" has a program that uses all of it.
use super::cli::{client, listens, screen, server, wait};
use super::peer::Peer;
use super::*;

/// What a new client gets of the terminal, with `text` on it.
pub fn restored(desk: &Fixture, text: &str) -> String {
    let mut late = Peer::new(desk);
    let info = late.ok(0, "session.info", json!({"name":"two"}));
    let params = json!({"name":"two","sessionId":info["sessionId"]});
    late.ok(1, "session.view", params);
    String::from_utf8(late.output(1, text)).unwrap()
}

/// How the client ends.
enum End {
    /// By the key for it, as the keyboard mode of the program reports it.
    Key,
    /// By that key while there is no server.
    Alone,
    /// With the program, which leaves everything as it is.
    Program,
    Close,
    Takeover,
}

/// What the program turns on, on the shell's screen and on its own.
const SHELL: &str = "\\033[3g\\033[20h\\033[?45;1045h\\033[>3u\\033[>2u\\033[?1049h";
const FULL: &str = "\\033[?1000;1006;2004h\\033[>1u\\033[?25l\\033[5 q\\033[4;9r\\033[12;1H";
/// What shows that in a terminal.
const MARKS: [&str; 12] = [
    "[3g", "[20h", "?45h", "?1045h", "[>3u", "[>2u", "?1000h", "?2004h", "[>1u", "?25l", "[5 q",
    "[4;9r",
];
/// Colors that the program sets, and the user's own, which it only asks for.
const SET: &str = "\\033]11;#123456\\007\\033]4;1;#123456\\007";
const ASK: &str = "\\033]10;?\\007\\033]4;2;?\\007";
const COLORS: [&str; 2] = ["]11;", "]4;1;"];
/// What the terminal had before.
const OWN: [&str; 3] = ["]10;", "]4;2;", "[>8u"];

/// Runs `tako session ARGS` with a program that prints `color`, and ends it.
/// Returns the rows of the terminal without the client's own messages, and
/// what a new client gets of it.
fn after(args: &str, color: &str, end: End) -> (Vec<String>, String) {
    let (desk, f) = (Fixture::new(), Fixture::new());
    let program = f.0.join("program");
    let look = format!("{SHELL}{FULL}{color}");
    let script = format!("printf 'shell\\n{look}full-screen'; read -r x; echo more; read x");
    fs::write(&program, script).unwrap();
    let program = program.to_str().unwrap();
    let args = if args == "run" {
        format!("run one -- /bin/sh {program}")
    } else {
        f.ok(&["session", "create", "one", "--", "/bin/sh", program]);
        args.to_owned()
    };
    let (mut p, _) = client(&desk, &f, &format!("session {args}"), "full-screen");
    let before = restored(&desk, "full-screen");
    let set = COLORS.iter().filter(|_| color == SET);
    let marks = MARKS.iter().chain(&OWN).chain(set);
    let missing: Vec<_> = marks.filter(|m| !before.contains(**m)).collect();
    assert!(missing.is_empty(), "{missing:?} in {before:?}");
    if !args.starts_with("view") {
        p.input(1, b"\n");
        p.output(1, "more");
    }
    match end {
        End::Key => p.input(1, b"\x1b[92;5u"),
        End::Alone => {
            server(&f)(libc::SIGKILL);
            wait("the end of the server", || !listens(&f));
            std::thread::sleep(Duration::from_millis(300));
            p.input(1, b"\x1b[99;5u");
        }
        End::Program => p.input(1, b"\n"),
        End::Close => drop(f.ok(&["session", "close", "one"])),
        End::Takeover => {
            // Standard input is empty here, so this client leaves right after.
            let file = f.ok(&["session", "attach", "one", "--takeover"]);
            assert!(!file.contains("\x1b[r"), "{file:?}");
        }
    }
    wait("the end", || screen(&desk, "two").contains("code="));
    let rows = screen(&desk, "two");
    let rows = rows.lines().filter(|row| !row.starts_with("tako: "));
    let rows = rows.map(str::to_owned).collect();
    (rows, restored(&desk, "code="))
}

/// The terminal has what it had before, and nothing of the program.
fn only_its_own(state: &str) {
    let marks = MARKS.iter().chain(&COLORS);
    let left: Vec<_> = marks.filter(|m| state.contains(**m)).collect();
    assert!(left.is_empty(), "{left:?} in {state:?}");
    assert_eq!(OWN.map(|m| state.contains(m)), [true; 3], "{state:?}");
}

#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn the_terminal_is_as_before_the_program_in_the_session() {
    // A tab goes to column 8, a line feed keeps the column, and nothing moves
    // the cursor out of the first one.
    let next = ["code=0  |", "+        |"];
    let title = ["", "Session one (Ctrl+\\ to detach)"];
    let left = [&["shell", ""], &next[..]].concat();
    let ended = [&["shell"], &next[..]].concat();
    let run = |rows: &[&'static str]| [&title, rows].concat();
    for (args, color, end, rows) in [
        ("attach one", SET, End::Key, left.clone()),
        ("view one", ASK, End::Key, left.clone()),
        ("run", SET, End::Key, run(&left)),
        ("run", ASK, End::Program, run(&ended)),
        ("attach one --reconnect", ASK, End::Alone, left.clone()),
        ("attach one", ASK, End::Close, ended.clone()),
    ] {
        let (screen, state) = after(args, color, end);
        assert_eq!(screen, rows, "{args}: {state:?}");
        only_its_own(&state);
    }
}

#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn what_comes_next_has_its_place_and_its_letters() {
    let full = "0".repeat(80);
    let [code, next] = ["code=0  |", "+        |"];
    let text = "KEEP\\r\\n\\r\\n";
    let [here, below] = ["   code=0       |", "+                |"];
    // The shell begins with two signs for lines instead. Only a shift that is
    // still due makes the first one a letter.
    let signs = " ; printf \"\\033(0qq\\033(B\"";
    let lines = vec!["\u{2500}\u{2500}code=0        |", below];
    let due = vec!["q\u{2500}code=0        |", below];
    for (printed, then, rows) in [
        // The cursor is on the last character of a full row. The next one
        // goes to a new row all the same.
        ("%080d".to_owned(), "", vec![&*full, code, next]),
        (
            "\\033[?6h\\033[?6l\\033[2J\\033[3H%080d".to_owned(),
            "",
            vec![&*full, code, next],
        ),
        // The program has not left its own screen.
        (
            format!("{text}\\033[?1049halt"),
            "",
            vec!["KEEP", "", code, next],
        ),
        (
            format!("{text}\\0337\\033[?47halt"),
            "",
            vec!["KEEP", "", code, next],
        ),
        // A soft reset ends the mode in which `CSI s` sets margins.
        (
            format!("{text}\\033[?69h\\033[!p\\033[s\\033[?47h\\033[Halt"),
            "",
            vec!["KEEP", "", code, next],
        ),
        (
            format!("{text}\\033[?47halt"),
            "",
            vec!["KEEP", "", here, below],
        ),
        (
            format!("{text}\\033[?1047halt"),
            "",
            vec!["KEEP", "", here, below],
        ),
        // The next letter would be a sign for lines, or the next sign a letter.
        ("\\r\\033*0\\033N".to_owned(), "", vec![code, next]),
        ("\\r\\033+0\\033O".to_owned(), "", vec![code, next]),
        ("\\r\\033*0\\033N".to_owned(), signs, due),
        ("\\r\\033*0\\033Nq\\r".to_owned(), signs, lines.clone()),
        ("\\r\\033*0\\033N\u{4e2d}\\r".to_owned(), signs, lines),
    ] {
        let (desk, f) = (Fixture::new(), Fixture::new());
        let program = f.0.join("program");
        fs::write(&program, format!("printf '{printed}'")).unwrap();
        let args = format!("session run one -- /bin/sh {}{then}", program.display());
        drop(client(&desk, &f, &args, "code="));
        let screen = screen(&desk, "two");
        let screen: Vec<_> = screen.lines().skip(2).collect();
        assert_eq!(screen, rows, "{printed}{then}");
    }
}

/// A program with a screen of its own can have started the client.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn the_screen_that_was_shown_before_the_session_stays() {
    for printed in ["", "\\033N", "\\033Nq"] {
        let (desk, f) = (Fixture::new(), Fixture::new());
        let program = f.0.join("program");
        fs::write(&program, format!("printf 'text\\033*0{printed}'")).unwrap();
        let args = format!("session run one -- /bin/sh {}", program.display());
        let menu = "printf \"shell\\033[?1049hmenu\"";
        drop(client(&desk, &f, &format!("{menu} ; {args} ; :"), "code="));
        let state = restored(&desk, "code=");
        assert!(state.contains("?1049h"), "{printed}: {state:?}");
        let screen = screen(&desk, "two");
        let seen = ["shell", "menu", "text", "code=0"].map(|text| screen.contains(text));
        assert_eq!(seen, [false, true, true, true], "{printed}: {screen}");
    }
}

/// Whoever had the session can see what was on the screen. The client's message
/// and what the shell prints then have pushed it up.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_failure_leaves_the_last_picture() {
    let (screen, state) = after("attach one", "", End::Takeover);
    assert!(screen[7].starts_with("full-screen"), "{screen:?}");
    only_its_own(&state);
}

/// There is nothing to undo after a client that is refused, a viewer whose
/// terminal does not take the size of the session, or a program that prints
/// nothing.
#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn a_terminal_without_output_keeps_its_modes() {
    for (args, columns, end) in [
        ("session attach one", 80, "code=1"),
        ("session view one", 100, "code=1"),
        ("session run quiet -- true", 80, "code=0"),
    ] {
        let (desk, f) = (Fixture::new(), Fixture::new());
        f.ok(&["session", "create", "one", "--", "/bin/cat"]);
        let mut writer = Peer::new(&f);
        let params = json!({"name":"one","size":{"rows":24,"columns":columns}});
        writer.ok(1, "session.attach", params);
        drop(client(&desk, &f, args, end));
        let state = restored(&desk, end);
        assert!(state.contains("?2004h"), "{args}: {state:?}");
    }
}
