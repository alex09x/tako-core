/*
 * tako — Terminal emulator
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako
 * SPDX-License-Identifier: MIT
 */

//! A resize while the program on the screen has turned autowrap off.

use super::lines;
use tako_core::terminal::Terminal;

fn without_autowrap(input: &str) -> Terminal {
    let mut t = Terminal::new(10, 4);
    t.feed(input.as_bytes());
    t.feed(b"\x1b[?7l");
    t
}

/// The first rows go to the history, not the last ones with the cursor away.
#[test]
fn a_shorter_window_keeps_the_last_rows() {
    for cols in [10, 5, 12] {
        let mut t = without_autowrap("0123456789\r\nb\r\nc\x1b7\r\nd");
        t.resize(cols, 2);
        assert_eq!(t.dump_text(), "c\nd", "{cols}");
        assert_eq!(t.cursor(), (1, 1), "{cols}");
        assert_eq!(lines(&t), ["0123456789", "b", "c", "d"], "{cols}");
        t.feed(b"\x1b8");
        assert_eq!(t.cursor(), (0, 1), "{cols}");
    }
}

/// Blank rows below the cursor are no text to keep.
#[test]
fn blank_rows_at_the_end_go_first() {
    for cols in [10, 5, 12] {
        let mut t = without_autowrap("a\r\nb");
        t.resize(cols, 2);
        assert_eq!(t.dump_text(), "a\nb", "{cols}");
        assert_eq!(t.active_grid().scrollback_len(), 0, "{cols}");
    }
}

/// From the last row a taller window brings rows back, as long as they need
/// not be cut or wrapped again.
#[test]
fn a_taller_window_brings_back_rows_of_its_width() {
    let mut t = without_autowrap("a\r\nb\r\nc\r\nd\r\ne\r\nf");
    t.resize(10, 5);
    assert_eq!(t.dump_text(), "b\nc\nd\ne\nf");
    t.resize(8, 6);
    assert_eq!(t.dump_text(), "b\nc\nd\ne\nf\n");
    assert_eq!(t.cursor(), (4, 1));
    assert_eq!(lines(&t), ["a", "b", "c", "d", "e", "f"]);
    // Away from the last row nothing comes back.
    t.resize(8, 5);
    t.feed(b"\x1b[H");
    t.resize(10, 6);
    assert_eq!(t.dump_text(), "b\nc\nd\ne\nf\n");
}

/// The next character replaces the one at the cursor, also where a wide one
/// had no room.
#[test]
fn a_cursor_before_a_wide_character_stays_in_its_row() {
    for (cols, rows, screen) in [(10, 5, "012345678X\n\u{4e16}"), (6, 4, "01234X\n\u{4e16}")] {
        let mut t = without_autowrap("0123456789\x1b7\x1b[H012345678\u{4e16}\x1b8");
        t.resize(cols, rows);
        t.feed(b"X\x1b8");
        assert_eq!(t.plain_string(), screen, "{cols}x{rows}");
        assert_eq!(t.cursor(), (0, cols - 1), "{cols}x{rows}");
    }
}

/// Only the screen of that program is cut. What it was drawn over is wrapped.
#[test]
fn text_is_cut_at_the_edge() {
    let mut t = without_autowrap("0123456789\r\nabc\u{4e16}\u{4e16}\x1b[1;8H");
    t.resize(6, 4);
    assert_eq!(t.dump_text(), "012345\nabc\u{4e16}\n\n");
    assert_eq!(t.cursor(), (0, 5));
    t.resize(10, 4);
    assert_eq!(t.dump_text(), "012345\nabc\u{4e16}\n\n");
}
