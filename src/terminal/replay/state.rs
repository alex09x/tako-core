/*
 * tako — Terminal emulator
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako
 * SPDX-License-Identifier: MIT
 */

//! What programs have set besides text: colours, tab stops, modes, keyboard
//! flags, character sets and titles.

use super::designator;
use crate::charset::Charset;
use crate::kitty_keyboard::KittyKeyboardState;
use crate::modes::MouseTracking;
use crate::tabstops::TabStops;
use crate::terminal::Terminal;

fn put(out: &mut Vec<u8>, text: &str) {
    out.extend_from_slice(text.as_bytes());
}

/// The keyboard flags of a screen, each set of them on top of the one before.
pub(super) fn write_keyboard(keyboard: &KittyKeyboardState, out: &mut Vec<u8>) {
    for flags in keyboard.stack() {
        put(out, &format!("\x1b[>{}u", flags.bits()));
    }
}

impl Terminal {
    /// Palette entries a program redefined (OSC 4), and the default
    /// foreground, background and cursor colours it set (OSC 10-12).
    pub(super) fn write_color_overrides(&self, out: &mut Vec<u8>) {
        for i in 0..=255u8 {
            if self.palette.is_overridden(i) {
                let (r, g, b) = self.palette.get(i);
                put(
                    out,
                    &format!("\x1b]4;{i};rgb:{r:02x}/{g:02x}/{b:02x}\x1b\\"),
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
                put(
                    out,
                    &format!("\x1b]{code};rgb:{r:02x}/{g:02x}/{b:02x}\x1b\\"),
                );
            }
        }
    }

    /// The tab stops, if programs have changed them. The cursor is home, and
    /// goes back there.
    pub(super) fn write_tab_stops(&self, out: &mut Vec<u8>) {
        let stops = self.tabstops.stops();
        if stops == TabStops::new(stops.len()).stops() {
            return;
        }
        put(out, "\x1b[3g");
        for (col, _) in stops.iter().enumerate().filter(|(_, is_set)| **is_set) {
            put(out, &format!("\x1b[{}G\x1bH", col + 1));
        }
        out.push(b'\r');
    }

    /// The modes that change nothing of what is drawn after them.
    pub(super) fn write_modes(&self, out: &mut Vec<u8>) {
        let m = &self.modes;
        let mut set = |on: bool, default: bool, code: &str| {
            if on != default {
                put(out, &format!("\x1b[{code}{}", if on { 'h' } else { 'l' }));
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
        set(m.linefeed_mode, false, "20");
        set(m.left_right_margin_mode, false, "?69");
        let mouse = match m.mouse_tracking {
            MouseTracking::Off => None,
            MouseTracking::Normal => Some(1000),
            MouseTracking::ButtonEvent => Some(1002),
            MouseTracking::AnyEvent => Some(1003),
        };
        if let Some(code) = mouse {
            put(out, &format!("\x1b[?{code}h"));
        }
        if let Some(captured) = m.shift_capture {
            put(out, &format!("\x1b[>{}s", u8::from(captured)));
        }
        if m.modify_other_keys != 0 {
            put(out, &format!("\x1b[>4;{}m", m.modify_other_keys));
        }
        if self.checksum_ext != 0 {
            put(out, &format!("\x1b[{}#y", self.checksum_ext));
        }
    }

    /// Character sets the program designated and shifted to, so what it
    /// prints after the replay is translated as before (line drawing).
    /// The replayed cells already hold translated glyphs: this goes last.
    pub(super) fn write_charsets(&self, out: &mut Vec<u8>) {
        for (slot, charset) in [
            (b'(', self.g0),
            (b')', self.g1),
            (b'*', self.g2),
            (b'+', self.g3),
        ] {
            if charset != Charset::Ascii {
                out.extend_from_slice(&[0x1b, slot, designator(charset)]);
            }
        }
        if self.shift_out {
            out.push(0x0e);
        }
        match self.gr_slot {
            1 => put(out, "\x1b~"),
            2 => put(out, "\x1b}"),
            3 => put(out, "\x1b|"),
            _ => {}
        }
        // For one character. The set it takes is the one of that moment.
        match self.single_shift {
            None => {}
            Some(charset) if charset == self.g2 => put(out, "\x1bN"),
            Some(charset) if charset == self.g3 => put(out, "\x1bO"),
            Some(charset) => {
                let (for_one, then) = (designator(charset), designator(self.g2));
                out.extend_from_slice(&[0x1b, b'*', for_one, 0x1b, b'N', 0x1b, b'*', then]);
            }
        }
    }

    pub(super) fn write_pwd(&self, out: &mut Vec<u8>) {
        if let Some(pwd) = self.last_cwd.as_deref().filter(|p| !p.is_empty()) {
            put(out, &format!("\x1b]7;{pwd}\x1b\\"));
        }
    }

    /// The titles that programs have put aside, and the one that is shown.
    pub(super) fn write_titles(&self, out: &mut Vec<u8>) {
        let aside = self.title_stack.items();
        for title in aside {
            put(out, &format!("\x1b]2;{title}\x07\x1b[22;2t"));
        }
        if !self.title.is_empty() || !aside.is_empty() {
            put(out, &format!("\x1b]2;{}\x07", self.title));
        }
    }
}
