/*
 * Tako — Terminal Emulation Engine
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako
 * SPDX-License-Identifier: MIT
 */

use crate::grid::{Cell, RowOwner, SemanticPrompt};

use super::state::Terminal;
use super::types::{ScreenBuffer, SemanticContent};

impl Terminal {
    pub(crate) fn switch_screen(&mut self, to: ScreenBuffer) {
        if to != self.active {
            self.input_start = None;
            std::mem::swap(&mut self.cursor.saved, &mut self.saved_behind);
            std::mem::swap(&mut self.kitty_keyboard, &mut self.kitty_keyboard_behind);
        }
        // The held lines go while the screen being left is still active, so
        // its images on them are pruned with them.
        self.viewport_offset = 0;
        self.sync_history_hold(0);
        self.active = to;
        self.refresh_graphics_rows();
    }

    pub(crate) fn h_margins(&self) -> (usize, usize) {
        let cols = self.active_grid().cols();
        (
            self.scroll_left.min(cols.saturating_sub(1)),
            self.scroll_right.min(cols.saturating_sub(1)),
        )
    }

    pub(crate) fn h_margins_full(&self) -> bool {
        let (left, right) = self.h_margins();
        left == 0 && right + 1 == self.active_grid().cols()
    }

    pub(crate) fn bce_blank(&self) -> Cell {
        Cell {
            bg: self.cursor.bg,
            ..Cell::default()
        }
    }

    #[inline]
    pub(crate) fn dissolve_wide_pair_at(&mut self, row: usize, col: usize) {
        if !self.active_grid().row_may_have_wide(row) {
            return;
        }
        let (is_spacer, next_is_spacer) = {
            let grid = self.active_grid();
            (
                grid.get(row, col)
                    .map(|c| c.is_wide_spacer)
                    .unwrap_or(false),
                grid.get(row, col + 1)
                    .map(|c| c.is_wide_spacer)
                    .unwrap_or(false),
            )
        };
        if is_spacer {
            if col > 0 {
                self.active_grid_mut().set(row, col - 1, Cell::default());
            }
        } else if next_is_spacer {
            self.active_grid_mut().set(row, col + 1, Cell::default());
        }
    }

    /// What is printed goes on in the next row, and that one continues this.
    /// At the bottom of the screen, below a scroll region, there is no next
    /// row: the rest goes over the beginning of the same one, and that begins
    /// a line of its own then.
    pub(crate) fn wrap_line(&mut self) {
        let before = self.cursor.row;
        let last = self.active_grid().rows().saturating_sub(1);
        let scrolls = before == self.scroll_bottom.min(last);
        self.line_feed();
        let row = self.cursor.row;
        let goes_on = scrolls || row > before;
        self.active_grid_mut().set_line_wrapped(row, goes_on);
        if !goes_on {
            self.fix_spacer_heads();
        }
    }

    pub(crate) fn line_feed(&mut self) {
        self.pending_wrap = false;
        let rows = self.active_grid().rows();
        let bottom = self.scroll_bottom.min(rows.saturating_sub(1));
        let mark_continuation = matches!(
            self.semantic_content,
            SemanticContent::Prompt | SemanticContent::Input
        );
        if self.active == ScreenBuffer::Primary && self.primary.pen_owner().is_some() {
            let row = self.cursor.row;
            if self.primary.row_owner(row) == RowOwner::Empty {
                self.primary.touch_row_owner(row);
            }
        }
        if self.cursor.row == bottom {
            let (hl, hr) = self.h_margins();
            if self.cursor.col >= hl && self.cursor.col <= hr {
                self.scroll_region_up(1);
            }
        } else if self.cursor.row + 1 < rows {
            self.cursor.row += 1;
        }
        if mark_continuation {
            let row = self.cursor.row;
            self.active_grid_mut()
                .set_row_semantic_prompt(row, SemanticPrompt::PromptContinuation);
        }
    }

    pub(crate) fn reverse_index(&mut self) {
        self.pending_wrap = false;
        let top = self.scroll_top;
        if self.cursor.row == top {
            let (hl, hr) = self.h_margins();
            if self.cursor.col >= hl && self.cursor.col <= hr {
                self.scroll_region_down(1);
            }
        } else if self.cursor.row > 0 {
            self.cursor.row -= 1;
        }
    }

    pub(crate) fn scroll_region_up(&mut self, n: usize) {
        // At most a screenful enters the history, however large `n` is.
        let incoming = n.min(self.active_grid().rows());
        self.sync_history_hold(incoming);
        let pushed_before = self.history_pushed();
        self.scroll_graphics_region(n, true);
        self.scroll_region_up_inner(n);
        self.keep_viewport_anchored(pushed_before);
        self.refresh_graphics_rows();
    }

    pub(crate) fn scroll_region_up_inner(&mut self, n: usize) {
        if n == 0 {
            return;
        }
        let rows = self.active_grid().rows();
        let top = self.scroll_top;
        let bottom = self.scroll_bottom.min(rows.saturating_sub(1));
        if top > bottom {
            return;
        }
        let region_height = bottom - top + 1;
        let n = n.min(region_height);

        let (left, right) = self.h_margins();
        if top == 0 && bottom == rows.saturating_sub(1) && self.h_margins_full() {
            let blank = self.bce_blank();
            self.active_grid_mut().scroll_up_with_blank(n, blank);
            return;
        }
        self.input_start = None;

        let full_width = self.h_margins_full();
        let prompt_shift_below = if top == 0
            && full_width
            && bottom + 1 < rows
            && self.active == ScreenBuffer::Primary
        {
            let sb = self.primary.scrollback_len() as u64;
            let first = self.primary.first_retained_line();
            Some((first + sb + (bottom + 1) as u64)..=(first + sb + (rows - 1) as u64))
        } else {
            None
        };

        if full_width {
            if top == 0 {
                // The rows go to the history, and the next one still continues
                // the last of them.
                self.end_lines_before(&[bottom + 1]);
                self.active_grid_mut().stash_top_rows(n);
            } else {
                self.end_lines_before(&[top, top + n, bottom + 1]);
            }
            let blank = self.bce_blank();
            self.active_grid_mut()
                .scroll_region_up_with_blank(top, bottom, n, blank);
            if let Some(shift_range) = prompt_shift_below {
                self.remap_prompts_below_scroll_region(shift_range, n as u64);
            } else if top > 0 && self.active == ScreenBuffer::Primary {
                self.remap_screen_rows_up(top, bottom, n);
            }
            return;
        }
        self.blank_split_characters(top..=bottom, left, right);
        if n < region_height {
            for row in top..=(bottom - n) {
                for col in left..=right {
                    let cell = self
                        .active_grid()
                        .get(row + n, col)
                        .copied()
                        .unwrap_or_default();
                    self.active_grid_mut().set(row, col, cell);
                }
            }
        }
        let blank = self.bce_blank();
        for row in (bottom + 1 - n)..=bottom {
            self.active_grid_mut()
                .fill_cells(row, left, right + 1, blank);
        }
        for row in top..=bottom {
            self.fix_wide_orphans(row);
        }
        self.fix_spacer_heads();
    }

    pub(crate) fn scroll_region_down(&mut self, n: usize) {
        if n == 0 {
            return;
        }
        let rows = self.active_grid().rows();
        let top = self.scroll_top;
        let bottom = self.scroll_bottom.min(rows.saturating_sub(1));
        if top > bottom {
            return;
        }
        let region_height = bottom - top + 1;
        let n = n.min(region_height);
        let (left, right) = self.h_margins();
        let full_width = self.h_margins_full();
        self.scroll_graphics_region(n, false);
        self.input_start = None;

        if full_width {
            self.end_lines_before(&[top, bottom + 1 - n, bottom + 1]);
        }
        self.blank_split_characters(top..=bottom, left, right);
        if n < region_height {
            for row in (top + n..=bottom).rev() {
                for col in left..=right {
                    let cell = self
                        .active_grid()
                        .get(row - n, col)
                        .copied()
                        .unwrap_or_default();
                    self.active_grid_mut().set(row, col, cell);
                }
                if full_width {
                    let wrapped = self.active_grid().is_line_wrapped(row - n);
                    self.active_grid_mut().set_line_wrapped(row, wrapped);
                    let owner = self.active_grid().row_owner(row - n);
                    self.active_grid_mut().set_row_owner(row, owner);
                    let prompt = self.active_grid().row_semantic_prompt(row - n);
                    self.active_grid_mut().set_row_semantic_prompt(row, prompt);
                }
            }
        }
        let blank = self.bce_blank();
        for row in top..(top + n) {
            self.active_grid_mut()
                .fill_cells(row, left, right + 1, blank);
            if full_width {
                self.active_grid_mut().set_line_wrapped(row, false);
                self.active_grid_mut().set_row_owner(row, RowOwner::Empty);
                self.active_grid_mut()
                    .set_row_semantic_prompt(row, SemanticPrompt::Unset);
            }
        }
        if !full_width {
            for row in top..=bottom {
                self.fix_wide_orphans(row);
            }
            self.fix_spacer_heads();
        }
        if full_width && self.active == ScreenBuffer::Primary {
            self.remap_screen_rows_down(top, bottom, n);
        }
        self.refresh_graphics_rows();
    }
}
