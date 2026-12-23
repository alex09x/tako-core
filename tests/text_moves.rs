/*
 * tako — Terminal emulator
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako
 * SPDX-License-Identifier: MIT
 */

//! What moves text in a row or between margins. A wide character moves whole:
//! if only one half of it has to go, both cells are blank after that.

use tako_core::terminal::Terminal;

/// The two rows after some input. `<` is the second cell of a wide character,
/// `.` an empty one.
fn rows(input: &str) -> [String; 2] {
    let mut t = Terminal::new(8, 2);
    t.feed(input.as_bytes());
    [0, 1].map(|row| {
        let cells = t.active_grid().row_cells(row).iter();
        let shown = cells.map(|cell| match cell.char {
            _ if cell.is_wide_spacer => '<',
            '\0' => '.',
            c => c,
        });
        shown.collect()
    })
}

#[test]
fn text_is_inserted_before_a_wide_character() {
    for (insert, row) in [
        ("\x1b[@", "ab.世<c.."),
        ("\x1b[2@", "ab..世<c."),
        ("\x1b['}", "ab.世<c.."),
        ("\x1b[4hz", "abz世<c.."),
        ("\x1b[4h界", "ab界<世<c."),
    ] {
        let input = format!("ab世c\x1b[3G{insert}");
        assert_eq!(rows(&input)[0], row, "{insert:?}");
    }
}

#[test]
fn halves_in_a_row_are_blank() {
    for (input, row) in [
        ("ab世c\x1b[4G\x1b[@", "ab...c.."),
        ("ab世c\x1b[4G\x1b['}", "ab...c.."),
        ("世界c\x1b[2G\x1b[2P", "..c....."),
        ("世界c\x1b[2G\x1b[2'~", "..c....."),
        ("世b界c\x1b[?69h\x1b[1;4s\x1b[3@", ".....c.."),
        ("世b界c\x1b[?69h\x1b[1;4s\x1b[3'}", ".....c.."),
    ] {
        assert_eq!(rows(input)[0], row, "{input:?}");
    }
}

#[test]
fn halves_between_margins_are_blank() {
    let up = ["\x1b[S", "\x1b[2;2H\n", "\x1b[1;2H\x1b[M"];
    let down = ["\x1b[T", "\x1b[1;2H\x1bM", "\x1b[1;2H\x1b[L"];
    for (moves, text, margins, expected) in [
        (up, "世a\r\n界b", "2;3", ["..b.....", "........"]),
        (up, "a世\r\nb界", "1;2", ["b.......", "........"]),
        (down, "世a\r\n界b", "2;3", ["........", "..a....."]),
        (down, "a世\r\nb界", "1;2", ["........", "a......."]),
        (up, "abc\r\nd世e", "2;3", ["a世<.....", "d..e...."]),
        (down, "a世b\r\ncde", "2;3", ["a..b....", "c世<....."]),
    ] {
        for scroll in moves {
            let input = format!("{text}\x1b[?69h\x1b[{margins}s{scroll}");
            assert_eq!(rows(&input), expected, "{input:?}");
        }
    }
}

#[test]
fn columns_behind_the_margin_stay() {
    for (insert, row) in [
        ("\x1b['}", ".acd...."),
        ("\x1b[2'}", "..cd...."),
        ("\x1b[9'}", "..cd...."),
        ("\x1b[2'~", "..cd...."),
    ] {
        let input = format!("abcd\x1b[?69h\x1b[1;2s{insert}");
        assert_eq!(rows(&input)[0], row, "{insert:?}");
    }
}
