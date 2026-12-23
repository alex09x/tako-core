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
use super::reflow_line::{WrappedLine, is_blank};
use super::types::{Cell, Grid, RowOwner, ScrollbackRow, SemanticPrompt};
use std::collections::{HashMap, VecDeque};

/// How many rows of the history are taken at most to get to the beginning of
/// a line. One line can fill all of it, and a window is resized many times a
/// second while its edge is dragged.
const ROWS_TO_LINE_START: usize = 1000;

struct PromptSpan {
    cell_offset: usize,
    semantic: SemanticPrompt,
    original_abs_line: u64,
}

/// The rows of one line, joined where it wraps.
#[derive(Default)]
struct LogicalLine {
    cells: Vec<Cell>,
    /// It begins in a row above that takes no part in the reflow.
    continues: bool,
    /// Where the last of its rows begins.
    last_row: usize,
    prompts: Vec<PromptSpan>,
    anchors: Vec<(usize, usize)>,
    owner: RowOwner,
    cursor: Option<usize>,
    saved: Option<usize>,
}

impl LogicalLine {
    /// Nothing is written in it, and nothing points at it but a saved cursor.
    fn is_empty(&self) -> bool {
        self.cells.iter().all(is_blank)
            && self.cursor.is_none()
            && self.anchors.is_empty()
            && self.prompts.is_empty()
    }
}

/// Rows at a new width.
#[derive(Default)]
pub(super) struct Reflowed {
    /// The newest ones, as many as the history and the screen can keep.
    pub(super) rows: VecDeque<ScrollbackRow>,
    /// How many there would be above them.
    pub(super) dropped: usize,
    /// What moved with them. The rows of the cursors count from the first one
    /// there would be.
    moved: Moved,
}

impl Grid {
    /// Resize, wrapping the lines again if the width changes. What is marked
    /// stays with its text.
    pub(crate) fn resize_with_marks(
        &mut self,
        new_cols: usize,
        new_rows: usize,
        marks: Marks<'_>,
    ) -> Moved {
        let new_cols = new_cols.max(1);
        let new_rows = new_rows.max(1);
        let on_screen = |at: CursorAt| CursorAt {
            row: at.row.min(self.rows - 1),
            col: at.col.min(self.cols - 1),
            ..at
        };
        let marks = Marks {
            cursor: marks.cursor.map(on_screen),
            saved: marks.saved.map(on_screen),
            ..marks
        };

        // Upstream grows the active area into adjacent history when the cursor
        // is at the bottom, so rows archived by a transient one-row
        // orientation geometry become visible again instead of remaining
        // stranded in scrollback. A cursor away from the bottom intentionally
        // keeps its y coordinate and receives blank rows below it instead.
        let at_bottom = marks.cursor.is_some_and(|at| at.row + 1 >= self.rows);
        let available = if at_bottom { self.scrollback.len() } else { 0 };
        let mut taken = new_rows.saturating_sub(self.rows).min(available);
        let history = self.scrollback.len();
        // The history keeps every row at the width it was printed at.
        let mut widths = (history - taken..history).map(|index| self.retained_row(index).0.len());
        if new_cols == self.cols && widths.all(|width| width == new_cols) {
            return self.resize_rows_only(new_rows, marks);
        }

        let most = self.scrollback_limit().saturating_add(new_rows);
        let mut reflowed = loop {
            // A line is taken from its beginning: all of its rows wrap at the
            // new width then, also those that go back to the history.
            let continues = |taken: usize| self.retained_row(history - taken).1;
            while taken < available.min(ROWS_TO_LINE_START) && continues(taken) {
                taken += 1;
            }
            let reflowed = self.reflow(taken, new_cols, most, marks);
            // Lines that need fewer rows now leave room for more of them.
            let missing = new_rows.saturating_sub(reflowed.rows.len());
            if missing == 0 || taken == available {
                break reflowed;
            }
            taken = (taken + taken.max(missing)).min(available);
        };
        self.scrollback.truncate(history - taken);
        if reflowed.dropped > 0 {
            // They would have gone through the history, and all of it with them.
            self.history_evicted += self.scrollback.len() + reflowed.dropped;
            self.scrollback.clear();
        }

        // Anything beyond new_rows going off the top becomes scrollback
        // (oldest rows first); anything short is padded with blank rows.
        let overflow = reflowed.rows.len().saturating_sub(new_rows);
        let mut screen = reflowed.rows.split_off(overflow);
        screen.resize(
            new_rows,
            ScrollbackRow {
                cells: vec![Cell::default(); new_cols],
                wrapped: false,
                owner: RowOwner::Empty,
                semantic: SemanticPrompt::Unset,
            },
        );
        self.cols = new_cols;
        self.rows = new_rows;
        self.row_offset = 0;
        self.row_slots = (0..new_rows).collect();
        self.line_wrapped = screen.iter().map(|row| row.wrapped).collect();
        self.row_semantic = screen.iter().map(|row| row.semantic).collect();
        self.row_owner = screen.iter().map(|row| row.owner).collect();
        self.dirty = vec![true; new_rows];
        let has_wide = |row: &ScrollbackRow| {
            let mut cells = row.cells.iter();
            cells.any(|cell| cell.is_wide_spacer || cell.is_wide_spacer_head)
        };
        self.row_may_have_wide = screen.iter().map(has_wide).collect();
        self.cells = screen.into_iter().map(|row| row.cells).collect();
        for row in reflowed.rows {
            self.push_scrollback(row.cells, row.wrapped, row.owner, row.semantic);
        }

        self.settle(reflowed.moved, reflowed.dropped + overflow)
    }

    /// The lines from retained row `first` to the end of the screen, without
    /// blank ones at the end. If the saved cursor is in one of those, the
    /// number says how many of them are above it.
    fn logical_lines(&self, first: usize, marks: Marks<'_>) -> (Vec<LogicalLine>, Option<usize>) {
        let mut anchors_by_line: HashMap<u64, Vec<(usize, usize)>> = HashMap::new();
        for (index, &(line, col)) in marks.anchors.iter().enumerate() {
            anchors_by_line.entry(line).or_default().push((index, col));
        }
        let column_in = |at: Option<CursorAt>, index: usize| {
            at.filter(|at| self.scrollback.len() + at.row == index)
                .map(|at| at.col)
        };
        let mut lines: Vec<LogicalLine> = Vec::new();
        for index in first..self.retained_rows() {
            let (cells, wrapped) = self.retained_row(index);
            let original_abs_line = (self.history_evicted + index) as u64;
            let mut line = match lines.pop() {
                Some(line) if wrapped => line,
                before => {
                    let continues = wrapped && before.is_none();
                    lines.extend(before);
                    LogicalLine {
                        continues,
                        ..LogicalLine::default()
                    }
                }
            };
            let start = line.cells.len();
            line.last_row = start;
            if let Some(col) = column_in(marks.cursor, index) {
                line.cursor = Some(start + col);
            }
            if let Some(col) = column_in(marks.saved, index) {
                line.saved = Some(start + col);
            }
            let here = anchors_by_line.remove(&original_abs_line);
            for (anchor, col) in here.unwrap_or_default() {
                let col = col.min(cells.len().saturating_sub(1));
                line.anchors.push((anchor, start + col));
            }
            let semantic = self.retained_semantic_prompt(index);
            if semantic != SemanticPrompt::Unset {
                line.prompts.push(PromptSpan {
                    cell_offset: start,
                    semantic,
                    original_abs_line,
                });
            }
            line.owner = line.owner.joined(self.retained_owner(index));
            let (part, _) = self.line_part(index);
            line.cells.extend_from_slice(part);
            // It has a spacer head only if the wide character is gone.
            if let Some(last) = line.cells.last_mut() {
                last.clear_spacer_head();
            }
            // The second cell of one that was in a row of one cell.
            if let [wide] = part
                && self.cell_is_wide(wide)
            {
                line.cells.push(wide.wide_spacer());
            }
            lines.push(line);
        }
        let saved = lines.iter().position(|line| line.saved.is_some());
        // Blank lines at the end must not take rows after the rewrap.
        while lines.len() > 1 && lines.last().is_some_and(LogicalLine::is_empty) {
            lines.pop();
        }
        let above_saved = saved.and_then(|line| line.checked_sub(lines.len()));
        (lines, above_saved)
    }

    /// Wraps the newest `taken` rows of the history and the screen at a new
    /// width. One line can need a million rows in a narrow window: only the
    /// newest `most` are built.
    pub(super) fn reflow(
        &self,
        taken: usize,
        new_cols: usize,
        most: usize,
        marks: Marks<'_>,
    ) -> Reflowed {
        let first = self.scrollback.len() - taken;
        let mut out = Reflowed::default();
        let (lines, blank_above_saved) = self.logical_lines(first, marks);
        for line in lines {
            let above = out.dropped + out.rows.len();
            let abs_line = |row: usize| (self.history_evicted + first + above + row) as u64;
            let wrapped = WrappedLine::new(&line.cells, new_cols);
            // Blanks at the end of a line keep their background, but take no
            // row below its last one, unless something points there.
            let mut used = wrapped.position(line.last_row).0 + 1;
            if let Some(last) = line.cells.iter().rposition(|cell| !is_blank(cell)) {
                used = used.max(wrapped.position(last).0 + 1);
            }
            let at = |row: usize, col: usize, wrap_due: bool| {
                let row = above + row;
                Some(CursorAt { row, col, wrap_due })
            };
            // By the text alone: rows kept for the cursor or an image do not
            // move it.
            if let (Some(offset), Some(saved)) = (line.saved, marks.saved) {
                let (row, col) = wrapped.position(offset);
                out.moved.saved = if row < used {
                    at(row, col, saved.wrap_due)
                } else {
                    // The blanks it was in take no row now.
                    let last = used - 1;
                    Some(CursorAt::edge_of(above + last, &wrapped.row(last)))
                };
            }
            if let (Some(offset), Some(cursor)) = (line.cursor, marks.cursor) {
                let (row, col) = wrapped.position(offset);
                out.moved.cursor = at(row, col, cursor.wrap_due);
                used = used.max(row + 1);
            }
            for (index, offset) in line.anchors {
                let (row, col) = wrapped.position(offset);
                out.moved.anchors.push((index, abs_line(row), col));
                used = used.max(row + 1);
            }
            // Where a prompt begins, and the first row that is part of one.
            let (mut prompts, mut first_prompt) = (Vec::new(), None);
            for prompt in line.prompts {
                let (row, _) = wrapped.position(prompt.cell_offset);
                first_prompt.get_or_insert(row);
                if prompt.semantic == SemanticPrompt::Prompt {
                    let remap = (prompt.original_abs_line, abs_line(row));
                    out.moved.prompts.push(remap);
                    prompts.push(row);
                }
            }
            let skipped = used.saturating_sub(most);
            let excess = (out.rows.len() + used).saturating_sub(most);
            out.rows.drain(..excess - skipped);
            out.dropped += excess;
            for row in skipped..used {
                // It goes on to the end of its line.
                let semantic = if prompts.binary_search(&row).is_ok() {
                    SemanticPrompt::Prompt
                } else if first_prompt.is_some_and(|first| first <= row) {
                    SemanticPrompt::PromptContinuation
                } else {
                    SemanticPrompt::Unset
                };
                out.rows.push_back(ScrollbackRow {
                    cells: wrapped.row(row),
                    wrapped: line.continues || row > 0,
                    owner: line.owner,
                    semantic,
                });
            }
        }
        if let (Some(above), Some(saved)) = (blank_above_saved, marks.saved) {
            let row = out.dropped + out.rows.len() + above;
            out.moved.saved = Some(CursorAt { row, ..saved });
        }
        out
    }
}
