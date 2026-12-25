/*
 * Tako — Terminal Emulation Engine
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako
 * SPDX-License-Identifier: MIT
 */

use super::state::Terminal;
use super::types::ScreenBuffer;
use crate::grid::Grid;

impl Terminal {
    /// While the viewport is scrolled back on the primary screen, output does
    /// not drop the line at its top, the one being read, or the one at the top
    /// of a picture that begins above it (`rows_above`): history above that
    /// goes as usual, and the history grows past its capacity only by what
    /// keeps that line, at most `HISTORY_HOLD_FACTOR` more times its
    /// capacity. Past that, the oldest lines go again. While reading, what is
    /// held is not given back, so scrolling down and up again finds it.
    /// `incoming` is how many rows are about to enter the history. Back at
    /// the live screen, the lines held go at once.
    pub(crate) fn sync_history_hold(&mut self, incoming: usize) {
        let reading = self.viewport_offset > 0 && self.active == ScreenBuffer::Primary;
        let capacity = self.primary.scrollback_capacity();
        let extra = if reading {
            // The top line stays while the history keeps at least as many lines
            // as it is (and will be) back from the bottom.
            let top = self.viewport_offset.saturating_add(self.rows_above);
            let needed = top.saturating_add(incoming);
            needed
                .saturating_sub(capacity)
                .max(self.primary.scrollback_hold())
                .min(Grid::scrollback_hold_limit(capacity))
        } else {
            0
        };
        if self.primary.scrollback_hold() == extra {
            return;
        }
        let retained = self.primary.scrollback_len();
        self.primary.set_scrollback_hold(extra);
        if self.primary.scrollback_len() != retained {
            self.refresh_graphics_rows();
        }
    }

    /// Scroll the viewport back in history by `n` lines, clamped by
    /// the amount of scrollback available.
    pub fn scroll_viewport_up(&mut self, n: usize) {
        let max = self.active_grid().scrollback_len();
        self.viewport_offset = (self.viewport_offset + n).min(max);
        self.sync_history_hold(0);
        self.active_grid_mut().mark_all_dirty();
    }

    /// Scroll the viewport back down toward the live screen.
    pub fn scroll_viewport_down(&mut self, n: usize) {
        self.viewport_offset = self.viewport_offset.saturating_sub(n);
        self.sync_history_hold(0);
        self.active_grid_mut().mark_all_dirty();
    }

    /// Snap the viewport back to the live screen bottom.
    /// No-op (and no mark_all_dirty penalty) when already at offset 0.
    pub fn scroll_viewport_bottom(&mut self) {
        if self.viewport_offset == 0 {
            return;
        }
        self.viewport_offset = 0;
        self.sync_history_hold(0);
        self.active_grid_mut().mark_all_dirty();
    }

    /// Changes how many lines of history the primary screen keeps (the
    /// alternate screen keeps none). Shrinking it drops the oldest lines and
    /// pulls a viewport that was further back than that to the oldest line
    /// left. A new limit is the host's to set: it applies to what is held
    /// for a reader too, and only output after it is held again. The same
    /// limit again (a host reapplying its configuration) changes nothing.
    pub fn set_scrollback_capacity(&mut self, lines: usize) {
        if lines == self.primary.scrollback_capacity() {
            return;
        }
        // The new capacity first, so held lines that fit under a higher one
        // stay; then what is held beyond it goes.
        self.primary.set_scrollback_capacity(lines);
        self.primary.set_scrollback_hold(0);
        let retained = self.active_grid().scrollback_len();
        if self.viewport_offset > retained {
            self.viewport_offset = retained;
        }
        self.sync_history_hold(0);
        self.refresh_graphics_rows();
        self.active_grid_mut().mark_all_dirty();
    }

    /// Looks at the terminal as if the viewport began up to `above` rows further
    /// up, as many as the history has. `look` gets their number.
    pub(crate) fn seen_from_above<T>(
        &mut self,
        above: usize,
        look: impl FnOnce(&mut Self, usize) -> T,
    ) -> T {
        let history = self.active_grid().scrollback_len();
        let above = above.min(history.saturating_sub(self.viewport_offset));
        self.viewport_offset += above;
        let seen = look(self, above);
        self.viewport_offset -= above;
        seen
    }

    /// Current viewport offset in lines above the live screen.
    pub fn viewport_offset(&self) -> usize {
        self.viewport_offset
    }

    /// Where the viewport sits as a fraction: 0 is the oldest retained line,
    /// 1 is the live screen.
    ///
    /// Hosts persist and restore a scroll position across view teardown, and
    /// a line count is the wrong thing to persist -- scrollback is evicted,
    /// so yesterday's line 4000 is not today's. A fraction survives that,
    /// and is the shape UIKit and SwiftUI both want anyway.
    ///
    /// With no scrollback there is nowhere to be but the bottom, so the
    /// answer is 1 rather than a division by zero.
    pub fn scroll_position(&self) -> f64 {
        let max = self.active_grid().scrollback_len();
        if max == 0 {
            return 1.0;
        }
        1.0 - (self.viewport_offset as f64 / max as f64)
    }

    /// Moves the viewport to a fraction returned by [`Self::scroll_position`].
    /// Values outside 0...1 are clamped rather than rejected, because the
    /// caller is usually restoring a number it stored some time ago.
    pub fn set_scroll_position(&mut self, position: f64) {
        let max = self.active_grid().scrollback_len();
        if max == 0 {
            self.scroll_viewport_bottom();
            return;
        }
        let clamped = position.clamp(0.0, 1.0);
        let offset = ((1.0 - clamped) * max as f64).round() as usize;
        let offset = offset.min(max);
        if offset == self.viewport_offset {
            return;
        }
        self.viewport_offset = offset;
        self.sync_history_hold(0);
        self.active_grid_mut().mark_all_dirty();
    }

    /// Lines ever pushed into the active screen's history, evicted or not.
    pub(crate) fn history_pushed(&self) -> usize {
        let grid = self.active_grid();
        grid.history_evicted() + grid.scrollback_len()
    }

    /// Keeps a scrolled-back viewport on the lines it shows while output
    /// pushes new lines into history. Counted in lines pushed, not in how
    /// much the history grew: a full history drops a line for every line it
    /// takes and stays the same length, and the viewport used to creep up
    /// through a streaming log as soon as its history was full.
    pub(crate) fn keep_viewport_anchored(&mut self, pushed_before: usize) {
        if self.viewport_offset == 0 {
            return;
        }
        let pushed = self.history_pushed().saturating_sub(pushed_before);
        if pushed == 0 {
            return;
        }
        let retained = self.active_grid().scrollback_len();
        self.viewport_offset = (self.viewport_offset + pushed).min(retained);
        self.active_grid_mut().mark_all_dirty();
    }
}
