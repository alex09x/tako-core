/*
 * tako-session — session runtime for Tako
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako-core
 * SPDX-License-Identifier: MIT
 */

//! The session's screen: what the program prints goes in, and what a client
//! needs to show the same comes out.

use super::Daemon;
use crate::pty_text::{rewrite_prompt_redraw, without_titles};
use std::borrow::Cow;

/// Program output that the screen has taken.
pub struct Fed<'a> {
    /// The replies to the queries in it, for the caller to send or to leave
    /// to a client's terminal (see `answers_queries`).
    pub replies: Vec<u8>,
    /// The output for the clients.
    pub shown: Cow<'a, [u8]>,
}

impl Daemon {
    /// Feeds program output to the screen. The parser keeps its state between
    /// calls: a query split between two reads still gets its answer.
    pub fn feed<'a>(&mut self, bytes: &'a [u8]) -> Fed<'a> {
        let shown = self.draw(bytes);
        self.unfinished.follow(bytes, self.term.is_at_rest());
        let replies = without_titles(self.term.take_output());
        let _ = self.term.take_events();
        self.set_pwd();
        self.has_pty_output = true;
        Fed { replies, shown }
    }

    /// After a full reset (`ESC c`) every terminal has its own default for
    /// mode 2027, by which it joins characters. The clients get the session's
    /// right behind the reset: the text that follows takes the same cells.
    fn draw<'a>(&mut self, bytes: &'a [u8]) -> Cow<'a, [u8]> {
        let mut shown = Vec::new();
        let mut rest = bytes;
        while let Some(end) = self.term.feed_to_reset(rest) {
            let (reset, after) = rest.split_at(end);
            let joins = self.term.modes().grapheme_cluster;
            shown.extend_from_slice(reset);
            shown.extend_from_slice(if joins {
                b"\x1b[?2027h"
            } else {
                b"\x1b[?2027l"
            });
            rest = after;
        }
        if shown.is_empty() {
            return Cow::Borrowed(bytes);
        }
        shown.extend_from_slice(rest);
        Cow::Owned(shown)
    }

    /// The bytes that draw the current screen on a reset terminal and leave
    /// it where the live output goes on, inside a sequence if need be. Before
    /// the program prints anything they still set the modes. A program that
    /// has ended prints no more, and without its screen there is nothing to say.
    pub fn opening(&mut self) -> Vec<u8> {
        if self.exit.is_some() && !self.has_pty_output {
            return Vec::new();
        }
        let state = self.term.replay_state();
        let mut out = rewrite_prompt_redraw(&state).unwrap_or(state);
        out.extend_from_slice(&self.unfinished.tail());
        out
    }
}

#[cfg(test)]
mod tests {
    use super::Daemon;
    use crate::daemon::Options;
    use tako_core::terminal::{GraphemeWidthMethod, Terminal};

    /// A terminal whose host has the other default.
    fn client(legacy: bool) -> Terminal {
        let mut client = Terminal::new(80, 24);
        if !legacy {
            client.set_grapheme_width_method(GraphemeWidthMethod::Legacy);
        }
        client
    }

    /// Two characters that take two cells together and one without the mode.
    const HEART: &str = "\u{2764}\u{fe0f}X";

    #[test]
    fn a_reset_leaves_a_client_with_the_sessions_width() {
        let text = format!("a\x1b\nc{HEART}\x1bc\x1bc{HEART}\x1b[?2027h\x1b[3\x1bc{HEART}c");
        let text = text.as_bytes();
        for (legacy_width, column) in [(true, 3), (false, 4)] {
            for at in 0..=text.len() {
                let mut d = Daemon::new(Options {
                    legacy_width,
                    ..Options::default()
                });
                let mut client = client(legacy_width);
                for part in [&text[..at], &text[at..]] {
                    client.feed(&d.feed(part).shown);
                }
                for t in [&d.term, &client] {
                    let is = (t.cursor(), t.modes().grapheme_cluster);
                    assert_eq!(is, ((0, column), !legacy_width), "split at {at}");
                }
            }
        }
    }

    #[test]
    fn output_without_a_reset_is_passed_on_as_it_is() {
        let mut d = Daemon::new(Options::default());
        for text in [
            &b"\x1b]2;a c\x07\x1b#8\x1b(c\x1b[c"[..],
            b"\x1b",
            b"[c c",
            b"",
        ] {
            let fed = d.feed(text);
            assert!(matches!(fed.shown, std::borrow::Cow::Borrowed(same) if same == text));
        }
    }
}
