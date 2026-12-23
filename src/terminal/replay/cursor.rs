/*
 * tako — Terminal emulator
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako
 * SPDX-License-Identifier: MIT
 */

use super::cells::Drawing;
use super::designator;
use super::pen::protect;
use super::style::sgr_into;
use crate::charset::Charset;
use crate::cursor_style::CursorShape;
use crate::grid::{Cell, CursorAt, Grid};
use crate::terminal::{ProtectedMode, SavedCursor, Terminal};

/// Has the destination save this cursor. Nothing is drawn yet on its screen,
/// so a wrap can be made due in any cell, whatever that cell shows later.
pub(super) fn save_cursor(grid: &Grid, saved: &SavedCursor, out: &mut Vec<u8>) {
    let row = saved.row.min(grid.rows().saturating_sub(1));
    let end_of_row = grid.cols().saturating_sub(1);
    let col = saved.col.min(end_of_row);
    // Margins are at least two columns apart: in the first one a wrap is due
    // after a back tab.
    let edge = if saved.pending_wrap {
        col.max(1).min(end_of_row)
    } else {
        col
    };
    let at_margin = saved.pending_wrap && edge != end_of_row;
    if at_margin {
        right_margin(edge, out);
    }
    // The origin is the corner in either mode.
    if saved.origin_mode {
        out.extend_from_slice(b"\x1b[?6h");
    }
    go_to(row, edge, out);
    if saved.pending_wrap {
        out.push(b' ');
    }
    if edge != col {
        out.extend_from_slice(b"\x1b[Z");
    }
    let (underline, its_color) = (saved.underline_style, saved.underline_color);
    sgr_into(out, (saved.fg, saved.bg, saved.attrs, underline, its_color));
    for (slot, charset) in [(b'(', saved.g0), (b')', saved.g1)] {
        if charset != Charset::Ascii {
            out.extend_from_slice(&[0x1b, slot, designator(charset)]);
        }
    }
    if saved.shift_out {
        out.push(0x0e);
    }
    if saved.protected_mode != ProtectedMode::Off {
        out.extend_from_slice(protect(saved.protected_mode));
    }
    out.extend_from_slice(b"\x1b7");
    default_pen(saved, out);
    if saved.pending_wrap {
        out.extend_from_slice(b"\x1b[2K");
    }
    if saved.origin_mode {
        out.extend_from_slice(b"\x1b[?6l");
    }
    if at_margin {
        out.extend_from_slice(b"\x1b[?69l");
    }
    out.extend_from_slice(b"\x1b[H");
}

/// After a save or a restore of this cursor: cells hold translated glyphs, and
/// the next thing to draw is one of them.
pub(super) fn default_pen(saved: &SavedCursor, out: &mut Vec<u8>) {
    out.extend_from_slice(b"\x1b[0m");
    if saved.shift_out {
        out.push(0x0f);
    }
    for (slot, charset) in [(b'(', saved.g0), (b')', saved.g1)] {
        if charset != Charset::Ascii {
            out.extend_from_slice(&[0x1b, slot, designator(Charset::Ascii)]);
        }
    }
    if saved.protected_mode != ProtectedMode::Off {
        out.extend_from_slice(protect(ProtectedMode::Off));
    }
}

/// A margin at this column, for a wrap that is due in it.
fn right_margin(col: usize, out: &mut Vec<u8>) {
    out.extend_from_slice(format!("\x1b[?69h\x1b[1;{}s", col + 1).as_bytes());
}

fn go_to(row: usize, col: usize, out: &mut Vec<u8>) {
    out.extend_from_slice(format!("\x1b[{};{}H", row + 1, col + 1).as_bytes());
}

/// The character in this cell, with its first and its last column.
fn character_at(grid: &Grid, row: usize, col: usize) -> Option<(usize, usize, &Cell)> {
    let is_second = |col| grid.get(row, col).is_some_and(|c| c.is_wide_spacer);
    let first = if is_second(col) {
        col.saturating_sub(1)
    } else {
        col
    };
    let last = first + usize::from(is_second(first + 1));
    let cell = grid.get(row, first).filter(|c| !c.is_wide_spacer)?;
    Some((first, last, cell))
}

impl Terminal {
    /// The scroll region, and the cursor with all that belongs to it and to the
    /// next characters. The screen is drawn, and its saved cursor is saved.
    pub(super) fn write_cursor(&self, drawing: &mut Drawing) {
        let out = &mut drawing.out;
        let rows = self.active_grid().rows();
        if self.scroll_top != 0 || self.scroll_bottom + 1 != rows {
            out.extend_from_slice(
                format!("\x1b[{};{}r", self.scroll_top + 1, self.scroll_bottom + 1).as_bytes(),
            );
        }
        if self.modes.left_right_margin_mode && !self.h_margins_full() {
            out.extend_from_slice(
                format!("\x1b[{};{}s", self.scroll_left + 1, self.scroll_right + 1).as_bytes(),
            );
        }
        self.place_cursor(drawing);
        let out = &mut drawing.out;
        if !self.modes.autowrap {
            out.extend_from_slice(b"\x1b[?7l");
        }
        let c = &self.cursor;
        let (underline, its_color) = (c.underline_style, c.underline_color);
        sgr_into(out, (c.fg, c.bg, c.attrs, underline, its_color));
        if self.cursor_style_overridden {
            let base = match self.cursor_style.shape {
                CursorShape::Block => 1,
                CursorShape::Underline => 3,
                CursorShape::Bar => 5,
            };
            out.extend_from_slice(
                format!("\x1b[{} q", base + u8::from(!self.cursor_style.blinking)).as_bytes(),
            );
        }
        if !self.cursor_visible {
            out.extend_from_slice(b"\x1b[?25l");
        }
        drawing.last_link(self.current_hyperlink);
        if self.protected_mode != ProtectedMode::Off {
            drawing.out.extend_from_slice(protect(self.protected_mode));
        }
        if self.modes.insert {
            drawing.out.extend_from_slice(b"\x1b[4h");
        }
    }

    /// Moves the cursor to its place in the origin mode it has. Nothing that
    /// moves it may follow: a wrap can be due there.
    fn place_cursor(&self, drawing: &mut Drawing) {
        let out = &mut drawing.out;
        let grid = self.active_grid();
        let end_of_row = grid.cols().saturating_sub(1);
        let (left, right) = self.h_margins();
        let at = grid.cursor_on_screen(self.cursor_at());
        // If lines do not wrap, the next character goes where the cursor is.
        // A due wrap can be in any cell: a back tab takes it along, and so
        // does the end of a program on the other screen.
        let wraps = self.modes.autowrap;
        let CursorAt { row, col, wrap_due } = if wraps { grid.cursor_in_text(at) } else { at };
        // CUP counts from the margins in origin mode, and stays in them.
        let origin_mode = self.modes.origin_mode;
        let region = self.scroll_top..=self.scroll_bottom;
        let in_reach =
            |col| !origin_mode || (region.contains(&row) && (left..=right).contains(&col));
        let edge = |first| if first > right { end_of_row } else { right };
        // One that is narrow by now needed more room when it was printed, and
        // would take it again.
        let has_room = |cell| end_of_row == 0 || !grid.is_narrowed(cell);
        let margins = self.modes.left_right_margin_mode;
        // Behind this character. To print it again makes the wrap due if it
        // ends at the edge.
        let character = wrap_due
            .then(|| character_at(grid, row, col))
            .flatten()
            .filter(|&(first, last, cell)| {
                let ends_here = last == col && has_room(cell) && !cell.is_wide_spacer_head;
                let is_at_edge = last == edge(first) || (!margins && last > 0);
                in_reach(first) && (wraps || (ends_here && is_at_edge))
            });
        let is_exact = match character {
            Some((first, last, cell)) => {
                last == edge(first) && last == col && cell.char != '\0' && has_room(cell)
            }
            None => !self.pending_wrap && in_reach(col),
        };
        if !is_exact {
            // The wrap is due at another margin or where no character ends, or
            // the cursor is out of reach. A program gets there by restoring it,
            // and so can the destination.
            let same = |saved: &&SavedCursor| {
                saved.at() == self.cursor_at() && saved.origin_mode == origin_mode
            };
            if let Some(saved) = self.cursor.saved.as_ref().filter(same) {
                out.extend_from_slice(b"\x1b8");
                default_pen(saved, out);
                return;
            }
        }
        // The cell that a narrowed one has left empty, if nothing has changed
        // it since: to print that one again changes nothing in it either.
        let is_left_empty = |col: usize, narrowed: &Cell| {
            let left_empty = Cell {
                char: '\0',
                grapheme: 0,
                ..*narrowed
            };
            grid.get(row, col) == Some(&left_empty)
        };
        // REP repeats the last character. A program does that behind it, so
        // there it has to be the last one again.
        let repeated = col
            .checked_sub(1)
            .and_then(|before| character_at(grid, row, before))
            .filter(|&(first, last, cell)| {
                Some(cell.char) == self.last_printed_char
                    && in_reach(first)
                    && last + 1 == col
                    && last < edge(first)
                    && (has_room(cell) || is_left_empty(col, cell))
            });
        // The margin can be gone since, and is there again for a moment. It
        // is never in the first column.
        let (at, again, margin) = match character {
            Some((_, last, cell)) if !has_room(cell) => (end_of_row.min(last + 1), None, None),
            Some((first, last, cell)) if last == edge(first) => (first, Some(cell), None),
            Some((first, last, cell)) if !margins && last > 0 => (first, Some(cell), Some(last)),
            Some((_, last, _)) => (end_of_row.min(last + 1), None, None),
            None => match repeated {
                Some((first, _, cell)) => (first, Some(cell), None),
                None => (col, None, None),
            },
        };
        if let Some(last) = margin {
            right_margin(last, out);
        }
        if origin_mode {
            out.extend_from_slice(b"\x1b[?6h");
            let top = self.scroll_top;
            go_to(row.saturating_sub(top), at.saturating_sub(left), out);
        } else {
            go_to(row, at, out);
        }
        if let Some(cell) = again {
            drawing.pen(cell);
            let before = at
                .checked_sub(1)
                .and_then(|col| character_at(grid, row, col));
            drawing.character(grid, cell, before.map(|(.., cell)| cell));
        }
        if margin.is_some() {
            drawing.out.extend_from_slice(b"\x1b[?69l");
        }
    }
}
