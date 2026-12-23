/*
 * tako — Terminal emulator
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako
 * SPDX-License-Identifier: MIT
 */

// What is printed in the last column, or at the right margin: where the cursor
// is after it, and what comes next. Lines wrap there or do not (DECAWM).

use tako_core::terminal::Terminal;

const HEART: &str = "\u{2764}\u{FE0F}";
const NARROW_WATCH: &str = "\u{231A}\u{FE0E}";

fn terminal(cols: usize, text: &str) -> Terminal {
    let mut t = Terminal::new(cols, 4);
    t.feed(text.as_bytes());
    t
}

/// The cursor stays on the character, also if lines do not wrap. What joins
/// it comes after that.
#[test]
fn a_mark_at_the_end_of_a_line_that_does_not_wrap_joins_the_last_character() {
    for (text, shown) in [
        ("abce\u{301}", "abc\u{e9}".to_owned()),
        ("abcdx\u{301}", "abcx\u{301}".to_owned()),
        ("ab\u{231A}\u{FE0E}", format!("ab{NARROW_WATCH}")),
        ("ab\u{231A}\u{FE0E}x", format!("ab{NARROW_WATCH}x")),
        ("ab\u{2764}\u{FE0F}", format!("ab{HEART}")),
        ("ab\u{4e16}\u{301}", "ab\u{4e16}\u{301}".to_owned()),
    ] {
        let mut t = terminal(4, "\x1b[?7l");
        t.feed(text.as_bytes());
        assert_eq!((t.cursor(), t.plain_string()), ((0, 3), shown), "{text:?}");
    }
}

/// A window of one column has no second cell for a wide character.
#[test]
fn a_mark_joins_a_wide_character_in_one_column() {
    for wrap in ["\x1b[?7h", "\x1b[?7l"] {
        let mut t = terminal(1, wrap);
        t.feed("\u{4e16}\u{301}".as_bytes());
        assert_eq!(
            (t.cursor(), t.plain_string().trim_end()),
            ((0, 0), "\u{4e16}\u{301}")
        );
    }
}

/// Once lines wrap again the next character begins a line, as in xterm.
#[test]
fn a_due_wrap_waits_until_lines_wrap() {
    for text in ["abcd", "ab\u{4e16}", "ab\u{2764}\u{FE0F}"] {
        let mut t = terminal(4, "\x1b[?7l");
        t.feed(text.as_bytes());
        assert!(t.pending_wrap(), "{text:?}");
        t.feed(b"\x1b[?7hx");
        assert_eq!(t.plain_string(), format!("{text}\nx"));
    }
}

/// It is not printed there if lines do not wrap. So the text in front of it
/// keeps its place, and a mark behind it belongs to that text.
#[test]
fn a_wide_character_without_room_changes_nothing() {
    for (cols, setup) in [
        (4, "\x1b[?7l"),
        // Here the margin is in the way, and inserted text moves the rest.
        (10, "\x1b[5Gmore\x1b[?69h\x1b[1;4s\x1b[?7l\x1b[4h"),
    ] {
        let before = terminal(cols, &format!("{setup}\x1b[Habce"));
        let after = terminal(cols, &format!("{setup}\x1b[Habce\u{4e16}"));
        assert_eq!(after.plain_string(), before.plain_string(), "{setup:?}");
        assert_eq!(after.cursor(), (0, 3), "{setup:?}");
        assert!(after.pending_wrap(), "{setup:?}");

        let mut marked = after;
        marked.feed("\u{301}".as_bytes());
        let shown = before.plain_string().replacen('e', "\u{e9}", 1);
        assert_eq!(marked.plain_string(), shown, "{setup:?}");
    }
}

/// Behind the right margin the edge of the screen counts. A wrap from there
/// goes to the left margin, and from then on the right margin counts again.
#[test]
fn a_wrap_from_behind_the_right_margin_ends_at_that_margin() {
    for wide in ["\u{4e16}", HEART] {
        let mut t = terminal(10, "\x1b[?69h\x1b[3;4s\x1b[1;10H");
        t.feed(wide.as_bytes());
        assert_eq!((t.cursor(), t.pending_wrap()), ((1, 3), true), "{wide:?}");
        t.feed(b"x");
        assert_eq!(t.cursor(), (2, 3), "{wide:?}");
        assert_eq!(t.plain_string().trim_start(), format!("{wide}\n  x"));
    }
}
