/*
 * tako — Terminal emulator
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako
 * SPDX-License-Identifier: MIT
 */

use std::collections::HashMap;

use super::state::Terminal;
use super::types::{SavedCursor, ScreenBuffer};
use crate::grid::{CursorAt, Marks};
use crate::tabstops::TabStops;

impl Terminal {
    pub(super) fn cursor_at(&self) -> CursorAt {
        CursorAt {
            row: self.cursor.row,
            col: self.cursor.col,
            wrap_due: self.pending_wrap,
        }
    }

    pub fn resize(&mut self, cols: usize, rows: usize) {
        if cols == 0 || rows == 0 {
            return;
        }
        let on_screen = self.active_grid().rows();
        if (cols, rows) == (self.active_grid().cols(), on_screen) {
            // The program is not told of it, so what it relies on stays: its
            // scroll region and a wrap that is due.
            self.reindex_graphics_rows();
            return;
        }
        // A reader's lines are held before the resize moves rows into
        // history: at most the rows on screen now.
        self.sync_history_hold(on_screen);
        let cols_changed = cols != self.active_grid().cols();
        self.input_start = None;
        let prompts = self.resize_screen(ScreenBuffer::Primary, cols, rows);
        self.resize_screen(ScreenBuffer::Alternate, cols, rows);
        if !prompts.is_empty() {
            self.commands.remap_prompt_lines(&prompts);
            let map: HashMap<u64, u64> = prompts.into_iter().collect();
            if let Some(prompt) = self.last_prompt_line
                && let Some(&new_line) = map.get(&prompt)
            {
                self.last_prompt_line = Some(new_line);
            }
        }
        if cols_changed {
            self.tabstops = TabStops::new(cols);
        }
        self.scroll_left = 0;
        self.scroll_right = cols.saturating_sub(1);
        self.scroll_top = 0;
        self.scroll_bottom = rows.saturating_sub(1);
        if let Some(sel) = self.selection.as_mut() {
            let clamp = |(r, c): (usize, usize)| (r, c.min(cols.saturating_sub(1)));
            sel.anchor = clamp(sel.anchor);
            sel.active = clamp(sel.active);
        }
        self.viewport_offset = self
            .viewport_offset
            .min(self.active_grid().scrollback_len());
        // Pixel dimensions can still describe the old grid until the host
        // reports its new cell metrics. Do not prune images using them.
        self.reindex_graphics_rows();
    }

    /// Resizes one of the two screens, and moves its cursors and images with
    /// the text. Returns the old and the new absolute lines of its prompts.
    fn resize_screen(&mut self, screen: ScreenBuffer, cols: usize, rows: usize) -> Vec<(u64, u64)> {
        let (images, anchors): (Vec<usize>, Vec<(u64, usize)>) = self
            .graphics_placements
            .iter()
            .enumerate()
            .filter_map(|(index, p)| {
                // A region may have clipped the original anchor above row 0;
                // map its first remaining row and retain the clipped offset.
                let visible_line = p.line.saturating_add(i64::from(p.clip_top_rows));
                (p.screen == screen && visible_line >= 0)
                    .then_some((index, (visible_line as u64, p.col)))
            })
            .unzip();
        let active = screen == self.active;
        let marks = if active {
            Marks {
                cursor: Some(self.cursor_at()),
                saved: self.cursor.saved.as_ref().map(SavedCursor::at),
                anchors: &anchors,
            }
        } else {
            // The cursor comes back to where it was saved here.
            Marks {
                cursor: self.saved_behind.as_ref().map(SavedCursor::at),
                saved: None,
                anchors: &anchors,
            }
        };
        let grid = match screen {
            ScreenBuffer::Primary => &mut self.primary,
            ScreenBuffer::Alternate => &mut self.alternate,
        };
        // A program turns autowrap off for the screen it draws on.
        let moved = if self.modes.autowrap || !active {
            grid.resize_with_marks(cols, rows, marks)
        } else {
            grid.resize_cut(cols, rows, marks)
        };
        for (anchor, line, col) in moved.anchors {
            let placement = &mut self.graphics_placements[images[anchor]];
            let clipped_rows = i64::from(placement.clip_top_rows);
            placement.line = (line.min(i64::MAX as u64) as i64).saturating_sub(clipped_rows);
            placement.col = col;
        }
        let saved = if active {
            if let Some(CursorAt { row, col, wrap_due }) = moved.cursor {
                (self.cursor.row, self.cursor.col, self.pending_wrap) = (row, col, wrap_due);
            }
            self.cursor.saved.as_mut().zip(moved.saved)
        } else {
            self.saved_behind.as_mut().zip(moved.cursor)
        };
        if let Some((saved, at)) = saved {
            saved.move_to(at);
        }
        moved.prompts
    }
}
