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
use crate::modes::MouseTracking;
use cells::Drawing;
use cursor::{default_pen, save_cursor};

mod cells;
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
    /// While a full-screen program runs, the shell's screen behind it: its
    /// history and rows, then the cursor and pen saved on entering the
    /// alternate screen, so leaving it later (1049l) lands where it would
    /// have. Entering with 1049h saves exactly that cursor again.
    fn write_primary_behind_alternate(&self, drawing: &mut Drawing) {
        if let Some(saved) = &self.saved_behind {
            save_cursor(&self.primary, saved, &mut drawing.out);
            drawing.screen_with_history(&self.primary, saved.row);
            drawing.out.extend_from_slice(b"\x1b8\x1b[?1049h");
            default_pen(saved, &mut drawing.out);
            if saved.origin_mode {
                drawing.out.extend_from_slice(b"\x1b[?6l");
            }
        } else {
            // Entered without saving a cursor (47 or 1047): the shell
            // screen comes back, but nothing is saved for leaving.
            drawing.screen_with_history(&self.primary, self.primary.rows().saturating_sub(1));
            drawing.out.extend_from_slice(b"\x1b[?1047h");
        }
        drawing.out.extend_from_slice(b"\x1b[H\x1b[0m");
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
        let clusters = self.grapheme_width_method == GraphemeWidthMethod::Unicode;
        let out = Vec::with_capacity(lines * (grid.cols() + 16));
        let mut drawing = Drawing::new(out, clusters);
        self.write_color_overrides(&mut drawing.out);
        let on_alternate = self.active_screen() == ScreenBuffer::Alternate;
        if on_alternate {
            self.write_primary_behind_alternate(&mut drawing);
        }
        if let Some(saved) = &self.cursor.saved {
            save_cursor(grid, saved, &mut drawing.out);
        }
        if on_alternate {
            drawing.screen(grid, self.cursor.row);
        } else {
            drawing.screen_with_history(grid, self.cursor.row);
        }
        self.write_modes(&mut drawing.out);
        self.write_cursor(&mut drawing);
        drawing.set_clusters(self.modes.grapheme_cluster);
        let mut out = drawing.out;
        self.write_charsets(&mut out);
        self.write_pwd(&mut out);
        if !self.title.is_empty() {
            out.extend_from_slice(format!("\x1b]2;{}\x07", self.title).as_bytes());
        }
        out
    }
}
