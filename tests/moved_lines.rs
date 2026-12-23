/*
 * tako — Terminal emulator
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako
 * SPDX-License-Identifier: MIT
 */

// A long line takes several rows. If rows are inserted, deleted or scrolled
// away in the middle of it, what is left of it are lines of their own: a copy
// must not join them with their new neighbours, and a wider window must not
// either. And a line that scrolls the screen while it is printed stays one.

use tako_core::grid::{Color, RowOwner};
use tako_core::terminal::Terminal;

/// Three lines of two rows each.
fn terminal() -> Terminal {
    let mut t = Terminal::new(5, 6);
    t.feed(b"aaaaabbb\r\ncccccddd\r\neeeeefff");
    t
}

#[test]
fn lines_end_where_rows_have_got_other_neighbours() {
    for (moves, lines) in [
        // Inserted in a line, before a line, and so that one moves to the
        // bottom as a whole.
        ("\x1b[4;1H\x1b[L", "aaaaabbb\nccccc\n\nddd\neeeee"),
        ("\x1b[3;1H\x1b[L", "aaaaabbb\n\ncccccddd\neeeee"),
        ("\x1b[3;1H\x1b[2L", "aaaaabbb\n\n\ncccccddd"),
        // Deleted: the first row of a line, and the second one.
        ("\x1b[3;1H\x1b[M", "aaaaabbb\nddd\neeeeefff"),
        ("\x1b[2;1H\x1b[M", "aaaaa\ncccccddd\neeeeefff"),
        // Scrolled in a region.
        ("\x1b[2;6r\x1b[T", "aaaaa\n\nbbb\ncccccddd\neeeee"),
        ("\x1b[2;6r\x1b[2;1H\x1bM", "aaaaa\n\nbbb\ncccccddd\neeeee"),
        ("\x1b[2;4r\x1b[2S", "aaaaa\nddd\n\n\neeeeefff"),
        // The row below the region.
        ("\x1b[3;5r\x1b[S", "aaaaabbb\nddd\neeeee\n\nfff"),
        ("\x1b[3;5r\x1b[T", "aaaaabbb\n\ncccccddd\nfff"),
        ("\x1b[3;5r\x1b[3;1H\x1b[L", "aaaaabbb\n\ncccccddd\nfff"),
        ("\x1b[3;5r\x1b[3;1H\x1b[M", "aaaaabbb\nddd\neeeee\n\nfff"),
        // Erased above the cursor, and in its row up to there.
        ("\x1b[4;2H\x1b[1J", "\n\n\n  d\neeeeefff"),
        ("\x1b[1;2H\x1b[1J", "  aaabbb\ncccccddd\neeeeefff"),
    ] {
        let mut t = terminal();
        t.feed(moves.as_bytes());
        assert_eq!(t.plain_string_unwrapped(), lines, "{moves:?}");
        t.resize(20, 6);
        assert_eq!(t.plain_string(), lines, "{moves:?}, in a wider window");
    }
}

/// The first rows of the screen go to the history, and the line goes on.
#[test]
fn a_line_goes_on_from_the_history() {
    let mut t = terminal();
    t.feed(b"\x1b[1;5r\x1b[S");
    assert_eq!(t.active_grid().scrollback_len(), 1);
    assert_eq!(t.buffer_text(), "aaaaabbb\ncccccddd\neeeee\n\nfff\n");
}

/// The rows of the screen that end with a cell that a wide character has left
/// empty, because it had no room there.
fn left_empty(t: &Terminal) -> Vec<usize> {
    let grid = t.active_grid();
    let last = grid.cols() - 1;
    let is_empty = |&row: &usize| grid.get(row, last).unwrap().is_wide_spacer_head;
    (0..grid.rows()).filter(is_empty).collect()
}

/// It is a blank like any other once that character has gone.
#[test]
fn an_empty_cell_is_a_blank_once_its_character_has_moved() {
    for (moves, rows) in [
        ("", &[1][..]),
        // Inserted between the two, and before both of them.
        ("\x1b[3;1H\x1b[L", &[]),
        ("\x1b[2;1H\x1b[L", &[2]),
        // The character falls off at the bottom.
        ("\x1b[1;1H\x1b[4L", &[]),
        ("\x1b[2;4r\x1b[2T", &[]),
        // The character is deleted, and the rows before the two.
        ("\x1b[3;1H\x1b[M", &[]),
        ("\x1b[1;1H\x1b[M", &[0]),
        // A region begins or ends between them.
        ("\x1b[3;5r\x1b[S", &[]),
        ("\x1b[3;5r\x1b[T", &[]),
        ("\x1b[1;2r\x1b[S", &[]),
        ("\x1b[1;2r\x1b[T", &[]),
        ("\x1b[2;5r\x1b[T", &[2]),
        // Only the end of the rows moves, and not the character.
        ("\x1b[?69h\x1b[3;5s\x1b[1;3H\x1b[L", &[]),
        ("\x1b[?69h\x1b[3;5s\x1b[1;3H\x1b[M", &[]),
        ("\x1b[?69h\x1b[3;5s\x1b[S", &[]),
        ("\x1b[?69h\x1b[3;5s\x1b[T", &[]),
    ] {
        let mut t = Terminal::new(5, 6);
        t.feed("\r\nabcd\u{4e16}\r\n\u{754c}".as_bytes());
        let cells = |t: &Terminal, row| t.active_grid().row_cells(row).to_vec();
        let before: Vec<_> = (0..6).map(|row| cells(&t, row)).collect();
        t.take_damage();
        t.feed(moves.as_bytes());
        assert_eq!(left_empty(&t), rows, "{moves:?}");
        // The host draws the rows that are not the same any more.
        for (row, before) in before.iter().enumerate() {
            let is_same = cells(&t, row) == *before;
            assert!(is_same || t.active_grid().is_dirty(row), "{moves:?} {row}");
        }
    }
}

/// Nothing is written to a row when it gets another neighbour. It still belongs
/// to the command that has printed it.
#[test]
fn a_command_keeps_the_rows_of_a_parted_line() {
    for (text, first, rest) in [
        ("abcdef", "abcde", "f"),
        ("abcd\u{4e16}", "abcd", "\u{4e16}"),
    ] {
        let both = format!("{first}\n{rest}");
        for (moves, rows, output) in [
            ("", &[0, 1][..], text),
            // A row between the two.
            ("\x1b[2;1H\x1b[L", &[0, 2], &both),
            ("\x1b[2;4r\x1b[T", &[0, 2], &both),
            // The second one is deleted, or its beginning is.
            ("\x1b[2;1H\x1b[M", &[0], first),
            ("\x1b[2;4r\x1b[S", &[0], first),
            ("\x1b[?69h\x1b[1;4s\x1b[2;1H\x1b[M", &[0], first),
        ] {
            let mut t = Terminal::new(5, 4);
            t.feed(format!("\x1b]133;C\x07{text}\x1b]133;D;0\x07{moves}").as_bytes());
            let (command, printed) = t.last_command(9, 99).unwrap();
            let owner = RowOwner::Command(command.id);
            let is_its = |&row: &usize| t.active_grid().row_owner(row) == owner;
            let its: Vec<usize> = (0..4).filter(is_its).collect();
            assert_eq!(
                (&its[..], printed.text.as_str()),
                (rows, output),
                "{moves:?}"
            );
        }
    }
}

/// The rows of a region move up for a character that has no room any more, and
/// the cell that it leaves empty goes with them.
#[test]
fn a_line_is_one_if_its_own_rows_scroll() {
    // The second one becomes wide with its last code point.
    for wide in ["\u{4e16}", "\u{263a}\u{fe0f}"] {
        for region in ["\x1b[2;4r", "\x1b[1;4r"] {
            // Also over a line that has gone on below the region.
            for line in ["", "\x1b[4;1Hvwxyz123"] {
                let mut t = Terminal::new(5, 6);
                t.feed(format!("{line}{region}\x1b[4;1Habcd{wide}x").as_bytes());
                assert_eq!(left_empty(&t), [2], "{wide:?} {region:?} {line:?}");
                let below = if line.is_empty() { "" } else { "\n123" };
                let lines = format!("\n\nabcd{wide}x{below}");
                assert_eq!(t.plain_string_unwrapped(), lines, "{region:?}");
            }
        }
        // The whole screen.
        let mut t = Terminal::new(5, 2);
        t.feed(format!("\r\nabcd{wide}x").as_bytes());
        assert_eq!(left_empty(&t), [0]);
    }
}

/// It belongs to the character, and an erase that spares one spares both.
#[test]
fn an_empty_cell_looks_like_its_character() {
    let mut t = Terminal::new(5, 2);
    t.feed("\x1b[44m\x1b[1\"q\x1b]8;;http://a\x07abcd\u{4e16}".as_bytes());
    let look = |row, col| {
        let cell = t.active_grid().get(row, col).unwrap();
        (cell.bg, cell.hyperlink, cell.protected)
    };
    assert_eq!(left_empty(&t), [0]);
    assert_eq!(look(0, 4), look(1, 0));
    assert_eq!(look(1, 0), (Color::Indexed(4), Some(1), true));
}

/// A character without room takes away the one that it goes over.
#[test]
fn no_half_of_a_wide_character_stays_behind() {
    let mut t = Terminal::new(5, 2);
    t.feed("abc\u{4e16}\x1b[1;5H\u{754c}".as_bytes());
    assert_eq!(t.plain_string_unwrapped(), "abc \u{754c}");
    assert_eq!(left_empty(&t), [0]);
}

/// The rest of the row is not a part of it.
#[test]
fn a_line_ends_at_a_right_margin() {
    let mut t = Terminal::new(10, 2);
    t.feed(b"\x1b[?69h\x1b[1;5s\x1b[Habcdefgh");
    assert_eq!(t.plain_string_unwrapped(), "abcde\nfgh");
}

/// Below a region there is no next row at the bottom of the screen. The rest
/// goes over the beginning of the same row, and that is still no other line.
#[test]
fn a_line_at_the_bottom_does_not_continue_the_one_above() {
    for (text, rows) in [
        ("above\r\nabcdefgh", "above\nfghde"),
        ("above\r\nabcd\u{4e16}", "above\n\u{4e16}cd"),
        // It has continued it until then.
        ("aboveabcdefgh", "above\nfghde"),
        ("abov\u{4e16}abcd", "abov\nd abc"),
    ] {
        let mut t = Terminal::new(5, 6);
        t.feed(format!("\x1b[1;3r\x1b[5;1H{text}").as_bytes());
        assert_eq!(t.plain_string_unwrapped(), format!("\n\n\n\n{rows}"));
        assert_eq!(left_empty(&t), [], "{text:?}");
    }
}
