/*
 * tako — Terminal emulator
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako
 * SPDX-License-Identifier: MIT
 */

use super::style::{is_blank, sgr_into};
use super::{designator, pending_wrap_cell, reprint_cell};
use crate::grid::{CursorAt, Grid};
use crate::terminal::{SavedCursor, Terminal};

impl Terminal {
    /// While a full-screen program runs, the shell's screen behind it: its
    /// history and rows, then the cursor and pen saved on entering the
    /// alternate screen, so leaving it later (1049l) lands where it would
    /// have. Entering with 1049h saves exactly that cursor again.
    pub(super) fn write_primary_behind_alternate(&self, out: &mut Vec<u8>) {
        if let Some(saved) = &self.saved_behind {
            Self::screen_with_history(&self.primary, saved.row, out);
            save_cursor(&self.primary, saved, b"\x1b[?1049h", out);
        } else {
            // Entered without saving a cursor (47 or 1047): the shell
            // screen comes back, but nothing is saved for leaving.
            Self::screen_with_history(&self.primary, self.primary.rows().saturating_sub(1), out);
            out.extend_from_slice(b"\x1b[?1047h");
        }
        out.extend_from_slice(b"\x1b[H\x1b[0m");
    }
}

/// Has the destination save this cursor with `save`, once the cells of its
/// screen are there. The next thing to draw finds the default pen, character
/// sets and origin again: cells hold translated glyphs.
pub(super) fn save_cursor(grid: &Grid, saved: &SavedCursor, save: &[u8], out: &mut Vec<u8>) {
    let at = grid.cursor_in_text(grid.cursor_on_screen(saved.at()));
    let CursorAt { row, col, wrap_due } = grid.settle_cursor(at, 0);
    // No margins are set yet, so the origin is the corner in either mode.
    if saved.origin_mode {
        out.extend_from_slice(b"\x1b[?6h");
    }
    // A wrap that is due is part of what is restored: printing the glyph
    // again makes it due before the cursor is saved.
    let reprint = wrap_due
        .then(|| pending_wrap_cell(grid, row, col))
        .flatten();
    let at = reprint.map_or(col, |(lead, _)| lead);
    out.extend_from_slice(format!("\x1b[{};{}H", row + 1, at + 1).as_bytes());
    if let Some((_, cell)) = reprint {
        reprint_cell(grid, cell, out);
    }
    let (underline, its_color) = (saved.underline_style, saved.underline_color);
    sgr_into(out, (saved.fg, saved.bg, saved.attrs, underline, its_color));
    let charsets = [(b'(', saved.g0), (b')', saved.g1)];
    for (slot, charset) in charsets {
        if let Some(fin) = designator(charset) {
            out.extend_from_slice(&[0x1b, slot, fin]);
        }
    }
    if saved.shift_out {
        out.push(0x0e);
    }
    out.extend_from_slice(save);
    out.extend_from_slice(b"\x1b[0m");
    if reprint.is_some_and(|(_, cell)| cell.char == '\0' && is_blank(cell)) {
        out.extend_from_slice(b"\x1b[X");
    }
    if saved.shift_out {
        out.push(0x0f);
    }
    for (slot, charset) in charsets {
        if designator(charset).is_some() {
            out.extend_from_slice(&[0x1b, slot, b'B']);
        }
    }
    if saved.origin_mode {
        out.extend_from_slice(b"\x1b[?6l");
    }
}
