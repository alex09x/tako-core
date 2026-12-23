/*
 * tako — Terminal emulator
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako
 * SPDX-License-Identifier: MIT
 */

//! Rows of cells as text. Every character takes the cells it has here.

use super::pen::Marks;
use super::style::{is_blank, sgr_into, style_of};
use crate::grid::{Cell, Color, Grid, continues_cluster, unicode_cluster_is_wide};
use crate::terminal::Terminal;
use std::ops::Range;

/// The character a cell shows.
fn shown(cell: &Cell) -> char {
    if cell.char == '\0' { ' ' } else { cell.char }
}

/// The character that covers the end of these cells.
fn last_character(cells: &[Cell]) -> Option<&Cell> {
    cells.iter().rev().find(|cell| !cell.is_wide_spacer)
}

/// Where the destination is in a line.
#[derive(Default)]
struct Place<'a> {
    col: usize,
    /// The character before the next one.
    before: Option<&'a Cell>,
    /// The row, if a blank is still in place of its last character.
    unfinished: Option<&'a [Cell]>,
}

/// What is written so far, and how the destination takes the next character.
pub(super) struct Drawing<'t> {
    pub(super) out: Vec<u8>,
    /// Mode 2027 there: characters join by the rules of Unicode. It is not
    /// known at first, since every host has its own default.
    clusters: Option<bool>,
    pub(super) marks: Marks<'t>,
}

impl<'t> Drawing<'t> {
    /// For a destination that has just begun.
    pub(super) fn new(term: &'t Terminal, out: Vec<u8>) -> Self {
        Self {
            out,
            clusters: None,
            marks: Marks::new(term),
        }
    }

    pub(super) fn set_clusters(&mut self, on: bool) {
        if self.clusters != Some(on) {
            self.clusters = Some(on);
            let mode = if on { b"\x1b[?2027h" } else { b"\x1b[?2027l" };
            self.out.extend_from_slice(mode);
        }
    }

    /// One character with all that was joined to it, as wide as it is here:
    /// mode 2027 can have changed since it was printed. `before` is the one
    /// before it, which it must not join.
    #[inline]
    pub(super) fn character(&mut self, grid: &Grid, cell: &Cell, before: Option<&Cell>) {
        let base = shown(cell);
        if base.is_ascii() && cell.grapheme == 0 {
            // The printer joins it to nothing.
            self.out.push(base as u8);
        } else {
            self.cluster(grid, cell, before);
        }
    }

    fn cluster(&mut self, grid: &Grid, cell: &Cell, before: Option<&Cell>) {
        let (base, extra) = (shown(cell), grid.grapheme(cell));
        let joins = |it: &Cell| continues_cluster(shown(it), grid.grapheme(it), base);
        if self.clusters != Some(false) && before.is_some_and(joins) {
            self.set_clusters(false);
        }
        self.push(base.encode_utf8(&mut [0; 4]));
        if extra.is_empty() {
            return;
        }
        // The mode joins the start of it and sets the width. The rest came
        // while it was off: marks without a width, which change nothing then.
        let wide = grid.cell_is_wide(cell);
        let ends = extra.char_indices().rev().map(|(at, _)| at);
        let mut ends = std::iter::once(extra.len()).chain(ends);
        let end = ends.find(|&end| unicode_cluster_is_wide(base, &extra[..end]) == wide);
        let (start, rest) = extra.split_at(end.unwrap_or(extra.len()));
        for (part, on) in [(start, true), (rest, false)] {
            if !part.is_empty() {
                self.set_clusters(on);
                self.push(part);
            }
        }
    }

    fn push(&mut self, text: &str) {
        self.out.extend_from_slice(text.as_bytes());
    }

    /// One row of cells as styled text. If the line `goes_on`, the blanks at
    /// the end are written too (a soft-wrapped row needs its full width). A
    /// row that `continues` the one before it is never empty: the destination
    /// leaves that one only with the next character.
    /// `grid` is the screen the cells belong to (it holds their graphemes).
    fn row<'a>(
        &mut self,
        grid: &Grid,
        cells: &'a [Cell],
        continues: bool,
        goes_on: bool,
        place: &mut Place<'a>,
    ) {
        let end = if goes_on {
            cells.len()
        } else {
            cells
                .iter()
                .rposition(|c| !is_blank(c) && !c.is_wide_spacer)
                .map_or(usize::from(continues).min(cells.len()), |i| i + 1)
        };
        // Without its second cell in a row of one.
        let lone = matches!(cells, [wide] if grid.cell_is_wide(wide));
        let (cols, mut at, mut before) = (grid.cols(), place.col, place.before);
        let (mut last, mut narrowed, mut has_room) = (None, false, true);
        for (index, cell) in cells[..end].iter().enumerate() {
            if cell.is_wide_spacer {
                at += 1;
                continue;
            }
            narrowed = grid.is_narrowed(cell);
            let mut leaves_color = false;
            if at + 1 >= cols {
                // In a row of another width it begins the next one there.
                let at_edge = cols > 1 && [at + 1, index + 1, cells.len()] == [cols; 3];
                has_room = !(narrowed && at_edge);
                let second = cells.get(index + 1).is_some_and(|c| c.is_wide_spacer);
                let width = 1 + usize::from(second || lone || (narrowed && has_room));
                if at + width > cols {
                    // If the screen has to scroll for the new row, all of it
                    // gets the background of its first character.
                    leaves_color = cell.bg != Color::Default && width < cols;
                    at = 0;
                }
            }
            at += 1;
            let style = style_of(cell);
            if last != Some(style) {
                sgr_into(&mut self.out, style);
                last = Some(style);
            }
            self.mark(cell.hyperlink, cell.protected);
            if has_room {
                self.character(grid, cell, before);
            } else {
                self.out.push(b' ');
            }
            before = Some(cell);
            if leaves_color {
                self.push("\x1b[0m\x1b[K");
                last = None;
            }
            if index == 0
                && let Some(above) = place.unfinished
            {
                self.push("\x1b[A");
                self.move_to_edge(grid, above);
                self.push("\x1b[B\r");
                self.pen(cell);
                self.character(grid, cell, None);
                last = Some(style);
            }
        }
        if last.is_some() {
            self.push("\x1b[0m");
        }
        if !goes_on && narrowed && at < cols {
            // Its second cell is free again, but has its colours.
            self.push("\x1b[K");
        }
        *place = Place {
            col: at + usize::from(lone),
            before,
            unfinished: (!has_room).then_some(cells),
        };
    }

    /// The last character of a row, which is narrow but was wide when it was
    /// printed: it has no room there. So it is printed before its place, with
    /// all like it in front of it, and moved by the character before them.
    fn move_to_edge(&mut self, grid: &Grid, cells: &[Cell]) {
        let narrowed = cells.iter().rev().take_while(|c| grid.is_narrowed(c));
        let count = narrowed.count();
        let (rest, narrowed) = cells.split_at(cells.len() - count);
        let Some(first) = last_character(rest) else {
            return;
        };
        let width = 1 + usize::from(rest.last().is_some_and(|c| c.is_wide_spacer));
        let start = rest.len() - width;
        self.push(&format!("\x1b[{}G", start + 1));
        let mut before = last_character(&rest[..start]);
        let first_before = before;
        for cell in narrowed {
            self.pen(cell);
            self.character(grid, cell, before);
            before = Some(cell);
        }
        self.push(&format!("\x1b[{count}D\x1b[{width}@"));
        self.pen(first);
        self.character(grid, first, first_before);
        self.push("\x1b[0m");
    }

    /// Rows of the history and the screen, counted from the oldest one, with
    /// a line break between those that do not wrap.
    fn rows(&mut self, grid: &Grid, rows: Range<usize>) {
        let mut place = Place::default();
        for index in rows.clone() {
            let continues = index > rows.start && grid.retained_row(index).1;
            if index > rows.start && !continues {
                self.push("\r\n");
                place = Place::default();
            }
            let (cells, goes_on) = grid.line_part(index);
            self.row(grid, cells, continues, goes_on, &mut place);
            // The next row begins only behind a full one, and in a window of
            // one row this one is out of reach by then.
            if !goes_on || index + 1 == rows.end {
                if let Some(cells) = place.unfinished.take() {
                    self.move_to_edge(grid, cells);
                }
            } else if grid.rows() == 1 {
                place.unfinished = None;
            }
        }
    }

    /// The live screen (wherever the viewport is scrolled).
    /// `cursor_row` is where that screen's cursor is: the rows down to it are
    /// written even when blank, so the cursor can be placed there. So is a
    /// blank row that continues a line.
    pub(super) fn screen(&mut self, grid: &Grid, cursor_row: usize) {
        let used = |&row: &usize| {
            grid.is_line_wrapped(row) || grid.row_cells(row).iter().any(|c| !is_blank(c))
        };
        let last = (0..grid.rows()).rev().find(used).unwrap_or(0);
        let last = last.max(cursor_row.min(grid.rows().saturating_sub(1)));
        let first = grid.scrollback_len();
        self.rows(grid, first..first + last + 1);
        self.mark(None, false);
    }

    /// A screen's history then its rows, as a fresh destination screen
    /// receives them: the newest history lines are scrolled off (a scroll
    /// keeps them in scrollback on every terminal, an erase only on some),
    /// then the rows are drawn from home.
    pub(super) fn screen_with_history(&mut self, grid: &Grid, cursor_row: usize) {
        let (history, rows) = (grid.scrollback_len(), grid.rows());
        if history > 0 {
            // Rows of the screen that continue the last history line are
            // written with it too: the destination knows them for one line
            // only if it has wrapped it. If the history keeps some of that
            // line at another width, it would wrap in other places.
            let mut line = (0..history).rev().map(|index| grid.retained_row(index));
            let same_width = loop {
                match line.next() {
                    Some((cells, _)) if cells.len() != grid.cols() => break false,
                    Some((_, true)) => {}
                    _ => break true,
                }
            };
            let continues = |&row: &usize| same_width && grid.is_line_wrapped(row);
            let joined = (0..rows).take_while(continues).count();
            self.rows(grid, 0..history + joined);
            self.push(&"\r\n".repeat(rows - joined));
            self.push("\x1b[H\x1b[0m");
        }
        self.screen(grid, cursor_row);
    }
}
