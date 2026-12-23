/*
 * tako — Terminal emulator
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako
 * SPDX-License-Identifier: MIT
 */

use super::state::Terminal;
use super::types::SavedCursor;
use crate::grid::CursorAt;

impl SavedCursor {
    pub(crate) fn at(&self) -> CursorAt {
        CursorAt {
            row: self.row,
            col: self.col,
            wrap_due: self.pending_wrap,
        }
    }

    pub(crate) fn move_to(&mut self, CursorAt { row, col, wrap_due }: CursorAt) {
        (self.row, self.col, self.pending_wrap) = (row, col, wrap_due);
    }
}

impl Terminal {
    pub(crate) fn save_cursor(&mut self) {
        self.cursor.saved = Some(SavedCursor {
            row: self.cursor.row,
            col: self.cursor.col,
            fg: self.cursor.fg,
            bg: self.cursor.bg,
            attrs: self.cursor.attrs,
            underline_style: self.cursor.underline_style,
            underline_color: self.cursor.underline_color,
            g0: self.g0,
            g1: self.g1,
            shift_out: self.shift_out,
            origin_mode: self.modes.origin_mode,
            pending_wrap: self.pending_wrap,
            protected_mode: self.protected_mode,
            gr_slot: self.gr_slot,
        });
    }

    /// Without a saved cursor it goes home, with the default pen.
    pub(crate) fn restore_saved_cursor(&mut self) {
        let saved = self.cursor.saved.unwrap_or_default();
        let rows = self.active_grid().rows();
        let cols = self.active_grid().cols();
        self.cursor.row = saved.row.min(rows.saturating_sub(1));
        self.cursor.col = saved.col.min(cols.saturating_sub(1));
        self.cursor.fg = saved.fg;
        self.cursor.bg = saved.bg;
        self.cursor.attrs = saved.attrs;
        self.cursor.underline_style = saved.underline_style;
        self.cursor.underline_color = saved.underline_color;
        self.g0 = saved.g0;
        self.g1 = saved.g1;
        self.shift_out = saved.shift_out;
        self.modes.origin_mode = saved.origin_mode;
        self.pending_wrap = saved.pending_wrap;
        self.protected_mode = saved.protected_mode;
        self.gr_slot = saved.gr_slot;
    }
}
