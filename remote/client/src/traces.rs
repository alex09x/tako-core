/*
 * tako-core — remote terminal sessions
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako-core
 * SPDX-License-Identifier: MIT
 */

//! What a session leaves behind in the terminal that shows it, and what
//! undoes that. Most modes are off in a shell and can be turned off whatever
//! the session did. For the rest its output has to be followed.
use std::collections::BTreeSet;

/// The margins. The cursor stays, and so does the line that the next character
/// goes to: a new one, if the last one is full.
const MARGINS: &str = "\x1b7\x1b[r\x1b8";
/// The pen, an open link, the character sets and the modes of the screen, the
/// keyboard and the mouse. The cursor that is saved in the end has none of it.
const MODES: &str = "\x1b[>4m\x1b[m\x1b[0\"q\x0f\x1b(B\x1b)B\x1b*B\x1b+B\
    \x1b]8;;\x1b\\\x1b[4;20l\x1b>\x1b[?1;5;45;69;1045l\x1b[?7;25h\
    \x1b[?9;1000;1002;1003;1004;1005;1006;1015;1016;2004;2026;2031;2048l\x1b7";

const BEL: u8 = 0x07;
const CAN: u8 = 0x18;
const SUB: u8 = 0x1a;
const ESC: u8 = 0x1b;
/// What begins a string: a command (`]`), an image and more. None of it is
/// printed, and something that is no part of it has to end it.
const STRINGS: &[u8] = b"]PX^_";
/// Longer than a command that sets all 256 colors. Of an even longer one only
/// the beginning counts.
const MOST: usize = 8192;

/// What a full reset ends.
#[derive(Clone, Debug, Default, PartialEq)]
struct Now {
    /// The mode that has brought the alternate screen, while it is shown.
    alternate: Option<u16>,
    /// How many sets of keyboard flags the session has on the stack of the
    /// main screen and on that of the alternate one.
    keys: [u16; 2],
    /// Rows count from the top margin. A saved cursor brings this back, and
    /// each screen has its own.
    origin: bool,
    saved: [bool; 2],
    /// The cursor of the main screen is saved, and has not been taken back.
    away: bool,
    /// `CSI s` sets margins and saves nothing.
    sides: bool,
    /// The wheel does nothing on the alternate screen.
    wheel_off: bool,
    blinks: bool,
    /// The next character can still be one of another set.
    shift: bool,
}

impl Now {
    fn screen(&self) -> usize {
        usize::from(self.alternate.is_some())
    }

    fn save(&mut self) {
        let screen = self.screen();
        self.saved[screen] = self.origin;
        self.away |= screen == 0;
    }

    fn restore(&mut self) {
        let screen = self.screen();
        self.origin = self.saved[screen];
        self.away &= screen != 0;
    }

    fn mode(&mut self, number: u16, on: bool) {
        match (number, on) {
            (6, _) => self.origin = on,
            (12, _) => self.blinks = on,
            (69, _) => self.sides = on,
            (1007, _) => self.wheel_off = !on,
            (1048, true) => self.save(),
            (1048, false) => self.restore(),
            (47 | 1047 | 1049, true) if self.alternate.is_none() => {
                if number == 1049 {
                    self.save();
                }
                self.alternate = Some(number);
            }
            (47 | 1047 | 1049, false) if self.alternate.is_some() => {
                self.alternate = None;
                if number == 1049 {
                    self.restore();
                }
            }
            _ => {}
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Traces {
    now: Now,
    // From here on: what the session has changed at any time. The user may
    // have chosen something else before, so it is reset only then.
    shift_with_mouse: bool,
    tabs: bool,
    shape: bool,
    progress: bool,
    /// The colors of text, background, cursor and more, by their commands.
    colors: BTreeSet<u8>,
    palette: BTreeSet<u8>,
    /// A sequence that has begun, with its `ESC`, or nothing.
    open: Vec<u8>,
}

impl Traces {
    /// Takes in the next part of the output, which can end anywhere.
    pub(crate) fn follow(&mut self, output: &[u8]) {
        let mut rest = output;
        while !rest.is_empty() {
            if self.open.is_empty() {
                let at = rest.iter().position(|byte| *byte == ESC);
                let mut text = rest[..at.unwrap_or(rest.len())].iter();
                self.now.shift = self.now.shift && !text.any(|byte| letter(*byte));
                let Some(at) = at else { return };
                self.open.push(ESC);
                rest = &rest[at + 1..];
                continue;
            }
            let first = self.open.get(1).copied();
            let string = first.is_some_and(|byte| STRINGS.contains(&byte));
            if string {
                // It can be long: everything up to a byte that may end it.
                let last = |byte: &u8| matches!(*byte, BEL | CAN | SUB | ESC);
                let at = rest.iter().position(last).unwrap_or(rest.len());
                let text = rest[..at].iter().filter(|byte| **byte >= b' ');
                self.open.extend(text.take(MOST - self.open.len()));
                rest = &rest[at..];
            }
            let Some((&byte, after)) = rest.split_first() else {
                return;
            };
            rest = after;
            match byte {
                CAN | SUB => self.open.clear(),
                ESC => {
                    if string {
                        self.whole();
                    }
                    self.open.clear();
                    self.open.push(ESC);
                }
                BEL if first == Some(b']') => self.whole(),
                0..0x20 => {}
                _ => {
                    let whole = ends(first, byte);
                    if self.open.len() < MOST {
                        self.open.push(byte);
                    }
                    if whole {
                        self.whole();
                    }
                }
            }
        }
    }

    /// The sequence that has begun is over.
    fn whole(&mut self) {
        let mut open = std::mem::take(&mut self.open);
        self.note(&open[1..]);
        open.clear();
        self.open = open;
    }

    fn note(&mut self, sequence: &[u8]) {
        match sequence {
            b"H" => self.tabs = true,
            b"7" => self.now.save(),
            b"8" => self.now.restore(),
            b"N" | b"O" => self.now.shift = true,
            // A full reset. For what the user had chosen it is too late.
            b"c" => self.now = Now::default(),
            [b'[', control @ .., last] => self.control(control, *last),
            [b']', command @ ..] => self.command(command),
            _ => {}
        }
    }

    fn control(&mut self, control: &[u8], last: u8) {
        let Ok(text) = std::str::from_utf8(control) else {
            return;
        };
        let numbers = text.trim_start_matches(['<', '=', '>', '?']);
        let kind = &text[..text.len() - numbers.len()];
        let numbers = numbers.split(';').map(|n| n.parse().unwrap_or(0));
        let first: u16 = numbers.clone().next().unwrap_or(0);
        let screen = self.now.screen();
        let keys = &mut self.now.keys[screen];
        match (kind, last) {
            ("?", b'h' | b'l') => numbers.for_each(|n| self.now.mode(n, last == b'h')),
            (">", b'u') => *keys = keys.saturating_add(1),
            ("<", b'u') => *keys = keys.saturating_sub(first.max(1)),
            // Changes the last set, and makes one if there is none.
            ("=", b'u') => *keys = (*keys).max(1),
            (">", b's') => self.shift_with_mouse = true,
            ("", b's') if !self.now.sides => self.now.save(),
            ("", b'u') => self.now.restore(),
            ("", b'g') => self.tabs = true,
            ("", b'q') if text.ends_with(' ') => self.shape = true,
            // A soft reset forgets the cursor that is saved on this screen,
            // and ends the margins on the sides with their mode.
            ("", b'p') if text.ends_with('!') => {
                self.now.origin = false;
                self.now.sides = false;
                self.now.save();
                self.now.restore();
            }
            _ => {}
        }
    }

    fn command(&mut self, command: &[u8]) {
        let mut parts = command.split(|byte| *byte == b';');
        let number = |part: &[u8]| std::str::from_utf8(part).ok()?.parse::<u8>().ok();
        // With "?" in the place of a color a program only asks for it.
        match parts.next().and_then(number) {
            Some(4) => {
                while let (Some(index), Some(color)) = (parts.next(), parts.next()) {
                    if color != b"?" {
                        self.palette.extend(number(index));
                    }
                }
            }
            Some(first @ 10..=19) => {
                let set = (first..=19).zip(parts).filter(|(_, color)| *color != b"?");
                self.colors.extend(set.map(|(number, _)| number));
            }
            Some(9) => self.progress |= parts.next() == Some(b"4"),
            _ => {}
        }
    }

    /// A screen that the program has to itself is shown.
    pub(crate) fn on_alternate(&self) -> bool {
        self.now.alternate.is_some()
    }

    /// What brings the terminal back. After a failure (`stays`) the screen of
    /// the program is still shown.
    pub(crate) fn undo(&self, stays: bool) -> String {
        let pop = |sets: u16| match sets {
            0 => String::new(),
            sets => format!("\x1b[<{sets}u"),
        };
        let now = &self.now;
        let [main, other] = now.keys.map(pop);
        // Mode 1049 saves the cursor and takes it back. A program that uses
        // one of the others does that by itself.
        let cursor = match now.alternate {
            Some(47 | 1047) if now.away => "\x1b8",
            _ => "",
        };
        let screens = match (now.alternate, stays) {
            (Some(mode), false) => format!("{other}\x1b[?{mode}l{cursor}{main}"),
            (Some(_), true) if !main.is_empty() => format!("{other}\x1b[?47l{main}\x1b[?47h"),
            (None, _) if !other.is_empty() => format!("{main}\x1b[?47h{other}\x1b[?47l"),
            _ => main + &other,
        };
        // First the end of a sequence that was cut off.
        let mut all = format!("\x18{screens}");
        let mut then = self.clone();
        then.follow(all.as_bytes());
        for (needed, text) in [
            // The only way to do this that leaves the cursor where it is. After
            // a full row the next character does not go to a new one then.
            (then.now.origin, "\x1b[!p"),
            (true, MARGINS),
            (true, MODES),
            // The sets are ASCII by now. A shell that begins with a line sign
            // gets a letter for it. To print something here could cost text.
            (now.shift, "\x1bN"),
            (now.blinks, "\x1b[?12l"),
            (now.wheel_off, "\x1b[?1007h"),
            (self.shift_with_mouse, "\x1b[>0s"),
            (self.tabs, "\x1b[?5W"),
            (self.shape, "\x1b[0 q"),
            (self.progress, "\x1b]9;4;0\x1b\\"),
        ] {
            if needed {
                all += text;
            }
        }
        for index in &self.palette {
            all += &format!("\x1b]104;{index}\x1b\\");
        }
        for number in &self.colors {
            all += &format!("\x1b]{}\x1b\\", 100 + number);
        }
        all
    }
}

/// Whether `byte` surely begins a character of its own: any printed one of
/// ASCII, or a Latin, Greek, Cyrillic or Chinese letter. Anything else may be
/// an accent, which is a part of the character before.
fn letter(byte: u8) -> bool {
    matches!(byte, b' '..0x7f | 0xc3..=0xcb | 0xce..=0xd1 | 0xe4..=0xe9)
}

/// Whether `byte` is the last one of a sequence with this `first` one. A byte
/// that cannot be in it ends it as well, and then it means nothing.
fn ends(first: Option<u8>, byte: u8) -> bool {
    match first {
        None => byte != b'[' && byte >= 0x30 && !STRINGS.contains(&byte),
        Some(b'[') => byte >= 0x40,
        Some(_) => byte >= 0x30,
    }
}

#[cfg(test)]
#[path = "traces_tests.rs"]
mod tests;
