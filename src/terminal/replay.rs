/*
 * tako — Terminal emulator
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako
 * SPDX-License-Identifier: MIT
 */

//! The terminal as VT bytes: written to an empty terminal of the same size,
//! they bring back what this one shows (scrollback, screen, styles, modes,
//! cursor, title, working directory). A session runtime sends them to a
//! client that attaches to a running session.

use super::{GraphemeWidthMethod, ScreenBuffer, Terminal};
use crate::charset::Charset;
use crate::grid::{Cell, Color, Grid};
use crate::modes::MouseTracking;
use cursor::{default_pen, save_cursor};
use std::ops::Range;
use style::{is_blank, sgr_into, style_of};

mod cursor;
mod style;

/// The final byte that designates `charset`; None for ASCII, the default.
fn designator(charset: Charset) -> Option<u8> {
    match charset {
        Charset::Ascii => None,
        Charset::DecSpecialGraphics => Some(b'0'),
        Charset::British => Some(b'A'),
    }
}

impl Terminal {
    /// One row of cells as styled text. `keep_trailing` keeps the blanks at
    /// the end (a soft-wrapped row needs its full width). A row that
    /// `continues` the one before it is never empty: the destination leaves
    /// that one only with the next character.
    /// `grid` is the screen the cells belong to (it holds their graphemes),
    /// `col` the column of the destination's cursor.
    fn styled_cells(
        grid: &Grid,
        cells: &[Cell],
        continues: bool,
        keep_trailing: bool,
        col: &mut usize,
        out: &mut Vec<u8>,
    ) {
        let end = if keep_trailing {
            cells.len()
        } else {
            cells
                .iter()
                .rposition(|c| !is_blank(c) && !c.is_wide_spacer)
                .map_or(usize::from(continues).min(cells.len()), |i| i + 1)
        };
        // Without its second cell in a row of one.
        let lone = matches!(cells, [wide] if grid.cell_is_wide(wide));
        let (cols, mut at) = (grid.cols(), *col);
        let mut last = None;
        for (index, cell) in cells[..end].iter().enumerate() {
            if cell.is_wide_spacer {
                at += 1;
                continue;
            }
            let mut leaves_color = false;
            if at + 1 >= cols {
                let second = cells.get(index + 1).is_some_and(|c| c.is_wide_spacer);
                let width = 1 + usize::from(second || lone);
                if at + width > cols {
                    // If the screen has to scroll for the new row, all of it
                    // gets the background of its first character.
                    leaves_color = cell.bg != Color::Default && width < cols;
                    at = 0;
                }
            }
            at += 1;
            let style = style_of(cell);
            if last != Some(style) {
                sgr_into(out, style);
                last = Some(style);
            }
            let ch = if cell.char == '\0' { ' ' } else { cell.char };
            if ch.is_ascii() {
                out.push(ch as u8);
            } else {
                out.extend_from_slice(ch.encode_utf8(&mut [0u8; 4]).as_bytes());
            }
            if cell.grapheme != 0 {
                out.extend_from_slice(grid.grapheme(cell).as_bytes());
            }
            if leaves_color {
                out.extend_from_slice(b"\x1b[0m\x1b[K");
                last = None;
            }
        }
        if last.is_some() {
            out.extend_from_slice(b"\x1b[0m");
        }
        *col = at + usize::from(lone);
    }

    /// Rows of the history and the screen, counted from the oldest one, with
    /// a line break between those that do not wrap.
    fn rows_text(grid: &Grid, rows: Range<usize>, out: &mut Vec<u8>) {
        let mut col = 0;
        for index in rows.clone() {
            let continues = index > rows.start && grid.retained_row(index).1;
            if index > rows.start && !continues {
                out.extend_from_slice(b"\r\n");
                col = 0;
            }
            let (cells, goes_on) = grid.line_part(index);
            Self::styled_cells(grid, cells, continues, goes_on, &mut col, out);
        }
    }

    /// The live screen (wherever the viewport is scrolled).
    /// `cursor_row` is where that screen's cursor is: the rows down to it are
    /// written even when blank, so the cursor can be placed there. So is a
    /// blank row that continues a line.
    fn screen_text(grid: &Grid, cursor_row: usize, out: &mut Vec<u8>) {
        let used = |&row: &usize| {
            grid.is_line_wrapped(row) || grid.row_cells(row).iter().any(|c| !is_blank(c))
        };
        let last = (0..grid.rows()).rev().find(used).unwrap_or(0);
        let last = last.max(cursor_row.min(grid.rows().saturating_sub(1)));
        let first = grid.scrollback_len();
        Self::rows_text(grid, first..first + last + 1, out);
    }

    /// A screen's history then its rows, as a fresh destination screen
    /// receives them: the newest history lines are scrolled off (a scroll
    /// keeps them in scrollback on every terminal, an erase only on some),
    /// then the rows are drawn from home.
    fn screen_with_history(grid: &Grid, cursor_row: usize, out: &mut Vec<u8>) {
        let (history, rows) = (grid.scrollback_len(), grid.rows());
        if history > 0 {
            // Rows of the screen that continue the last history line are
            // written with it too: the destination knows them for one line
            // only if it has wrapped it. If the history keeps some of that
            // line at another width, it would wrap in other places.
            let mut line = (0..history).rev().map(|index| grid.retained_row(index));
            let same_width = loop {
                match line.next() {
                    Some((cells, _)) if cells.len() != grid.cols() => break false,
                    Some((_, true)) => {}
                    _ => break true,
                }
            };
            let continues = |&row: &usize| same_width && grid.is_line_wrapped(row);
            let joined = (0..rows).take_while(continues).count();
            Self::rows_text(grid, 0..history + joined, out);
            out.extend_from_slice(&b"\r\n".repeat(rows - joined));
            out.extend_from_slice(b"\x1b[H\x1b[0m");
        }
        Self::screen_text(grid, cursor_row, out);
    }

    /// While a full-screen program runs, the shell's screen behind it: its
    /// history and rows, then the cursor and pen saved on entering the
    /// alternate screen, so leaving it later (1049l) lands where it would
    /// have. Entering with 1049h saves exactly that cursor again.
    fn write_primary_behind_alternate(&self, out: &mut Vec<u8>) {
        if let Some(saved) = &self.saved_behind {
            save_cursor(&self.primary, saved, out);
            Self::screen_with_history(&self.primary, saved.row, out);
            out.extend_from_slice(b"\x1b8\x1b[?1049h");
            default_pen(saved, out);
            if saved.origin_mode {
                out.extend_from_slice(b"\x1b[?6l");
            }
        } else {
            // Entered without saving a cursor (47 or 1047): the shell
            // screen comes back, but nothing is saved for leaving.
            Self::screen_with_history(&self.primary, self.primary.rows().saturating_sub(1), out);
            out.extend_from_slice(b"\x1b[?1047h");
        }
        out.extend_from_slice(b"\x1b[H\x1b[0m");
    }

    fn write_modes(&self, out: &mut Vec<u8>) {
        let m = &self.modes;
        let mut set = |on: bool, default: bool, code: &str| {
            if on != default {
                out.extend_from_slice(
                    format!("\x1b[{code}{}", if on { 'h' } else { 'l' }).as_bytes(),
                );
            }
        };
        set(m.cursor_key_app_mode, false, "?1");
        set(m.reverse_wrap, false, "?45");
        set(m.reverse_wrap_extended, false, "?1045");
        set(m.mouse_utf8, false, "?1005");
        set(m.mouse_sgr, false, "?1006");
        set(m.focus_events, false, "?1004");
        set(m.bracketed_paste, false, "?2004");
        set(m.alternate_scroll, true, "?1007");
        set(m.color_scheme_updates, false, "?2031");
        set(m.insert, false, "4");
        set(m.linefeed_mode, false, "20");
        set(m.left_right_margin_mode, false, "?69");
        let mouse = match m.mouse_tracking {
            MouseTracking::Off => None,
            MouseTracking::Normal => Some(1000),
            MouseTracking::ButtonEvent => Some(1002),
            MouseTracking::AnyEvent => Some(1003),
        };
        if let Some(code) = mouse {
            out.extend_from_slice(format!("\x1b[?{code}h").as_bytes());
        }
        if m.modify_other_keys != 0 {
            out.extend_from_slice(format!("\x1b[>4;{}m", m.modify_other_keys).as_bytes());
        }
    }

    /// Character sets the program designated and shifted to, so what it
    /// prints after the replay is translated as before (line drawing).
    /// The replayed cells already hold translated glyphs: this goes last.
    fn write_charsets(&self, out: &mut Vec<u8>) {
        for (slot, charset) in [
            (b'(', self.g0),
            (b')', self.g1),
            (b'*', self.g2),
            (b'+', self.g3),
        ] {
            if let Some(fin) = designator(charset) {
                out.extend_from_slice(&[0x1b, slot, fin]);
            }
        }
        if self.shift_out {
            out.push(0x0e);
        }
        match self.gr_slot {
            1 => out.extend_from_slice(b"\x1b~"),
            2 => out.extend_from_slice(b"\x1b}"),
            3 => out.extend_from_slice(b"\x1b|"),
            _ => {}
        }
    }

    /// Palette entries a program redefined (OSC 4), and the default
    /// foreground, background and cursor colours it set (OSC 10-12).
    fn write_color_overrides(&self, out: &mut Vec<u8>) {
        for i in 0..=255u8 {
            if self.palette.is_overridden(i) {
                let (r, g, b) = self.palette.get(i);
                out.extend_from_slice(
                    format!("\x1b]4;{i};rgb:{r:02x}/{g:02x}/{b:02x}\x1b\\").as_bytes(),
                );
            }
        }
        let overrides = [
            (10, self.palette.fg_overridden(), self.default_fg),
            (11, self.palette.bg_overridden(), self.default_bg),
            (12, self.palette.cursor_overridden(), self.cursor_color),
        ];
        for (code, overridden, color) in overrides {
            if let (true, Some((r, g, b))) = (overridden, color) {
                out.extend_from_slice(
                    format!("\x1b]{code};rgb:{r:02x}/{g:02x}/{b:02x}\x1b\\").as_bytes(),
                );
            }
        }
    }

    fn write_pwd(&self, out: &mut Vec<u8>) {
        if let Some(pwd) = self.last_cwd.as_deref().filter(|p| !p.is_empty()) {
            out.extend_from_slice(format!("\x1b]7;{pwd}\x1b\\").as_bytes());
        }
    }

    /// The working directory the program last reported (OSC 7), as sent.
    pub fn working_directory(&self) -> Option<&str> {
        self.last_cwd.as_deref()
    }

    /// The bytes that restore this terminal on an empty one of the same size.
    /// Synchronized output is left out: it belongs to the client a program
    /// was drawing for.
    pub fn replay_state(&self) -> Vec<u8> {
        let grid = self.active_grid();
        let lines = grid.scrollback_len() + grid.rows();
        let mut out = Vec::with_capacity(lines * (grid.cols() + 16));
        self.write_color_overrides(&mut out);
        // Cluster widths decide where every later cell lands: set them first.
        let cluster_default = self.grapheme_width_method == GraphemeWidthMethod::Unicode;
        if self.modes.grapheme_cluster != cluster_default {
            out.extend_from_slice(if self.modes.grapheme_cluster {
                b"\x1b[?2027h"
            } else {
                b"\x1b[?2027l"
            });
        }
        let on_alternate = self.active_screen() == ScreenBuffer::Alternate;
        if on_alternate {
            self.write_primary_behind_alternate(&mut out);
        }
        if let Some(saved) = &self.cursor.saved {
            save_cursor(grid, saved, &mut out);
        }
        if on_alternate {
            Self::screen_text(grid, self.cursor.row, &mut out);
        } else {
            Self::screen_with_history(grid, self.cursor.row, &mut out);
        }
        self.write_modes(&mut out);
        self.write_cursor(&mut out);
        self.write_charsets(&mut out);
        self.write_pwd(&mut out);
        if !self.title.is_empty() {
            out.extend_from_slice(format!("\x1b]2;{}\x07", self.title).as_bytes());
        }
        out
    }
}
