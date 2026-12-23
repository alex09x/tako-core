/*
 * tako — Terminal emulator
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako
 * SPDX-License-Identifier: MIT
 */

use super::reflow_line::is_blank;
use super::types::{Cell, Grid};

/// Where a cursor is, and whether the next character begins a new row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CursorAt {
    pub(crate) row: usize,
    pub(crate) col: usize,
    pub(crate) wrap_due: bool,
}

impl CursorAt {
    /// At the edge of a row: on the blank there, or behind the text. A cursor
    /// from blanks after this row that are gone overwrites nothing there.
    pub(super) fn edge_of(row: usize, cells: &[Cell]) -> Self {
        Self {
            row,
            col: cells.len().saturating_sub(1),
            wrap_due: cells.last().is_some_and(|cell| !is_blank(cell)),
        }
    }
}

/// What a resize has to keep with its text.
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct Marks<'a> {
    /// The cursor. The screen stays around it: blank rows down to it are kept,
    /// and from the last row it brings back rows of the history.
    pub(crate) cursor: Option<CursorAt>,
    /// One that was saved. It only goes where its text goes: programs save a
    /// cursor and forget it, so nothing is kept for its sake.
    pub(crate) saved: Option<CursorAt>,
    /// The absolute lines and the columns of images.
    pub(crate) anchors: &'a [(u64, usize)],
}

impl Marks<'_> {
    pub(super) fn map(self, place: impl Fn(CursorAt) -> CursorAt) -> Self {
        Self {
            cursor: self.cursor.map(&place),
            saved: self.saved.map(&place),
            ..self
        }
    }
}

/// Where a resize has put them.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Moved {
    pub(crate) cursor: Option<CursorAt>,
    pub(crate) saved: Option<CursorAt>,
    /// The old and the new absolute line of each prompt.
    pub(crate) prompts: Vec<(u64, u64)>,
    /// The index of each image, its absolute line and its column.
    pub(crate) anchors: Vec<(usize, u64, usize)>,
}

impl From<Marks<'_>> for Moved {
    fn from(Marks { cursor, saved, .. }: Marks<'_>) -> Self {
        Self {
            cursor,
            saved,
            ..Self::default()
        }
    }
}

impl Grid {
    /// Cursors from outside can be anywhere.
    pub(crate) fn cursor_on_screen(&self, at: CursorAt) -> CursorAt {
        let row = at.row.min(self.rows - 1);
        let col = at.col.min(self.cols - 1);
        CursorAt { row, col, ..at }
    }

    /// The place in the text. A wrap can be due in a cell where none ends: a
    /// wide character had no room there. The next one goes where that one is.
    pub(crate) fn cursor_in_text(&self, at: CursorAt) -> CursorAt {
        let (part, _) = self.line_part(self.scrollback.len() + at.row);
        if at.wrap_due && at.col >= part.len() {
            return CursorAt {
                row: at.row + 1,
                col: 0,
                wrap_due: false,
            };
        }
        at
    }

    /// Both cursors on the screen after a resize that took them to rows
    /// counted from `above` rows higher: these went to the history.
    pub(super) fn settle(&self, moved: Moved, above: usize) -> Moved {
        let on_screen = |at| self.settle_cursor(at, above);
        Moved {
            cursor: moved.cursor.map(on_screen),
            saved: moved.saved.map(on_screen),
            ..moved
        }
    }

    /// A wrap that was due stays so at the edge. Anywhere else text goes on
    /// after its last character, as upstream has it.
    pub(crate) fn settle_cursor(&self, at: CursorAt, above: usize) -> CursorAt {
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
}
