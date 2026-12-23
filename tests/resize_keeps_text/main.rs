/*
 * tako — Terminal emulator
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako
 * SPDX-License-Identifier: MIT
 */

//! Content printed before the first resize has to survive it.
//!
//! A session opens at the size the PTY was requested with and is resized to
//! what the view actually draws at a moment later, so everything a host says
//! on login -- the banner, the MOTD, the first prompt -- arrives at the old
//! width and has to be rewrapped rather than dropped.

mod cursor;
mod no_wrap;
mod random;
mod saved;

use tako_core::grid::{Cell, Color};
use tako_core::terminal::Terminal;

#[test]
fn narrowing_keeps_what_was_printed() {
    let mut t = Terminal::new(80, 24);
    t.feed(b"PTY xterm-256color 80x24\r\nAUTH password\r\nTYPE SOMETHING\r\n");
    assert!(
        t.dump_text().contains("AUTH password"),
        "sanity: text is there at 80 cols"
    );

    t.resize(47, 24);
    let after = t.dump_text();
    assert!(
        after.contains("AUTH password"),
        "narrowing lost the text:\n{after}"
    );
    assert!(
        after.contains("TYPE SOMETHING"),
        "narrowing lost the text:\n{after}"
    );
}

#[test]
fn keyboard_height_shrink_keeps_the_login_banner_on_screen() {
    // What the app actually does: the PTY is requested at 80x24, the view
    // first lays out at its full height, and autofocus then raises the software
    // keyboard and makes the terminal shorter. Everything the host said on
    // login arrives before either resize. The old regression test had the last
    // two sizes backwards, so it never exercised the failing row shrink.
    let mut t = Terminal::new(80, 24);
    t.feed(b"PTY xterm-256color 80x24\r\nAUTH password\r\nTYPE SOMETHING\r\n");
    t.resize(47, 41);
    t.resize(47, 24);

    let screen = t.dump_text();
    assert!(
        screen.contains("AUTH password"),
        "the login banner is no longer on screen after the resizes:\n{screen}"
    );
}

#[test]
fn orientation_round_trip_restores_rows_archived_by_a_transient_height() {
    // UIKit can hold an intermediate geometry long enough for the debounced
    // resize to apply: landscape width, but only one drawable terminal row.
    // The top two banner rows become history while the prompt remains active.
    // Growing the active area again must pull those adjacent history rows back
    // down, like upstream, instead of leaving a mostly blank screen containing
    // only the prompt.
    let mut t = Terminal::new(91, 7);
    t.feed(b"workspace - fixture pty ready\r\nUnicode OK\r\n$ ");

    t.resize(91, 1);
    assert!(t.buffer_text().contains("fixture pty ready"));
    assert!(!t.dump_text().contains("fixture pty ready"));

    t.resize(49, 17);
    let screen = t.dump_text();
    assert!(
        screen.contains("fixture pty ready"),
        "restored portrait left the banner in scrollback:\n{screen}"
    );
    assert!(
        screen.contains("Unicode OK"),
        "restored portrait lost row two:\n{screen}"
    );
    assert!(
        screen.contains("$"),
        "restored portrait lost the prompt:\n{screen}"
    );
    assert_eq!(
        t.cursor().0,
        2,
        "cursor did not follow the restored prompt row"
    );
}

/// A row, counted from the oldest one in the history, and whether it continues
/// the one before it.
fn row(t: &Terminal, index: usize) -> (&[Cell], bool) {
    let grid = t.active_grid();
    match grid.scrollback_len().checked_sub(index + 1) {
        Some(back) => (
            grid.scrollback_line(back).unwrap(),
            grid.scrollback_line_wrapped(back),
        ),
        None => {
            let row = index - grid.scrollback_len();
            (grid.row_cells(row), grid.is_line_wrapped(row))
        }
    }
}

/// The lines as they were printed, history first. Rows are joined where they
/// wrap; the cell a wide character left empty at the edge is no text.
fn lines(t: &Terminal) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for index in 0..t.active_grid().retained_rows() {
        let (cells, continues) = row(t, index);
        if !continues {
            lines.push(String::new());
        }
        let line = lines.last_mut().expect("the first row continues nothing");
        for cell in cells {
            if !cell.is_wide_spacer && !cell.is_wide_spacer_head {
                line.push(if cell.char == '\0' { ' ' } else { cell.char });
            }
        }
    }
    for line in &mut lines {
        line.truncate(line.trim_end().len());
    }
    let used = lines.iter().rposition(|line| !line.is_empty());
    lines.truncate(used.map_or(0, |last| last + 1));
    lines
}

/// A narrow window that grows taller takes lines back from the history. They
/// were printed in a wider one, and the end of them has to come along.
#[test]
fn a_taller_window_wraps_the_history_it_takes_back() {
    let mut t = Terminal::new(20, 3);
    for i in 0..6 {
        t.feed(format!("\r\nline {i} is long {i}.").as_bytes());
    }
    t.resize(10, 3);
    let before = lines(&t);
    t.resize(10, 9);
    assert_eq!(lines(&t), before);
    assert_eq!(
        t.dump_text(),
        "long 1.\nline 2 is\nlong 2.\nline 3 is\nlong 3.\nline 4 is\nlong 4.\nline 5 is\nlong 5."
    );
    assert_eq!(t.cursor(), (8, 7));
    // In a wider one they need fewer rows, and there is room for all of them.
    t.resize(20, 9);
    assert_eq!(t.active_grid().scrollback_len(), 0);
    assert_eq!(lines(&t), before);
}

/// With the cursor above the last row the history is left as it is. A line
/// that begins there and ends on the screen is still one line.
#[test]
fn a_line_that_begins_in_the_history_stays_one_line() {
    let mut t = Terminal::new(5, 3);
    t.feed(b"abcdefghijklmnopqrs\x1b[H");
    for (cols, screen) in [(10, "fghijklmno\npqrs\n"), (4, "jklm\nnopq\nrs")] {
        t.resize(cols, 3);
        assert_eq!(t.dump_text(), screen, "{cols}");
        assert_eq!(lines(&t), ["abcdefghijklmnopqrs"], "{cols}");
    }
    // The beginning of a very long one stays as it is, too.
    let long = "0123456789a".repeat(1500);
    let mut t = Terminal::new(10, 3);
    t.feed(long.as_bytes());
    t.resize(9, 3);
    assert_eq!(lines(&t), [long]);
    let widths = [0, 1600].map(|back| t.active_grid().scrollback_line(back).unwrap().len());
    assert_eq!(widths, [9, 10]);
}

/// A wide character that does not fit at the edge leaves a cell empty there.
/// That is no text in a wider window, also after a restore.
#[test]
fn the_cell_before_a_wrapped_wide_character_is_no_text() {
    let mut t = Terminal::new(5, 3);
    t.feed("ab\r\nabcd\u{4e16}x\r\nabcd\u{4e16}x".as_bytes());
    let mut restored = Terminal::new(5, 3);
    restored.feed(&t.replay_state());
    for t in [&mut t, &mut restored] {
        t.resize(10, 5);
        assert_eq!(t.dump_text(), "ab\nabcd\u{4e16}x\nabcd\u{4e16}x\n\n");
    }
    // Also when the character was in a row of one cell for a time, and the
    // empty cell in the history.
    let mut t = Terminal::new(5, 3);
    t.feed("abcd\u{4e16}xy\r\n\r\n\x1b[1;5H".as_bytes());
    for cols in [1, 5, 10] {
        t.resize(cols, 3);
    }
    assert_eq!(t.dump_text(), "abcd\u{4e16}xy\n\n");
    // Also for one that a selector made narrow, and in rows that have moved.
    let mut t = Terminal::new(5, 4);
    t.feed("abcd\u{231A}\u{FE0E}xy\x1b[T".as_bytes());
    t.resize(10, 4);
    assert_eq!(t.dump_text(), "\nabcd\u{231A}\u{FE0E}xy\n\n");
}

/// Every row ends where it would if the text was printed at that width. A
/// selector can make a character narrow, but by then it has had no room at the
/// edge.
#[test]
fn a_line_wraps_as_if_it_was_printed() {
    let text = "ab\u{231A}\u{FE0E}c\u{4e16}d\u{2764}\u{FE0F}\u{231A}\u{FE0E}\u{231A}\u{FE0E}\
                e\u{1F1FA}\u{1F1F8}fg\u{231A}\u{FE0E}\r\n";
    let printed = |cols| {
        let mut t = Terminal::new(cols, 20);
        t.feed(text.as_bytes());
        t
    };
    let state = |t: &Terminal| {
        let rows = (0..20).map(|index| row(t, index));
        let rows: Vec<_> = rows.map(|(cells, wraps)| (cells.to_vec(), wraps)).collect();
        (rows, t.cursor(), t.pending_wrap())
    };
    for from in 1..=20 {
        for to in 1..=20 {
            let mut t = printed(from);
            t.resize(to, 20);
            let (is, should) = (state(&t), state(&printed(to)));
            for (index, (is, should)) in is.0.iter().zip(&should.0).enumerate() {
                assert_eq!(is, should, "{from} to {to}, row {index}");
            }
            assert_eq!((is.1, is.2), (should.1, should.2), "{from} to {to}");
        }
    }
    // One that was pushed to the edge has room in a wider window.
    let mut t = Terminal::new(10, 3);
    t.feed("0123456\u{231A}\u{FE0E}\x1b[1;8H\x1b[2@\r\nnext".as_bytes());
    assert_eq!(t.active_grid().row_cells(0)[9].char, '\u{231A}');
    t.resize(12, 3);
    assert_eq!(t.dump_text(), "0123456  \u{231A}\u{FE0E}\nnext\n");
}

/// Without the character it was left for it is a blank like any other.
#[test]
fn the_cell_is_a_blank_once_the_wide_character_is_gone() {
    let mut t = Terminal::new(5, 3);
    t.feed("abcd\u{4e16}\x1b[2;1Hxy".as_bytes());
    t.resize(10, 3);
    assert_eq!(t.dump_text(), "abcd xy\n\n");
    // At the end of a line it takes no row, here after ED, DL and IL.
    for (gone, screen) in [
        ("\x1b[2;1H\x1b[J\x1b[3;1Hxy", "abcd\n\nxy"),
        ("\r\nxy\x1b[2;1H\x1b[M", "abcd\nxy\n"),
        ("\x1b[2;1H\x1b[L", "abcd\n\n\u{4e16}"),
    ] {
        let mut t = Terminal::new(5, 3);
        t.feed(format!("abcd\u{4e16}{gone}").as_bytes());
        t.resize(4, 3);
        assert_eq!(t.dump_text(), screen);
    }
    // Without autowrap nothing is wrapped again, and it is a blank as well.
    let mut t = Terminal::new(5, 3);
    t.feed("abcd\u{4e16}\x1b[?7l".as_bytes());
    t.resize(10, 3);
    assert_eq!(t.active_grid().row_cells(0)[4], Cell::default());
    t.feed(b"\x1b[1;6Hxy");
    assert_eq!(t.dump_text(), "abcd xy\n\u{4e16}\n");
}

/// A row of one cell has no room for the second one of a wide character. It is
/// there again in a wider window, also when no line is wrapped again.
#[test]
fn a_wide_character_gets_its_second_cell_back() {
    for mode in ["\x1b[?7h", "\x1b[?7l"] {
        let mut t = Terminal::new(2, 4);
        t.feed("ab\u{4e16}\x1b[1;1H".as_bytes());
        let wide = t.active_grid().row_cells(1).to_vec();
        t.resize(1, 4);
        t.feed(mode.as_bytes());
        t.resize(1, 5);
        t.resize(2, 4);
        let rows = (0..4).map(|row| t.active_grid().row_cells(row));
        assert_eq!(rows.filter(|row| **row == wide[..]).count(), 1, "{mode:?}");
    }
}

/// A bar of colour keeps it, and takes no second row in a narrower window.
#[test]
fn blanks_keep_their_background() {
    let mut t = Terminal::new(10, 2);
    t.feed(b"\x1b[44mab\x1b[K\x1b[0m\r\ncd");
    let blue = t.active_grid().row_cells(0)[9].bg;
    assert_ne!(blue, Color::Default);
    for (cols, bar) in [(6, 6), (12, 6)] {
        t.resize(cols, 2);
        assert_eq!(t.dump_text(), "ab\ncd");
        let row = t.active_grid().row_cells(0);
        assert!(row[..bar].iter().all(|cell| cell.bg == blue), "{cols}");
        assert!(row[bar..].iter().all(|cell| cell.bg == Color::Default));
    }
    // So does the cell a wide character leaves empty at the edge.
    let mut t = Terminal::new(10, 2);
    t.feed("\x1b[44mabcd\u{4e16}".as_bytes());
    t.resize(5, 2);
    assert_eq!(t.active_grid().row_cells(0)[4].bg, blue);
}
