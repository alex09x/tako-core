/*
 * tako — Terminal emulator
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako
 * SPDX-License-Identifier: MIT
 */

//! Where the cursor is after a resize.

use super::lines;
use tako_core::terminal::Terminal;

/// A character is due in the next row when the last one is at the edge. It
/// follows that one wherever a resize puts it, and does not replace it.
#[test]
fn text_that_reached_the_edge_goes_on_after_a_resize() {
    for (cols, rows, screen) in [
        (5, 4, "abcde\nfg\n\n"),
        (8, 3, "abcdefg\n\n"),
        (4, 3, "abcd\nefg\n"),
    ] {
        let mut t = Terminal::new(5, 3);
        t.feed(b"abcde");
        t.resize(cols, rows);
        t.feed(b"fg");
        assert_eq!(t.dump_text(), screen, "{cols}x{rows}");
        assert_eq!(lines(&t), ["abcdefg"], "{cols}x{rows}");
    }
    // Also when autowrap is off by then.
    let mut t = Terminal::new(5, 3);
    t.feed(b"abcde\x1b[?7l");
    t.resize(8, 3);
    t.feed(b"fg");
    assert_eq!(t.dump_text(), "abcdefg\n\n");
}

/// Every text of up to four characters, narrow or wide, through small windows.
#[test]
fn text_goes_on_after_its_last_character() {
    let mut texts = vec![String::new()];
    for n in 0..15 {
        let longer = ["a", "\u{4e16}"].map(|c| format!("{}{c}", texts[n]));
        texts.extend(longer);
    }
    for text in &texts {
        for (first, second, last) in (0..36).map(|n| (2 + n % 3, 1 + n / 3 % 4, 2 + n / 12)) {
            let mut t = Terminal::new(first, 2);
            t.feed(text.as_bytes());
            t.resize(second, 2);
            // Also in a terminal that was restored in between.
            let mut restored = Terminal::new(second, 2);
            restored.feed(&t.replay_state());
            for t in [&mut t, &mut restored] {
                t.resize(last, 2);
                t.feed(b"x");
                assert_eq!(lines(t), [format!("{text}x")], "{first} {second} {last}");
            }
        }
    }
}

/// Text below it can push the row into the history. The cursor is in the row
/// of another line then, and what is printed there begins no new row.
#[test]
fn a_wrap_is_not_due_in_the_row_of_another_line() {
    for (cols, screen) in [(5, "B   X\nC"), (8, "B   X\nC"), (3, "BX\nC")] {
        let mut t = Terminal::new(5, 3);
        t.feed(b"abcde\r\nB\r\nC\x1b[1;1H12345");
        t.resize(cols, 2);
        t.feed(b"X");
        assert_eq!(t.dump_text(), screen, "{cols}");
        assert_eq!(lines(&t)[0], "12345", "{cols}");
    }
}
