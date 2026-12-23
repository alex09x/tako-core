/*
 * tako — Compact terminal emulator engine
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako
 * SPDX-License-Identifier: MIT
 */

//! Where the cursor goes, and which margins stop it. A margin stops a cursor
//! that moves towards it from anywhere on its inner side, also from beyond the
//! opposite margin. A move ends a wrap that is due; a tab does not, as in xterm.
use crate::terminal::state::Terminal;

impl Terminal {
    pub(crate) fn cursor_up(&mut self, n: usize) {
        let above = self.cursor.row < self.scroll_top;
        let top = if above { 0 } else { self.scroll_top };
        self.cursor.row = self.cursor.row.saturating_sub(n).max(top);
        self.pending_wrap = false;
    }

    pub(crate) fn cursor_down(&mut self, n: usize) {
        let last = self.active_grid().rows().saturating_sub(1);
        let below = self.cursor.row > self.scroll_bottom;
        let bottom = if below { last } else { self.scroll_bottom };
        self.cursor.row = self.cursor.row.saturating_add(n).min(bottom.min(last));
        self.pending_wrap = false;
    }

    pub(crate) fn cursor_right(&mut self, n: usize) {
        self.cursor.col = self.cursor.col.saturating_add(n).min(self.right_end());
        self.pending_wrap = false;
    }

    /// Where the cursor stops on its way to the right.
    fn right_end(&self) -> usize {
        let (_, right) = self.h_margins();
        match self.cursor.col > right {
            true => self.active_grid().cols().saturating_sub(1),
            false => right,
        }
    }

    pub(crate) fn tab_right(&mut self, n: usize) {
        let end = self.right_end();
        for _ in 0..n {
            let next = self.tabstops.next_stop(self.cursor.col).min(end);
            if next == self.cursor.col {
                break;
            }
            self.cursor.col = next;
        }
    }

    /// The left margin is the end of the way in origin mode only.
    pub(crate) fn tab_left(&mut self, n: usize) {
        let end = match self.modes.origin_mode {
            true => self.h_margins().0.min(self.cursor.col),
            false => 0,
        };
        for _ in 0..n {
            let next = self.tabstops.prev_stop(self.cursor.col).max(end);
            if next == self.cursor.col {
                break;
            }
            self.cursor.col = next;
        }
    }

    pub(crate) fn carriage_return(&mut self) {
        let (left, _) = self.h_margins();
        let outside = self.cursor.col < left && !self.modes.origin_mode;
        self.cursor.col = if outside { 0 } else { left };
        self.pending_wrap = false;
    }

    /// Goes to a row and a column that are counted as in a cursor position
    /// report: from 1, and in origin mode from the margins, which it cannot
    /// leave then.
    pub(crate) fn cursor_to(&mut self, row: usize, col: usize) {
        let last_row = self.active_grid().rows().saturating_sub(1);
        let last_col = self.active_grid().cols().saturating_sub(1);
        let (top, bottom, left, right) = if self.modes.origin_mode {
            let (left, right) = self.h_margins();
            (self.scroll_top, self.scroll_bottom, left, right)
        } else {
            (0, last_row, 0, last_col)
        };
        self.cursor.row = top.saturating_add(row.saturating_sub(1)).min(bottom);
        self.cursor.col = left.saturating_add(col.saturating_sub(1)).min(right);
        self.pending_wrap = false;
    }

    /// Goes back by `n` columns. The reverse wrap modes let it go on at the end
    /// of the row above; a wrap that is due is the first column of the way then.
    pub(crate) fn cursor_left(&mut self, mut n: usize) {
        let due = std::mem::take(&mut self.pending_wrap);
        let extended = self.modes.reverse_wrap_extended && self.modes.autowrap;
        let wraps = extended || self.modes.reverse_wrap && self.modes.autowrap;
        let (left, right) = self.h_margins();
        let left = if self.cursor.col < left { 0 } else { left };
        if !wraps {
            self.cursor.col = self.cursor.col.saturating_sub(n).max(left);
            return;
        }
        n -= usize::from(due && n > 0);
        if n == 0 {
            return;
        }
        let (top, bottom) = (self.scroll_top, self.scroll_bottom);
        // xterm goes to the corner of the region from the left margin of its
        // first row and of the rows above.
        if self.cursor.col == left && !extended && self.cursor.row <= top {
            self.cursor.row = top;
            return;
        }
        loop {
            let step = n.min(self.cursor.col - left);
            self.cursor.col -= step;
            n -= step;
            if n == 0 {
                return;
            }
            // The row that continues another one knows about it.
            let goes_on = extended || self.active_grid().is_line_wrapped(self.cursor.row);
            let row = match self.cursor.row {
                row if row == top && extended => bottom,
                row if row == top || row == 0 || !goes_on => return,
                row => row - 1,
            };
            (self.cursor.row, self.cursor.col) = (row, right);
            n -= 1;
        }
    }
}
