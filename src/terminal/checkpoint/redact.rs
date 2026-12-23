/*
 * tako — Terminal emulator
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako
 * SPDX-License-Identifier: MIT
 */

//! Takes the secrets out of a checkpoint that a host stores.

use std::ops::Range;

use super::api::{declared_version, export_version};
use super::decode::import;
use super::types::{CheckpointError, MIN_EXPORT_VERSION};
use crate::grid::Grid;
use crate::parser::Parser;
use crate::terminal::Terminal;

/// Tells which parts of a text are secret.
pub(crate) type Find<'f> = dyn FnMut(&str) -> Vec<Range<usize>> + 'f;

/// See [`Terminal::redact_checkpoint`].
pub(crate) fn redact(data: &[u8], find: &mut Find<'_>) -> Result<Vec<u8>, CheckpointError> {
    let mut term = import(data)?;
    term.redact(find);
    export_version(&term, declared_version(data).max(MIN_EXPORT_VERSION), 0)
}

impl Terminal {
    /// Whatever in a checkpoint has text of a program or of the host is here.
    fn redact(&mut self, find: &mut Find<'_>) {
        redact_lines(&mut self.primary, find);
        redact_lines(&mut self.alternate, find);

        let host = [&mut self.answerback, &mut self.xtversion];
        let titles = std::iter::once(&mut self.title).chain(self.title_stack.items_mut());
        let others = self.links.targets.iter_mut().chain(&mut self.last_cwd);
        for text in host.into_iter().chain(titles).chain(others) {
            redact_text(text, find);
        }
        self.commands.for_each_text(|text| redact_text(text, find));

        // With stars, two names could become the same one. A link can do
        // without its name, and the state of a program goes with it.
        self.links.names.retain(|named, _| {
            let name = named.split(';').next().unwrap_or_default();
            let (_, name) = name.split_once('=').unwrap_or_default();
            secrets(name, find).is_empty()
        });
        self.program_status.records.retain(|id, record| {
            for text in record.title.iter_mut().chain(&mut record.msg) {
                redact_text(text, find);
            }
            let app = record.app.as_deref().unwrap_or_default();
            secrets(id, find).is_empty() && secrets(app, find).is_empty()
        });

        // What has come only in part cannot be searched, and neither can the
        // one character that REP would print again.
        self.last_printed_char = None;
        self.parser = Parser::new();
        self.dcs = None;
        self.dcs_buf = Vec::new();
    }
}

/// The parts of `text` that `find` finds, in order and apart from each other.
fn secrets(text: &str, find: &mut Find<'_>) -> Vec<Range<usize>> {
    if text.is_empty() {
        return Vec::new();
    }
    let mut found = find(text);
    found.retain(|part| part.start < part.end.min(text.len()));
    found.sort_unstable_by_key(|part| part.start);
    found.dedup_by(|next, last| {
        let joined = next.start <= last.end;
        if joined {
            last.end = last.end.max(next.end);
        }
        joined
    });
    found
}

/// For the pieces of a text, one after the other: whether a secret has any
/// part of it.
fn are_secret(
    secrets: &[Range<usize>],
    pieces: impl Iterator<Item = Range<usize>>,
) -> impl Iterator<Item = bool> {
    let mut rest = secrets.iter().peekable();
    pieces.map(move |piece| {
        while rest.next_if(|secret| secret.end <= piece.start).is_some() {}
        rest.peek().is_some_and(|secret| secret.start < piece.end)
    })
}

/// Puts a star in the place of every character that is secret.
fn redact_text(text: &mut String, find: &mut Find<'_>) {
    let secrets = secrets(text, find);
    if secrets.is_empty() {
        return;
    }
    let pieces = text.char_indices().map(|(at, c)| at..at + c.len_utf8());
    let hits = are_secret(&secrets, pieces);
    let redacted = text.chars().zip(hits);
    *text = redacted.map(|(c, hit)| if hit { '*' } else { c }).collect();
}

/// The same for all lines of a screen and of its history. A line goes on over
/// the rows that it is wrapped to, and so can a secret.
fn redact_lines(grid: &mut Grid, find: &mut Find<'_>) {
    let rows = grid.retained_rows();
    let mut text = String::new();
    // Where the text of a cell begins, and where the cell is.
    let mut cells = Vec::new();
    // How many cells and how much text there are up to the last one that
    // something was printed in, be it a blank.
    let mut printed = (0, 0);
    for row in 0..rows {
        for (col, cell) in grid.retained_row(row).0.iter().enumerate() {
            if !cell.is_wide_spacer && !cell.is_wide_spacer_head {
                cells.push((text.len(), row, col));
                grid.push_cell_text(&mut text, cell);
                if cell.char != '\0' {
                    printed = (cells.len(), text.len());
                }
            }
        }
        if row + 1 < rows && grid.retained_row(row + 1).1 {
            continue;
        }
        let (count, end) = std::mem::take(&mut printed);
        if count > 0 {
            cells.truncate(count);
            text.truncate(end);
            text.push('\n');
            let secrets = secrets(&text, find);
            let ends = cells.iter().skip(1).map(|&(start, ..)| start);
            let ends = ends.chain([end]);
            let pieces = cells.iter().zip(ends).map(|(cell, end)| cell.0..end);
            for (&(_, row, col), hit) in cells.iter().zip(are_secret(&secrets, pieces)) {
                if hit {
                    redact_cell(grid, row, col);
                }
            }
        }
        text.clear();
        cells.clear();
    }
}

/// Leaves the cell its colours and its width. A wide character that has had no
/// room has left a cell empty before it, also if U+FE0E has made it narrow
/// since. Its star has to be like it, or that cell would be text in a window of
/// another size.
fn redact_cell(grid: &mut Grid, row: usize, col: usize) {
    let cell = &grid.retained_row(row).0[col];
    let (is_wide, is_narrowed) = (grid.cell_is_wide(cell), grid.is_narrowed(cell));
    let text = if is_narrowed {
        grid.intern_grapheme("\u{fe0e}", false)
    } else {
        0
    };
    let star = match text {
        0 if is_wide => '＊',
        0 => '*',
        _ => '⭐',
    };
    let history = grid.scrollback_len();
    let cells = match row.checked_sub(history) {
        Some(row) => grid.row_slice_mut(row),
        None => &mut grid.scrollback[row].cells,
    };
    (cells[col].char, cells[col].grapheme) = (star, text);
}
