/*
 * tako — Terminal emulator
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako
 * SPDX-License-Identifier: MIT
 */

//! Where each move takes the cursor, between margins and outside of them. The
//! places are those of xterm.

use tako_core::terminal::Terminal;

/// Rows 4 to 8 and columns 5 to 10 of a screen with 10 rows and 20 columns.
const REGION: &str = "\x1b[?69h\x1b[5;10s\x1b[4;8r";

/// A row and a column of the whole screen, counted from 1.
type Place = (usize, usize);

/// Every move goes from the first place to the second one.
fn check(origin_mode: bool, moves: &[(Place, &str, Place)]) {
    let (mode, above, before) = match origin_mode {
        true => ("\x1b[?6h", 3, 4),
        false => ("", 0, 0),
    };
    for &(from, how, to) in moves {
        let start = format!("{};{}", from.0 - above, from.1 - before);
        let mut term = Terminal::new(20, 10);
        term.feed(format!("{REGION}{mode}\x1b[{start}H{how}").as_bytes());
        let (row, col) = term.cursor();
        assert_eq!((row + 1, col + 1), to, "{how:?} from {from:?}");
    }
}

#[test]
fn a_margin_stops_what_moves_towards_it() {
    check(
        false,
        &[
            ((6, 6), "\x1b[99A", (4, 6)),
            ((10, 6), "\x1b[99A", (4, 6)),
            ((3, 6), "\x1b[99A", (1, 6)),
            ((6, 6), "\x1b[99B", (8, 6)),
            ((2, 6), "\x1b[99B", (8, 6)),
            ((9, 6), "\x1b[99B", (10, 6)),
            ((6, 6), "\x1b[99C", (6, 10)),
            ((6, 10), "\x1b[C", (6, 10)),
            ((6, 2), "\x1b[99C", (6, 10)),
            ((6, 12), "\x1b[99C", (6, 20)),
            ((6, 8), "\x1b[99D", (6, 5)),
            ((6, 15), "\x1b[99D", (6, 5)),
            ((6, 3), "\x1b[99D", (6, 1)),
            ((6, 6), "\x08", (6, 5)),
            ((6, 5), "\x08", (6, 5)),
            ((6, 4), "\x08", (6, 3)),
            ((6, 8), "\r", (6, 5)),
            ((6, 15), "\r", (6, 5)),
            ((6, 3), "\r", (6, 1)),
            // CNL and CPL are a move down or up, and a carriage return.
            ((6, 8), "\x1b[E", (7, 5)),
            ((6, 3), "\x1b[99E", (8, 1)),
            ((6, 8), "\x1b[F", (5, 5)),
            ((6, 3), "\x1b[99F", (4, 1)),
        ],
    );
}

#[test]
fn a_position_is_counted_from_the_margins_in_origin_mode_only() {
    check(
        false,
        &[
            ((6, 8), "\x1b[2;3H", (2, 3)),
            ((6, 8), "\x1b[99;99f", (10, 20)),
            ((6, 8), "\x1b[2G", (6, 2)),
            ((6, 8), "\x1b[99`", (6, 20)),
            ((6, 8), "\x1b[2d", (2, 8)),
            ((6, 8), "\x1b[99d", (10, 8)),
            ((6, 8), "\x1b[5a", (6, 13)),
            ((6, 8), "\x1b[99a", (6, 20)),
            ((6, 8), "\x1b[3e", (9, 8)),
            ((6, 8), "\x1b[99e", (10, 8)),
            ((6, 8), "\x1b[?6l", (1, 1)),
        ],
    );
    check(
        true,
        &[
            ((6, 8), "\x1b[2;3H", (5, 7)),
            ((6, 8), "\x1b[99;99f", (8, 10)),
            ((6, 8), "\x1b[2G", (6, 6)),
            ((6, 8), "\x1b[99`", (6, 10)),
            ((6, 8), "\x1b[2d", (5, 8)),
            ((6, 8), "\x1b[99d", (8, 8)),
            ((6, 8), "\x1b[a", (6, 9)),
            ((6, 8), "\x1b[99a", (6, 10)),
            ((6, 8), "\x1b[e", (7, 8)),
            ((6, 8), "\x1b[99e", (8, 8)),
            ((6, 8), "\r", (6, 5)),
            ((6, 8), "\x1b[?6h", (4, 5)),
            // New margins, and the first place between them.
            ((6, 8), "\x1b[2;7r", (2, 5)),
            ((6, 8), "\x1b[3;9s", (4, 3)),
        ],
    );
}

/// The cursor can be restored to a place outside of new margins. Every move to
/// a position then takes it between them, in both directions.
#[test]
fn a_position_in_origin_mode_is_never_outside_of_the_margins() {
    for (how, to) in [
        ("\x1b[2G", (4, 6)),
        ("\x1b[2d", (5, 5)),
        ("\x1b[a", (4, 6)),
        ("\x1b[e", (5, 5)),
    ] {
        let mut term = Terminal::new(20, 10);
        term.feed(format!("\x1b[?6h\x1b[2;3H\x1b7{REGION}\x1b8").as_bytes());
        assert_eq!(term.cursor(), (1, 2));
        term.feed(how.as_bytes());
        let (row, col) = term.cursor();
        assert_eq!((row + 1, col + 1), to, "{how:?}");
    }
}

/// The tab stops are in the columns 1, 9 and 17.
#[test]
fn a_tab_stops_at_the_right_margin() {
    check(
        false,
        &[
            ((6, 6), "\t", (6, 9)),
            ((6, 6), "\t\t", (6, 10)),
            ((6, 6), "\x1b[2I", (6, 10)),
            ((6, 10), "\t", (6, 10)),
            ((6, 12), "\t", (6, 17)),
            ((6, 12), "\x1b[99I", (6, 20)),
            ((6, 10), "\x1b[Z", (6, 9)),
            ((6, 10), "\x1b[2Z", (6, 1)),
        ],
    );
    // At the left one it stops in origin mode.
    check(
        true,
        &[((6, 10), "\x1b[Z", (6, 9)), ((6, 8), "\x1b[9Z", (6, 5))],
    );
}

#[test]
fn a_vertical_tab_and_a_form_feed_are_line_feeds() {
    for feed in ["\n", "\x0b", "\x0c"] {
        let line_feed_mode = format!("\x1b[20h{feed}");
        check(
            false,
            &[
                ((6, 8), feed, (7, 8)),
                ((6, 8), &line_feed_mode, (7, 5)),
                ((6, 3), &line_feed_mode, (7, 1)),
                ((8, 8), &line_feed_mode, (8, 5)),
                ((6, 8), "\x1bE", (7, 5)),
                ((6, 3), "\x1bE", (7, 1)),
            ],
        );
    }
}

/// The cursor is still between the margins when the region has to scroll.
#[test]
fn a_new_line_at_the_bottom_margin_scrolls_the_region() {
    for new_line in ["\x1bE", "\x1b[20h\n", "\x1b[20h\x0c"] {
        let mut term = Terminal::new(20, 10);
        term.feed(format!("{REGION}\x1b[8;5Hlast{new_line}next").as_bytes());
        let scrolled = format!("{}    last\n    next", "\n".repeat(6));
        assert_eq!(term.plain_string(), scrolled, "{new_line:?}");

        let mut term = Terminal::new(20, 10);
        term.feed(format!("{REGION}\x1b[8;5Hlast\x1b[8;3H{new_line}next").as_bytes());
        let stays = format!("{}nextlast", "\n".repeat(7));
        assert_eq!(term.plain_string(), stays, "{new_line:?}");

        // It comes back to the left margin, but after the line feed.
        let mut term = Terminal::new(20, 10);
        term.feed(format!("{REGION}\x1b[8;5Hlast\x1b[8;12H{new_line}next").as_bytes());
        let stays = format!("{}    next", "\n".repeat(7));
        assert_eq!(term.plain_string(), stays, "{new_line:?}");
    }
}

/// A full row leaves the cursor in its last column, and the next character
/// goes to the next row.
#[test]
fn a_move_ends_a_wrap_that_is_due() {
    let due = |how: &str| {
        let mut term = Terminal::new(5, 4);
        term.feed(b"\r\nABCDE");
        assert!(term.pending_wrap());
        term.feed(how.as_bytes());
        term.pending_wrap()
    };
    for how in [
        "\x1b[A",
        "\x1b[B",
        "\x1b[C",
        "\x1b[D",
        "\x1b[E",
        "\x1b[F",
        "\x1b[G",
        "\x1b[H",
        "\x1b[`",
        "\x1b[a",
        "\x1b[d",
        "\x1b[e",
        "\x1b[f",
        "\x08",
        "\r",
        "\n",
        "\x0b",
        "\x0c",
        "\x1bD",
        "\x1bE",
        "\x1b[r",
        "\x1b[?6h",
        "\x1b[?6l",
        "\x1b[?69h\x1b[s",
    ] {
        assert!(!due(how), "{how:?}");
    }
    for how in ["\t", "\x1b[I", "\x1b[Z", "\x1b[2;2r", "\x1b[?69h\x1b[3;3s"] {
        assert!(due(how), "{how:?}");
    }
}

#[test]
fn a_backspace_goes_back_over_a_wrapped_row() {
    let mut term = Terminal::new(5, 3);
    term.feed(b"\x1b[?45hABCDEF\x08\x08X");
    assert_eq!(term.plain_string(), "ABCDX\nF");

    // Without the mode it stops in the first column.
    let mut term = Terminal::new(5, 3);
    term.feed(b"ABCDEF\x08\x08X");
    assert_eq!(term.plain_string(), "ABCDE\nX");
}
