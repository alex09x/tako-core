/*
 * tako — Terminal emulator
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako
 * SPDX-License-Identifier: MIT
 */

use super::marks::{CursorAt, Marks, Moved};
use super::types::{Cell, Grid, RowOwner, ScrollbackRow, SemanticPrompt};

impl Grid {
    /// Resize while wraparound is off: no line is wrapped again. The rows of
    /// the screen are cut or filled to the new width.
    pub fn resize_no_reflow(&mut self, new_cols: usize, new_rows: usize) {
        self.resize_cut(new_cols, new_rows, Marks::default());
    }

    /// [`Self::resize_no_reflow`] with the cursors at their places.
    pub(crate) fn resize_cut(
        &mut self,
        new_cols: usize,
        new_rows: usize,
        marks: Marks<'_>,
    ) -> Moved {
        let marks = marks.map(|at| self.cursor_on_screen(at));
        // Rows that go to the history take all of their text with them.
        let shorter = new_rows < self.rows;
        if !shorter {
            self.cut_rows(new_cols.max(1));
        }
        let moved = self.resize_rows_only(new_rows.max(1), marks);
        if shorter {
            self.cut_rows(new_cols.max(1));
        }
        self.settle(moved, 0)
    }

    fn cut_rows(&mut self, new_cols: usize) {
        let old_cols = std::mem::replace(&mut self.cols, new_cols);
        for row in 0..self.rows {
            let slot = self.phys(row);
            let mut cells = std::mem::take(&mut self.cells[slot]);
            if new_cols > old_cols {
                if let Some(last) = cells.last_mut() {
                    // Away from the edge this is a blank.
                    last.clear_spacer_head();
                }
                // A wide character had no second cell in a row of one.
                if let [wide] = cells[..]
                    && self.cell_is_wide(&wide)
                {
                    cells.push(wide.wide_spacer());
                }
            } else if cells.get(new_cols).is_some_and(|cell| cell.is_wide_spacer) {
                // The cut would leave a wide character without its second cell.
                cells[new_cols - 1] = Cell::default();
            }
            cells.resize(new_cols, Cell::default());
            let mut wide = cells.iter();
            self.row_may_have_wide[slot] =
                wide.any(|cell| cell.is_wide_spacer || cell.is_wide_spacer_head);
            self.cells[slot] = cells;
        }
        self.mark_all_dirty();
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
        let marks = Marks {
            cursor,
            ..Marks::default()
        };
        let moved = self.resize_with_marks(new_cols, new_rows, marks);
        moved.cursor.map(|at| (at.row, at.col))
    }

    /// Resize at the same width. Rows of the history that have another one
    /// stay there.
    pub(super) fn resize_rows_only(&mut self, new_rows: usize, marks: Marks<'_>) -> Moved {
        use std::cmp::Ordering;
        let mut moved = Moved::from(marks);
        if new_rows == self.rows {
            return moved;
        }
        self.normalize();
        match new_rows.cmp(&self.rows) {
            Ordering::Equal => moved,
            Ordering::Greater => {
                let extra = new_rows - self.rows;
                let at_bottom = marks.cursor.is_some_and(|at| at.row + 1 >= self.rows);
                let restored_count = if at_bottom {
                    let newest = self.scrollback.iter().rev().take(extra);
                    let fits = |row: &&ScrollbackRow| row.cells.len() == self.cols;
                    newest.take_while(fits).count()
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
                for at in [&mut moved.cursor, &mut moved.saved].into_iter().flatten() {
                    at.row += restored_count;
                }
                self.settle(moved, 0)
            }
            Ordering::Less => {
                let removed = self.rows - new_rows;

                let mut trim_bottom = 0;
                while trim_bottom < removed {
                    let row = self.rows - trim_bottom - 1;
                    if marks.cursor.is_some_and(|at| row <= at.row) {
                        break;
                    }
                    let line = (self.history_evicted + self.scrollback.len() + row) as u64;
                    if marks.anchors.iter().any(|&(image, _)| image == line) {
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
                    // It was in the blanks of a line that now ends above.
                    if let Some(saved) = moved.saved.as_mut().filter(|at| at.row >= kept)
                        && (kept..=saved.row).all(|row| self.is_line_wrapped(row))
                    {
                        *saved = CursorAt::edge_of(kept - 1, self.row_slice(kept - 1));
                    }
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

                self.settle(moved, remove_top)
            }
        }
    }
}
