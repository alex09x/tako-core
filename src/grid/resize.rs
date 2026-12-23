/*
 * tako — Terminal emulator
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako
 * SPDX-License-Identifier: MIT
 */

use super::types::{Cell, Grid, RowOwner, ScrollbackRow, SemanticPrompt};

/// Where a cursor is, and whether the next character begins a new row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CursorAt {
    pub(crate) row: usize,
    pub(crate) col: usize,
    pub(crate) wrap_due: bool,
}

impl Grid {
    /// Resize without reflow: each row is truncated or padded to the new
    /// width, rows are truncated/padded to the new height. Used when
    /// wraparound is off (rows can't be soft-wrapped continuations).
    pub fn resize_no_reflow(&mut self, new_cols: usize, new_rows: usize) {
        let new_cols = new_cols.max(1);
        let new_rows = new_rows.max(1);

        let old_cols = self.cols;
        let old_rows = self.rows;
        let min_rows = old_rows.min(new_rows);
        let min_cols = old_cols.min(new_cols);

        // Snapshot the retained rows in *logical* order before the physical
        // layout (and `row_offset`) is thrown away.
        let kept: Vec<(Vec<Cell>, bool, SemanticPrompt, RowOwner)> = (0..min_rows)
            .map(|r| {
                (
                    self.row_slice(r).to_vec(),
                    self.is_line_wrapped(r),
                    self.row_semantic_prompt(r),
                    self.row_owner(r),
                )
            })
            .collect();

        self.cols = new_cols;
        self.rows = new_rows;
        self.row_offset = 0;
        self.row_slots = (0..new_rows).collect();
        self.cells = vec![vec![Cell::default(); new_cols]; new_rows];
        self.line_wrapped = vec![false; new_rows];
        self.row_semantic = vec![SemanticPrompt::Unset; new_rows];
        self.row_owner = vec![RowOwner::Empty; new_rows];
        self.dirty = vec![true; new_rows];
        self.row_may_have_wide = vec![false; new_rows];

        for (r, (old_row, wrapped, semantic, owner)) in kept.into_iter().enumerate() {
            self.line_wrapped[r] = wrapped;
            self.row_semantic[r] = semantic;
            self.row_owner[r] = owner;

            self.cells[r][..min_cols].copy_from_slice(&old_row[..min_cols]);
            if new_cols > old_cols
                && let Some(last) = self.cells[r][..old_cols].last_mut()
            {
                // Away from the edge this is a blank.
                last.clear_spacer_head();
            }
            // A wide character had no second cell in a row of one.
            if let [wide] = old_row[..]
                && new_cols > 1
                && self.cell_is_wide(&wide)
            {
                self.cells[r][1] = wide.wide_spacer();
            }

            if new_cols < old_cols && min_cols > 0 {
                // The truncation would leave a wide cell whose spacer fell
                // off the right edge: blank the orphan.
                if !old_row[min_cols - 1].is_wide_spacer
                    && matches!(old_row.get(min_cols), Some(c) if c.is_wide_spacer)
                {
                    self.cells[r][min_cols - 1] = Cell::default();
                }
            }
            self.row_may_have_wide[r] = self.cells[r]
                .iter()
                .any(|cell| cell.is_wide_spacer || cell.is_wide_spacer_head);
        }
    }

    /// Resize the grid to `new_cols` x `new_rows`.
    pub fn resize(&mut self, new_cols: usize, new_rows: usize) {
        self.resize_with_cursor(new_cols, new_rows, None);
    }

    /// Resize while keeping the active cursor row and column meaningful across
    /// row adjustments and width reflow.
    pub(crate) fn resize_with_cursor(
        &mut self,
        new_cols: usize,
        new_rows: usize,
        cursor: Option<(usize, usize)>,
    ) -> Option<(usize, usize)> {
        let wrap_due = false;
        let cursor = cursor.map(|(row, col)| CursorAt { row, col, wrap_due });
        let (cursor, ..) = self.resize_with_cursor_and_anchors(new_cols, new_rows, cursor, &[]);
        cursor.map(|at| (at.row, at.col))
    }

    /// The cursor on the screen after a resize that took it to `at`, counted
    /// from `above` rows higher: these went to the history. A wrap that was
    /// due stays so at the edge. Anywhere else text goes on after its last
    /// character, as upstream has it.
    pub(crate) fn cursor_after_resize(&self, at: CursorAt, above: usize) -> CursorAt {
        let edge = self.cols - 1;
        let row = at.row.saturating_sub(above).min(self.rows - 1);
        let col = at.col.min(edge);
        // Without its own row there is no text for it to go on after.
        if !at.wrap_due || row + above != at.row {
            let wrap_due = false;
            return CursorAt { row, col, wrap_due };
        }
        // In one column a wide character has no second cell for the cursor.
        let second = self.get(row, col + 1).is_some_and(|c| c.is_wide_spacer);
        let last = col + usize::from(second);
        CursorAt {
            row,
            col: edge.min(last + 1),
            wrap_due: last == edge,
        }
    }

    /// Resize at the same width. Rows that come back from the history have to
    /// have it too.
    pub(crate) fn resize_rows_only(
        &mut self,
        new_rows: usize,
        cursor: Option<CursorAt>,
    ) -> Option<CursorAt> {
        use std::cmp::Ordering;
        if new_rows == self.rows {
            return cursor;
        }
        self.normalize();
        match new_rows.cmp(&self.rows) {
            Ordering::Equal => cursor,
            Ordering::Greater => {
                let extra = new_rows - self.rows;
                let at_bottom = cursor.is_some_and(|at| at.row + 1 >= self.rows);
                let restored_count = if at_bottom {
                    extra.min(self.scrollback.len())
                } else {
                    0
                };

                if restored_count > 0 {
                    let restore_from = self.scrollback.len() - restored_count;
                    let restored: Vec<ScrollbackRow> =
                        self.scrollback.drain(restore_from..).collect();

                    let old_cells = std::mem::take(&mut self.cells);
                    let old_wrapped = std::mem::take(&mut self.line_wrapped);
                    let old_semantic = std::mem::take(&mut self.row_semantic);
                    let old_owner = std::mem::take(&mut self.row_owner);
                    let old_dirty = std::mem::take(&mut self.dirty);
                    let old_wide = std::mem::take(&mut self.row_may_have_wide);

                    self.cells = Vec::with_capacity(new_rows);
                    self.line_wrapped = Vec::with_capacity(new_rows);
                    self.row_semantic = Vec::with_capacity(new_rows);
                    self.row_owner = Vec::with_capacity(new_rows);
                    self.dirty = Vec::with_capacity(new_rows);
                    self.row_may_have_wide = Vec::with_capacity(new_rows);

                    for history_row in restored {
                        let may_have_wide = history_row
                            .cells
                            .iter()
                            .any(|cell| cell.is_wide_spacer || cell.is_wide_spacer_head);
                        self.cells.push(history_row.cells);
                        self.line_wrapped.push(history_row.wrapped);
                        self.row_semantic.push(history_row.semantic);
                        self.row_owner.push(history_row.owner);
                        self.dirty.push(true);
                        self.row_may_have_wide.push(may_have_wide);
                    }

                    self.cells.extend(old_cells);
                    self.line_wrapped.extend(old_wrapped);
                    self.row_semantic.extend(old_semantic);
                    self.row_owner.extend(old_owner);
                    self.dirty.extend(old_dirty);
                    self.row_may_have_wide.extend(old_wide);
                }

                let blank_rows = extra - restored_count;
                self.cells
                    .extend((0..blank_rows).map(|_| vec![Cell::default(); self.cols]));
                self.line_wrapped
                    .extend(std::iter::repeat_n(false, blank_rows));
                self.row_semantic
                    .extend(std::iter::repeat_n(SemanticPrompt::Unset, blank_rows));
                self.row_owner
                    .extend(std::iter::repeat_n(RowOwner::Empty, blank_rows));
                self.dirty.extend(std::iter::repeat_n(true, blank_rows));
                self.row_may_have_wide
                    .extend(std::iter::repeat_n(false, blank_rows));
                self.rows = new_rows;
                self.row_slots = (0..new_rows).collect();
                if restored_count > 0 {
                    self.mark_all_dirty();
                }
                cursor.map(|at| {
                    let row = at.row + restored_count;
                    self.cursor_after_resize(CursorAt { row, ..at }, 0)
                })
            }
            Ordering::Less => {
                let removed = self.rows - new_rows;

                let mut trim_bottom = 0;
                while trim_bottom < removed {
                    let row = self.rows - trim_bottom - 1;
                    if cursor.is_some_and(|at| row <= at.row) {
                        break;
                    }
                    let has_text = self.row_slice(row).iter().any(|cell| cell.char != '\0');
                    let has_semantic_mark = self.row_semantic_prompt(row) != SemanticPrompt::Unset;
                    if has_text || has_semantic_mark {
                        break;
                    }
                    trim_bottom += 1;
                }

                if trim_bottom > 0 {
                    let kept = self.rows - trim_bottom;
                    self.cells.truncate(kept);
                    self.line_wrapped.truncate(kept);
                    self.row_semantic.truncate(kept);
                    self.row_owner.truncate(kept);
                    self.dirty.truncate(kept);
                    self.row_may_have_wide.truncate(kept);
                    self.rows = kept;
                    self.row_slots = (0..kept).collect();
                }

                let remove_top = removed - trim_bottom;
                for row in 0..remove_top {
                    let line: Vec<Cell> = self.row_slice(row).to_vec();
                    let wrapped = self.is_line_wrapped(row);
                    let owner = self.row_owner(row);
                    let semantic = self.row_semantic_prompt(row);
                    self.push_scrollback(line, wrapped, owner, semantic);
                }
                self.cells.drain(0..remove_top);
                self.line_wrapped.drain(0..remove_top);
                self.row_semantic.drain(0..remove_top);
                self.row_owner.drain(0..remove_top);
                self.dirty.drain(0..remove_top);
                self.row_may_have_wide.drain(0..remove_top);
                self.rows = new_rows;
                self.row_slots = (0..new_rows).collect();
                self.mark_all_dirty();

                cursor.map(|at| self.cursor_after_resize(at, remove_top))
            }
        }
    }
}
