/*
 * tako — Terminal emulator
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako
 * SPDX-License-Identifier: MIT
 */

//! `Terminal::replay_state`: the background of a line comes back in the cells
//! that had it, and in no others.

use tako_core::grid::{Cell, Color};
use tako_core::terminal::Terminal;

fn source(cols: usize, rows: usize, text: &str) -> Terminal {
    let mut t = Terminal::new(cols, rows);
    t.feed(text.as_bytes());
    t
}

fn replayed(src: &Terminal) -> Terminal {
    let grid = src.active_grid();
    let mut t = Terminal::new(grid.cols(), grid.rows());
    t.feed(&src.replay_state());
    t
}

/// The characters and backgrounds of the history, oldest row first, and of
/// the screen.
fn rows(t: &Terminal) -> Vec<Vec<(char, Color)>> {
    let grid = t.active_grid();
    let history = (0..grid.scrollback_len()).rev();
    let history = history.map(|back| grid.scrollback_line(back).unwrap());
    let screen = (0..grid.rows()).map(|row| grid.row_cells(row));
    let look = |c: &Cell| (if c.char == '\0' { ' ' } else { c.char }, c.bg);
    let looks = |cells: &[Cell]| cells.iter().map(look).collect();
    history.chain(screen).map(looks).collect()
}

/// A line that goes on in the next row can begin there with a background. It
/// ends where the text ends, also when the screen has to scroll for the row.
#[test]
fn it_ends_with_its_text() {
    let red = "\x1b[41m";
    for (cols, line) in [
        (10, format!("012345678{red}9ab")),
        (10, format!("0123456789{red}ab\x1b[m c")),
        (10, format!("0123456789{red}a")),
        (10, format!("{red}012345678\u{4e16}ab")),
        (
            10,
            format!("{red}\u{4e16}\u{4e16}\u{4e16}\u{4e16}\u{4e16}ab"),
        ),
        (10, format!("a\r\n{red}0123456789")),
        (10, format!("{red}0123456789abcdefghijk")),
        (2, format!("{red}\u{4e16}\u{4e16}\u{4e16}")),
        (1, format!("{red}012")),
    ] {
        let mut src = source(cols, 9, &line);
        src.feed(b"\x1b[m\r\nend\r\n\r\n");
        assert_eq!(rows(&replayed(&src)), rows(&src), "{line:?}");
        // The same with rows of it in the history, some and then all.
        for height in (1..9).rev() {
            src.resize(cols, height);
            assert_eq!(rows(&replayed(&src)), rows(&src), "{line:?} {height}");
        }
    }
}

/// The history can have that line at another width, even of a single cell.
#[test]
fn it_ends_with_its_text_at_any_width() {
    let red = |t: &Terminal| -> usize {
        let count =
            |row: &Vec<(char, Color)>| row.iter().filter(|c| c.1 == Color::Indexed(1)).count();
        rows(t).iter().map(count).sum()
    };
    for cols in 1..9 {
        let text = "\u{4e16}\x1b[41mabcdefgh\x1b[m\r\nend";
        let mut src = source(cols, 14, text);
        src.resize(cols, 1);
        src.feed(b"\x1b[H");
        for new in 2..13 {
            src.resize(new, 1);
            assert_eq!(red(&src), 8, "{cols}");
            assert_eq!(red(&replayed(&src)), 8, "{cols} -> {new}");
        }
    }
}
