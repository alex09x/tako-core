/*
 * tako — Terminal emulator
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako
 * SPDX-License-Identifier: MIT
 */

//! Where a saved cursor is after a resize, and the shell's screen while a
//! full-screen program runs.

use super::lines;
use tako_core::terminal::Terminal;

fn terminal(cols: usize, rows: usize, input: &str) -> Terminal {
    let mut t = Terminal::new(cols, rows);
    t.feed(input.as_bytes());
    t
}

/// The same terminal once more, history and all.
fn copy(t: &Terminal) -> Terminal {
    let mut next = Terminal::new(1, 1);
    next.import_checkpoint(&t.export_checkpoint().unwrap())
        .unwrap();
    next
}

/// What a client gets that attaches now.
fn restored(t: &Terminal) -> Terminal {
    let grid = t.active_grid();
    let mut next = Terminal::new(grid.cols(), grid.rows());
    next.feed(&t.replay_state());
    next
}

/// Leaving a full-screen program shows what the window would show had it not
/// run, whatever it did to its own screen, cursor and modes.
#[test]
fn the_screen_behind_a_program_is_resized_like_any_other() {
    let program = "\x1b[?1049h~\r\n~\x1b[4;4H\x1b7\x1b[31m\x1b[?7l";
    for text in [
        "$ vim",
        "1\r\n2\r\n3\r\n4\r\n5\r\n6\r\n$ vim",
        "1\r\n2\r\n3\r\n4\r\n5\r\n6\r\n\x1b[2;1H$ vim",
        "1\r\n2\r\n0123456789",
        "1\r\n2\r\n3\r\n4\r\n0123456789012345678901234567\r\n$ vim notes.md",
        "\u{4e16}\u{4e16}\u{4e16}a\u{4e16}\u{4e16}\r\n\r\n\r\n\u{4e16}\u{4e16}\u{4e16}\u{4e16}\u{4e16}",
        "1\r\n2\r\n\x1b[5;1Hbelow\x1b[2;9H",
    ] {
        for size in (0..112).map(|n| (1 + n % 14, 1 + n / 14)) {
            let mut plain = terminal(10, 5, text);
            let behind = terminal(10, 5, &format!("{text}{program}"));
            let mut screens = [restored(&behind), behind];
            for (cols, rows) in [size, (12, 4)] {
                plain.resize(cols, rows);
                for t in &mut screens {
                    t.resize(cols, rows);
                    // A restore splits a line that the history has at another
                    // width, so that one is not asked for its lines.
                    for (mut t, whole) in [(copy(t), true), (restored(t), false)] {
                        t.feed(b"\x1b[?7h\x1b[?1049l");
                        let context = format!("{text:?}, {size:?}, {cols}x{rows}");
                        assert_eq!(t.dump_text(), plain.dump_text(), "{context}");
                        assert_eq!(t.cursor(), plain.cursor(), "{context}");
                        assert_eq!(t.pending_wrap(), plain.pending_wrap(), "{context}");
                        if whole {
                            assert_eq!(lines(&t), lines(&plain), "{context}");
                        }
                    }
                }
            }
        }
    }
}

/// Entered with mode 47 or 1047, which save nothing, a program leaves the cursor
/// where it had its own. No row comes back from the history for it.
#[test]
fn without_a_saved_cursor_the_history_stays_where_it_is() {
    let mut t = terminal(3, 2, "a\r\nb\r\nc\r\nd\x1b[?47h");
    t.resize(3, 4);
    t.feed(b"\x1b[?47l");
    assert_eq!(t.dump_text(), "c\nd\n\n");
    assert_eq!(lines(&t), ["a", "b", "c", "d"]);
}

/// Upstream test: "Terminal: resize with reflow and saved cursor"
#[test]
fn a_saved_cursor_stays_on_its_character() {
    let mut t = terminal(2, 3, "1A2B\x1b[2;2H\x1b7");
    t.resize(5, 3);
    t.feed(b"\x1b8");
    assert_eq!(t.dump_text(), "1A2B\n\n");
    assert_eq!(t.cursor(), (0, 3));
}

/// Upstream tests: "Terminal: resize pending wrap live and saved cursors",
/// "Terminal: resize with reflow and saved cursor pending wrap" and
/// "Terminal: saved cursor survives repeated widening"
#[test]
fn text_goes_on_after_the_one_it_was_saved_behind() {
    for (size, text, sizes, screen) in [
        ((4, 5), "ABCD", &[(6, 6)][..], "ABCDX"),
        ((4, 5), "ABCD", &[(3, 6)], "ABC\nDX"),
        ((4, 5), "ABCD", &[(2, 6)], "AB\nCD\nX"),
        ((4, 5), "ABCD", &[(4, 6)], "ABCD\nX"),
        ((4, 5), "ABCDEFGH", &[(6, 6)], "ABCDEF\nGHX"),
        ((4, 5), "AB\u{754c}", &[(6, 6)], "AB\u{754c}X"),
        ((4, 5), "ABC", &[(6, 6)], "ABCX"),
        ((2, 3), "1A2B", &[(5, 3)], "1A2BX"),
        ((4, 5), "abc\r\nAAA|", &[(5, 5), (6, 5)], "abc\nAAA|X"),
        // The text above it takes more rows, or fewer.
        (
            (4, 6),
            "abcdefgh\r\nij",
            &[(2, 6), (3, 6)],
            "abc\ndef\ngh\nijX",
        ),
        // The first rows went to the history, and came back.
        ((4, 4), "a\r\nb\r\nc\r\nd", &[(4, 2), (4, 4)], "a\nb\nc\ndX"),
    ] {
        for save in ["", "\x1b7\x1b[31m"] {
            let mut t = terminal(size.0, size.1, &format!("{text}{save}"));
            for &(cols, rows) in sizes {
                t.resize(cols, rows);
            }
            if !save.is_empty() {
                t.feed(b"\x1b8");
            }
            t.feed(b"X");
            assert_eq!(t.plain_string(), screen, "{text:?} {sizes:?} {save:?}");
        }
    }
}

/// Programs save a cursor and forget it. It is no reason to keep a blank row,
/// or to move text into the history for it.
#[test]
fn a_forgotten_one_does_not_move_the_text() {
    for (cols, rows) in [(10, 3), (6, 3), (12, 2)] {
        let mut t = terminal(10, 6, "\x1b[6;3H\x1b7\x1b[2J\x1b[H$ ls\r\na\x1b[1;5H");
        t.resize(cols, rows);
        assert_eq!(t.active_grid().scrollback_len(), 0, "{cols}x{rows}");
        assert_eq!(t.plain_string(), "$ ls\na", "{cols}x{rows}");
        // It is on the last row that is left.
        t.feed(b"\x1b8");
        assert_eq!(t.cursor(), (rows - 1, 2), "{cols}x{rows}");
    }
}

#[test]
fn a_saved_cursor_away_from_the_text() {
    for (size, input, new, cursor, screen) in [
        // In the blanks after it: at the edge, or behind text that reaches it.
        (
            (10, 3),
            "abc\x1b[1;9H\x1b7\r\nd",
            (5, 3),
            (0, 4),
            "abc X\nd",
        ),
        (
            (10, 3),
            "abcde\x1b[1;9H\x1b7\r\nd",
            (5, 3),
            (0, 4),
            "abcde\nX",
        ),
        (
            (10, 3),
            "abc\u{4e16}\x1b[1;9H\x1b7\r\nd",
            (5, 3),
            (0, 4),
            "abc\u{4e16}\nX",
        ),
        (
            (10, 3),
            "abc\x1b[1;9H\x1b7\r\nd",
            (12, 3),
            (0, 8),
            "abc     X\nd",
        ),
        // The line went on in a blank row, and the window has no room for it.
        (
            (6, 4),
            "12\r\nabcdefg\r\x1b[K\x1b[3;3H\x1b7\x1b[H",
            (6, 2),
            (1, 5),
            "abcdef\nX",
        ),
        // In a blank row below it.
        (
            (10, 6),
            "ab\r\n\r\n\r\n \x1b7\x1b[1;3H",
            (5, 6),
            (3, 1),
            "ab\n\n\n X",
        ),
        (
            (10, 6),
            "0123456789\x1b[4;2H\x1b7\x1b[1;3H",
            (5, 6),
            (4, 1),
            "01234\n56789\n\n\n X",
        ),
        // A wide character that had no room is where the next one goes.
        (
            (5, 3),
            "01234\x1b7\x1b[H0123\u{4e16}",
            (8, 3),
            (0, 4),
            "0123X",
        ),
        // At the same width it stays where it is.
        (
            (5, 3),
            "01234\x1b7\x1b[H0123\u{4e16}",
            (5, 4),
            (0, 4),
            "0123\nX",
        ),
        // Its row went to the history.
        ((10, 3), "ab\x1b7\r\nc\r\nd", (10, 1), (0, 2), "d X"),
        ((10, 3), "ab\x1b7\r\nc\r\nd", (12, 1), (0, 2), "d X"),
        // A due wrap at a margin that is gone, with a wide character on it.
        (
            (6, 3),
            "\x1b[?69h\x1b[1;5sabcde\x1b7\x1b[?69l\x1b[1;5H\u{4e16}",
            (6, 4),
            (0, 5),
            "abcd\u{4e16}\nX",
        ),
        (
            (6, 3),
            "\x1b[?69h\x1b[1;4sabcd\x1b7\x1b[?69l",
            (6, 4),
            (0, 4),
            "abcdX",
        ),
    ] {
        let mut t = terminal(size.0, size.1, input);
        t.resize(new.0, new.1);
        t.feed(b"\x1b8");
        assert_eq!(t.cursor(), cursor, "{input:?}");
        t.feed(b"X");
        assert_eq!(t.plain_string(), screen, "{input:?}");
    }
}

/// The program's own one moves as well, and autowrap changes nothing for the
/// screen behind it.
#[test]
fn a_program_keeps_its_own() {
    let mut t = terminal(
        10,
        4,
        "0123456789\x1b[?1049h\x1b[Habcdefgh\x1b[1;7H\x1b7\x1b[H\x1b[?7l",
    );
    t.resize(5, 4);
    t.feed(b"\x1b8");
    assert_eq!(t.cursor(), (0, 4));
    t.feed(b"\x1b[?7h\x1b[?1049l");
    assert_eq!(t.plain_string(), "01234\n56789");
    let mut t = terminal(10, 4, "$ vim\x1b[?1049h\x1b[Habcdefgh\x1b[1;7H\x1b7\x1b[H");
    t.resize(5, 4);
    t.feed(b"\x1b8X");
    assert_eq!(t.plain_string(), "abcde\nfXh");
}
