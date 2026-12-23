/*
 * tako — Terminal emulator
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako
 * SPDX-License-Identifier: MIT
 */

use super::types::{Cell, Grid};

/// Nothing is written in this cell, though it can have a background.
pub(super) fn is_blank(cell: &Cell) -> bool {
    cell.char == '\0'
}

/// One line wrapped at some width.
pub(super) struct WrappedLine<'a> {
    line: &'a [Cell],
    cols: usize,
    /// The cell of the line each row begins with.
    starts: Vec<usize>,
}

impl<'a> WrappedLine<'a> {
    pub(super) fn new(line: &'a [Cell], cols: usize) -> Self {
        let mut starts = vec![0];
        let mut start = 0;
        loop {
            let (end, splits) = Self::row_end(line, start, cols);
            start = end + usize::from(splits && cols == 1);
            if start >= line.len() {
                return Self { line, cols, starts };
            }
            starts.push(start);
        }
    }

    /// Where the row that begins with cell `start` ends, and whether that is
    /// inside a wide character. The whole character goes to the next row then.
    /// In a row of one cell it stays without the second one.
    fn row_end(line: &[Cell], start: usize, cols: usize) -> (usize, bool) {
        let end = line.len().min(start + cols);
        let splits = line.get(end).is_some_and(|cell| cell.is_wide_spacer);
        (end - usize::from(splits && cols > 1), splits)
    }

    /// The row and column of a cell of the line.
    pub(super) fn position(&self, offset: usize) -> (usize, usize) {
        let row = self.starts.partition_point(|&start| start <= offset) - 1;
        (row, (offset - self.starts[row]).min(self.cols - 1))
    }

    pub(super) fn row(&self, row: usize) -> Vec<Cell> {
        let start = self.starts[row];
        let (end, splits) = Self::row_end(self.line, start, self.cols);
        let mut cells = Vec::with_capacity(self.cols);
        cells.extend_from_slice(&self.line[start..end]);
        if splits && self.cols > 1 {
            let wide = &self.line[end];
            cells.push(Cell {
                char: ' ',
                is_wide_spacer_head: true,
                bg: wide.bg,
                hyperlink: wide.hyperlink,
                protected: wide.protected,
                ..Cell::default()
            });
        }
        cells.resize(self.cols, Cell::default());
        cells
    }
}

impl Grid {
    /// The part of a line in row `index` of the retained rows, and whether the
    /// line goes on in the next one. The cell a wide character left empty at
    /// the edge is no part of it, as long as that character begins the next
    /// row: it leaves one again wherever it does not fit.
    pub(crate) fn line_part(&self, index: usize) -> (&[Cell], bool) {
        let (cells, _) = self.retained_row(index);
        let next = (index + 1 < self.retained_rows()).then(|| self.retained_row(index + 1));
        let Some((next, true)) = next else {
            return (cells, false);
        };
        let wide = next.first().is_some_and(|cell| self.cell_is_wide(cell));
        match cells.split_last() {
            Some((last, rest)) if wide && last.is_wide_spacer_head => (rest, true),
            _ => (cells, true),
        }
    }
}
