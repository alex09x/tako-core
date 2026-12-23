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
//! they bring back what this one shows and all that the next output or the
//! next key depends on. A session runtime sends them to a client that attaches
//! to a running session. Left out: images, the shell's marks of its commands,
//! and the alternate screen while the shell's is shown. Links have a limit, for
//! each run of cells names the target again.

use super::{ScreenBuffer, Terminal};
use crate::charset::Charset;
use cells::Drawing;
use cursor::{default_pen, save_cursor};
use state::write_keyboard;

mod cells;
mod cursor;
mod pen;
mod state;
mod style;

/// The final byte that designates `charset`.
fn designator(charset: Charset) -> u8 {
    match charset {
        Charset::Ascii => b'B',
        Charset::DecSpecialGraphics => b'0',
        Charset::British => b'A',
    }
}

impl Terminal {
    /// While a full-screen program runs, the shell's screen behind it: its
    /// history and rows, then the cursor and pen saved on entering the
    /// alternate screen, so leaving it later (1049l) lands where it would
    /// have. Entering with 1049h saves exactly that cursor again.
    fn write_primary_behind_alternate(&self, drawing: &mut Drawing) {
        write_keyboard(&self.kitty_keyboard_behind, &mut drawing.out);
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
        let out = Vec::with_capacity(lines * (grid.cols() + 16));
        let mut drawing = Drawing::new(self, out);
        self.write_color_overrides(&mut drawing.out);
        self.write_tab_stops(&mut drawing.out);
        let on_alternate = self.active_screen() == ScreenBuffer::Alternate;
        if on_alternate {
            self.write_primary_behind_alternate(&mut drawing);
        }
        write_keyboard(&self.kitty_keyboard, &mut drawing.out);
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
        self.write_pwd(&mut out);
        self.write_titles(&mut out);
        self.write_charsets(&mut out);
        out
    }
}
