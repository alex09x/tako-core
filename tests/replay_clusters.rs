/*
 * tako — Terminal emulator
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako
 * SPDX-License-Identifier: MIT
 */

//! How many cells a character takes depends on what was joined to it, and on
//! mode 2027 at the time. `Terminal::replay_state` prints each one again, and
//! it has to take the cells it has.

use tako_core::grid::{Cell, Color, Grid};
use tako_core::terminal::{GraphemeWidthMethod, Terminal};

/// A watch is wide, until U+FE0E makes it narrow. It had no room in the last
/// column.
const WATCH: &str = "\u{231A}\u{FE0E}";
/// Narrow, until U+FE0F makes it wide.
const HEART: &str = "\u{2764}\u{FE0F}";
const FLAG: &str = "\u{1F1FA}\u{1F1F8}";
const FAMILY: &str = "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}";
const THUMB: &str = "\u{1F44D}\u{1F3FD}";

fn terminal(cols: usize, input: &str) -> Terminal {
    let mut t = Terminal::new(cols, 5);
    t.feed(input.as_bytes());
    t
}

/// A row, a character per cell: `<` is the second one of a wide character, `#`
/// one that it left empty at the edge, `_` a blank with a background.
fn text(grid: &Grid, cells: &[Cell]) -> String {
    let mut row = String::new();
    for cell in cells {
        match cell.char {
            _ if cell.is_wide_spacer => row.push('<'),
            _ if cell.is_wide_spacer_head => row.push('#'),
            '\0' | ' ' if cell.grapheme == 0 && cell.bg != Color::Default => row.push('_'),
            _ => grid.push_cell_text(&mut row, cell),
        }
    }
    row.truncate(row.trim_end().len());
    row
}

/// The rows of the screen. One that goes on in the next one ends with `+`.
fn rows(t: &Terminal) -> Vec<String> {
    let grid = t.active_grid();
    let row = |index| {
        let goes_on = index + 1 < grid.rows() && grid.is_line_wrapped(index + 1);
        text(grid, grid.row_cells(index)) + if goes_on { "+" } else { "" }
    };
    (0..grid.rows()).map(row).collect()
}

/// The rows of the history, the oldest one first.
fn history(t: &Terminal) -> Vec<String> {
    let grid = t.active_grid();
    let row = |back| text(grid, grid.scrollback_line(back).unwrap());
    (0..grid.scrollback_len()).rev().map(row).collect()
}

fn replayed(t: &Terminal) -> Terminal {
    let grid = t.active_grid();
    let mut next = Terminal::new(grid.cols(), grid.rows());
    next.feed(&t.replay_state());
    next
}

/// The text and the colours of every cell.
fn cells(t: &Terminal) -> Vec<(String, Color, Color)> {
    let grid = t.active_grid();
    let cells = (0..grid.rows()).flat_map(|row| grid.row_cells(row));
    let cells = cells.filter(|cell| !cell.is_wide_spacer && !cell.is_wide_spacer_head);
    let look = |cell: &Cell| {
        let mut text = String::new();
        grid.push_cell_text(&mut text, cell);
        (text, cell.fg, cell.bg)
    };
    cells.map(look).collect()
}

/// The first rows of a restored screen. All of it is as it was, also after
/// more text and a wider window.
fn restored(name: &str, mut t: Terminal) -> [String; 2] {
    let cols = t.active_grid().cols();
    let mut next = replayed(&t);
    let first = rows(&next)[..2].to_vec();
    for more in ["", "z", HEART, "wide", "\u{1F1F8}\u{1F3FD}"] {
        for t in [&mut t, &mut next] {
            match more {
                "wide" => t.resize(cols + 7, 5),
                _ => t.feed(more.as_bytes()),
            }
        }
        assert_eq!(rows(&next), rows(&t), "{name}, {more:?}");
        assert_eq!(cells(&next), cells(&t), "{name}, {more:?}");
        assert_eq!(next.cursor(), t.cursor(), "{name}, {more:?}");
        assert_eq!(next.pending_wrap(), t.pending_wrap(), "{name}, {more:?}");
    }
    first.try_into().unwrap()
}

/// In the last column a row was cut there, or something has pushed it.
#[test]
fn a_character_that_became_narrow_stays_in_the_last_column() {
    for (text, first) in [
        ("01234567", format!("01234567X{WATCH}")),
        (
            &format!("012345{WATCH}"),
            format!("012345{WATCH}X{WATCH}{WATCH}"),
        ),
        ("012345\u{4e16}", format!("012345\u{4e16}<{WATCH}")),
        ("\x1b[41m01234567", format!("01234567X{WATCH}")),
    ] {
        let mut t = Terminal::new(12, 5);
        let x = if text.ends_with('\u{4e16}') { "" } else { "X" };
        let after = format!("\x1b[32m{x}\x1b[34m{WATCH}{WATCH}\x1b[m\r\nnext\x1b[?7l");
        t.feed(format!("{text}{after}").as_bytes());
        let cut = if x.is_empty() { 9 } else { 10 };
        t.resize(cut, 5);
        assert_eq!(rows(&t)[0], first, "{text:?}");
        assert_eq!(restored(text, t), [first, "next".into()]);
    }
    // Three of them.
    let mut t = terminal(
        12,
        &format!("01234\u{4e16}{WATCH}{WATCH}{WATCH}8\r\nnext\x1b[?7l"),
    );
    t.resize(10, 5);
    let first = format!("01234\u{4e16}<{WATCH}{WATCH}{WATCH}");
    assert_eq!(restored("three", t), [first, "next".into()]);
    // In a window of one column.
    for (after, next) in [("", ""), ("\r\nb", "b"), ("b", "b")] {
        let t = terminal(1, &format!("{WATCH}{after}"));
        let wraps = if after == "b" { "+" } else { "" };
        let first = format!("{WATCH}{wraps}");
        assert_eq!(restored("one column", t), [first, next.into()]);
    }
}

/// The one before it is printed again then, and none of them joins another.
#[test]
fn nothing_joins_on_the_way_there() {
    let (half, other) = ("\u{1F1FA}", "\u{1F1F8}");
    let woman = "\u{1F469}\u{200D}";
    for (text, first) in [
        (
            format!("0123456\x1b[9G{other}\x1b[8G{half}\x1b[10G{WATCH}"),
            format!("0123456{half}{other}{WATCH}"),
        ),
        (
            format!("012345{woman}X{WATCH}"),
            format!("012345{woman}<X{WATCH}"),
        ),
        (
            format!("01234567{WATCH}\x1b[9G\x1b[2@{WATCH}\u{200D}\x1b[10G\x1b[P"),
            format!("01234567{WATCH}\u{200D}{WATCH}"),
        ),
    ] {
        let mut t = terminal(12, &format!("{text}\r\nnext\x1b[?7l"));
        t.resize(10, 5);
        assert_eq!(restored(&text, t), [first, "next".into()]);
    }
}

/// The next row begins only behind a full one. The character is moved to its
/// place then.
#[test]
fn so_it_does_in_a_line_that_goes_on() {
    let push = format!("\x1b[1;8H{WATCH}\x1b[1;8H\x1b[2@");
    let first = format!("0123456  {WATCH}");
    for (after, next) in [
        ("abc", "abc"),
        ("\x1b[31m\u{4e16}b\x1b[m", "\u{4e16}<b"),
        ("\x1b[41m \x1b[m", "_"),
    ] {
        let t = terminal(10, &format!("0123456789{after}{push}"));
        assert_eq!(rows(&t)[..2], [first.clone() + "+", next.into()]);
        assert_eq!(restored(after, t), [first.clone() + "+", next.into()]);
    }
    // In the history as well.
    let t = terminal(10, &format!("0123456789abc{push}\x1b[5H\r\n\r\n"));
    assert_eq!(history(&t), [&first, "abc"]);
    assert_eq!(history(&replayed(&t)), history(&t));
    // The rows below it have no colour of it.
    let blue = format!("0123456789\x1b[44m{push}\x1b[m\x1b[2;1H\x1b[K\x1b[5H\r\n");
    let mut t = terminal(10, &blue);
    let mut next = replayed(&t);
    for t in [&mut t, &mut next] {
        t.resize(10, 6);
    }
    assert_eq!((rows(&next), cells(&next)), (rows(&t), cells(&t)));
    // The line goes on on the screen, and has begun in a wider window.
    let mut t = Terminal::new(20, 3);
    t.feed("0123456789".repeat(8).as_bytes());
    t.feed(b"\x1b[H");
    t.resize(10, 3);
    t.feed(format!("{push}\x1b[3H\n").as_bytes());
    assert_eq!(history(&t)[0], "0123456789".repeat(2));
    assert_eq!(history(&t).last(), Some(&first));
    assert_eq!(history(&replayed(&t)).last(), Some(&first));
    assert_eq!(rows(&replayed(&t)), rows(&t));
}

/// The history can have the line at another width. It begins the next row
/// there, as if it had been printed in this window.
#[test]
fn it_has_no_room_in_a_line_from_a_wider_window() {
    let mut t = Terminal::new(20, 3);
    let line = format!("012345678\x1b[41m{WATCH}\x1b[mab");
    t.feed(format!("1\r\n2\r\n3\r\n{line}\r\n4\r\n5\r\n6\x1b[H").as_bytes());
    t.resize(10, 3);
    assert_eq!(history(&t)[3], format!("012345678{WATCH}ab"));
    let mut next = replayed(&t);
    let watch = format!("{WATCH}ab");
    assert_eq!(history(&next)[3..], ["012345678#", &watch]);
    next.feed(b"\x1b[3H");
    next.resize(10, 8);
    assert_eq!(rows(&next)[4], watch);
    let colours = cells(&next).into_iter().filter(|c| c.2 != Color::Default);
    assert_eq!(colours.map(|c| c.0).collect::<String>(), WATCH);
}

/// Nothing can print it there: no character before it could move it, or the
/// row has left the window. A blank keeps the rows in their places.
#[test]
fn a_blank_takes_its_place_at_least() {
    let mut t = terminal(12, &format!("{}\r\nnext\x1b[?7l", WATCH.repeat(6)));
    t.resize(4, 5);
    assert_eq!(rows(&t)[..2], [WATCH.repeat(4), "next".into()]);
    let next = replayed(&t);
    assert_eq!(rows(&next)[..2], [WATCH.repeat(3), "next".into()]);
    // The row has left a window of one row.
    let push = format!("\x1b[1;8H{WATCH}\x1b[1;8H\x1b[2@");
    let mut t = terminal(10, &format!("0123456789abc{push}\x1b[2H"));
    t.resize(10, 1);
    assert_eq!(history(&t), [format!("0123456  {WATCH}")]);
    let next = replayed(&t);
    assert_eq!(
        (history(&next), rows(&next)),
        (vec!["0123456".into()], rows(&t))
    );
}

/// A program can turn the mode off, or on, after it has printed something.
#[test]
fn a_character_is_as_wide_as_it_was_printed() {
    let text = format!("{FAMILY}x{FLAG}y{HEART}{THUMB}z{WATCH}e\u{0301}q\u{0323}");
    let joined = format!("{FAMILY}<x{FLAG}<y{HEART}<{THUMB}<z{WATCH}\u{e9}q\u{0323}");
    let apart = format!(
        "\u{1F468}\u{200D}<\u{1F469}\u{200D}<\u{1F467}<x\u{1F1FA}\u{1F1F8}y{HEART}\u{1F44D}<\u{1F3FD}<z{WATCH}<\u{e9}q\u{0323}"
    );
    for (on, printed) in [("h", &joined), ("l", &apart)] {
        for then in ["h", "l"] {
            let t = terminal(
                30,
                &format!("\x1b[?2027{on}{text}\r\n{text}\x1b[?2027{then}"),
            );
            let name = format!("{on} {then}");
            assert_eq!(rows(&t)[..2], [printed.as_str(); 2], "{name}");
            assert_eq!(restored(&name, t)[..], [printed.as_str(); 2]);
        }
    }
    // Both in one character: the second selector changed nothing any more.
    for (input, first) in [
        (
            format!("{HEART}\u{200D}\x1b[?2027l\u{FE0E}x\x1b[?2027h"),
            format!("{HEART}\u{200D}\u{FE0E}<x"),
        ),
        (
            format!("{WATCH}\x1b[?2027l\u{FE0F}x"),
            format!("{WATCH}\u{FE0F}x"),
        ),
    ] {
        assert_eq!(restored(&input, terminal(30, &input)), [&first, ""]);
    }
    // If it was wide there, it would go to the next row.
    let narrow = format!("012345678{HEART}");
    let t = terminal(10, &format!("\x1b[?2027l{narrow}\r\nnext\x1b[?2027h"));
    assert_eq!(restored("narrow", t), [&narrow, "next"]);
}

/// It is set once, and changed only where it must be.
#[test]
fn the_mode_is_changed_for_a_character() {
    let text = format!("{FAMILY}{FLAG}{HEART}{THUMB}{WATCH}\u{4e16}q\u{0323}");
    let count = |t: &Terminal| {
        let bytes = String::from_utf8(t.replay_state()).unwrap();
        bytes.matches("\x1b[?2027").count()
    };
    for text in ["", "abc", &text] {
        assert_eq!(count(&terminal(30, text)), 1);
    }
    // For the skin tone, and the family after it.
    let apart = format!("\x1b[3G\u{1F3FD}\x1b[1G\u{1F44D}\x1b[5G{FAMILY}");
    let t = terminal(30, &apart);
    assert_eq!(count(&t), 2);
    let first = format!("\u{1F44D}<\u{1F3FD}<{FAMILY}<");
    assert_eq!(restored("apart", t), [first, String::new()]);
}

/// The two terminals can have different settings for it.
#[test]
fn the_other_host_has_another_default() {
    use GraphemeWidthMethod::{Legacy, Unicode};
    let text = format!("{HEART}x{FLAG}{WATCH}x");
    for (from, to) in [(Unicode, Legacy), (Legacy, Unicode), (Legacy, Legacy)] {
        for begin in ["", "abc", &text, &format!("\x1b[?2027h{text}")] {
            let [mut t, mut next] = [from, to].map(|method| {
                let mut t = Terminal::new(30, 5);
                t.set_grapheme_width_method(method);
                t
            });
            t.feed(begin.as_bytes());
            next.feed(&t.replay_state());
            // What comes next is printed alike as well.
            for more in ["", &text] {
                let state = |t: &mut Terminal| {
                    t.feed(format!("{more}\x1b[?2027$p").as_bytes());
                    (rows(t), cells(t), t.cursor(), t.take_output())
                };
                let (is, should) = (state(&mut next), state(&mut t));
                assert_eq!(is, should, "{from:?} to {to:?}: {begin:?} {more:?}");
            }
        }
    }
}

/// Halves of a flag, or a hand and a skin tone, that never met.
#[test]
fn neighbours_stay_apart() {
    let t = terminal(
        10,
        "\x1b[3G\u{1F1F8}\x1b[2G\u{1F1FA}\x1b[6G\u{1F3FD}\x1b[4G\u{1F44D}\x1b[9G\u{1F3FD}",
    );
    let first = " \u{1F1FA}\u{1F1F8}\u{1F44D}<\u{1F3FD}< \u{1F3FD}<";
    assert_eq!(restored("in a row", t), [first, ""]);
    // Around the edge, and in the history.
    let halves = "0123456789\u{1F1F8}\x1b[1;10H\u{1F1FA}\x1b[3;1Hnext";
    let t = terminal(10, halves);
    let edge = ["012345678\u{1F1FA}+", "\u{1F1F8}"];
    assert_eq!(restored("around the edge", t), edge);
    let mut t = terminal(10, &format!("{halves}\x1b[5;1H\r\n\r\n\r\n"));
    let mut next = replayed(&t);
    for t in [&mut t, &mut next] {
        assert_eq!(t.active_grid().scrollback_len(), 3);
        t.resize(10, 8);
    }
    assert_eq!(rows(&next), rows(&t));
    assert_eq!(rows(&next)[..2], edge);
}

/// The cell it gave back has no colours of it, unless it had them before.
#[test]
fn a_character_that_became_narrow_colours_one_cell() {
    for (after, first) in [
        ("\x1b[m\x1b[K", WATCH.to_owned()),
        ("", format!("{WATCH}_")),
        ("\x1b[m x", format!("{WATCH} x")),
    ] {
        let t = terminal(10, &format!("\x1b[41m{WATCH}{after}\r\nnext"));
        assert_eq!(restored(after, t), [first, "next".into()]);
    }
}
