/*
 * tako-session — session runtime for Tako
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako-core
 * SPDX-License-Identifier: MIT
 */

//! The unfinished end of the output: a control sequence or a UTF-8
//! character whose other half the program has not printed yet. A terminal
//! that starts from a restored screen needs these bytes before the rest, or
//! it prints the rest as text.

use tako_core::parser::{MAX_APC_RAW_BYTES, Parser, Perform, State};

/// How much is collected before the finished part is dropped.
const COMPACT_AT: usize = 64 * 1024;

/// The most that is kept of one sequence: what the parser itself keeps of
/// the longest one, an image. Of a longer string only the beginning stays,
/// enough for a terminal to be inside it and to take the rest as its part.
const LIMIT: usize = if cfg!(test) {
    256 * 1024
} else {
    MAX_APC_RAW_BYTES
};

#[derive(Default)]
pub struct Unfinished {
    /// Output since the last time a read ended between sequences.
    bytes: Vec<u8>,
    compact_at: usize,
    /// Where the output is once `bytes` holds only a string's beginning.
    cut: Option<Parser>,
}

impl Unfinished {
    /// Follows `data`, which left the screen's own parser at rest or not.
    pub fn follow(&mut self, data: &[u8], at_rest: bool) {
        if at_rest {
            self.bytes.clear();
            self.compact_at = COMPACT_AT;
            self.cut = None;
            return;
        }
        if let Some(parser) = &mut self.cut {
            let mut open = Vec::new();
            if collect(parser, data, &mut open) {
                self.cut = None;
                self.compact_at = COMPACT_AT;
                self.bytes = open;
            }
            return;
        }
        self.bytes.extend_from_slice(data);
        if self.bytes.len() > self.compact_at {
            let mut parser = Parser::new();
            let mut open = Vec::new();
            collect(&mut parser, &self.bytes, &mut open);
            self.bytes = open;
            // Doubling keeps the work linear in one long sequence.
            self.compact_at = (self.bytes.len() * 2).clamp(COMPACT_AT, LIMIT);
            if self.bytes.len() > LIMIT {
                self.cut = Some(parser);
            }
        }
    }

    /// What brings a parser at rest to where the program's output is.
    pub fn tail(&self) -> Vec<u8> {
        let mut open = Vec::new();
        collect(&mut Parser::new(), &self.bytes, &mut open);
        open
    }
}

/// Follows `data` and keeps in `open` the bytes of it that lead a parser at
/// rest to the same place without doing anything a second time. Returns
/// whether what came before `data` is over.
fn collect(parser: &mut Parser, data: &[u8], open: &mut Vec<u8>) -> bool {
    let mut over = false;
    for &byte in data {
        let mut done = Done(false);
        parser.advance(&mut done, byte);
        if parser.is_at_rest() {
            open.clear();
            over = true;
        } else if parser.state == State::Escape {
            // A string takes effect at the ESC of its end, before the
            // backslash. Any other sequence is abandoned there.
            open.clear();
            open.push(0x1b);
            over = true;
        } else if !done.0 {
            // A line feed inside a sequence, for one, has been carried out.
            open.push(byte);
        }
    }
    over
}

/// Notes a byte that took effect in the middle of something else.
struct Done(bool);

impl Perform for Done {
    fn print(&mut self, _: char) {
        self.0 = true;
    }
    fn execute(&mut self, _: u8) {
        self.0 = true;
    }
    fn hook(&mut self, _: &[u16], _: u32, _: &[u8], _: bool, _: char) {}
    fn put(&mut self, _: u8) {}
    fn unhook(&mut self) {}
    fn osc_dispatch(&mut self, _: &[&[u8]], _: bool) {}
    fn csi_dispatch(&mut self, _: &[u16], _: u32, _: &[u8], _: bool, _: char) {}
    fn esc_dispatch(&mut self, _: &[u8], _: bool, _: u8) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    fn after(chunks: &[&[u8]]) -> Vec<u8> {
        let mut parser = Parser::new();
        let mut open = Unfinished::default();
        for chunk in chunks {
            for byte in *chunk {
                parser.advance(&mut Done(false), *byte);
            }
            open.follow(chunk, parser.is_at_rest());
        }
        open.tail()
    }

    #[test]
    fn only_the_unfinished_end_is_kept() {
        assert_eq!(after(&[b"text\x1b[1m"]), b"");
        assert_eq!(after(&[b"text\x1b[1mmore\x1b[3"]), b"\x1b[3");
        assert_eq!(after(&[b"a\x1b", b"[3", b"8;5"]), b"\x1b[38;5");
        assert_eq!(after(&[b"a\x1b]2;tit", b"le"]), b"\x1b]2;title");
        assert_eq!(after(&[b"a\x1b]2;title\x07b"]), b"");
        assert_eq!(after(&[b"\x1bP1$q", b"m"]), b"\x1bP1$qm");
        assert_eq!(after(&["\u{444}".as_bytes(), b"\xd1"]), b"\xd1");
        assert_eq!(after(&[b"\xf0\x9f", b"\x90"]), b"\xf0\x9f\x90");
        assert_eq!(after(&[b"\xf0\x9f", b"\x90", b"\x99"]), b"");
    }

    #[test]
    fn nothing_that_took_effect_is_kept() {
        assert_eq!(after(&[b"\x1b]11;?\x1b"]), b"\x1b", "already answered");
        assert_eq!(after(&[b"\x1b]52;c;QQ==\x1b", b"\\"]), b"");
        assert_eq!(after(&[b"\x1b[3\n\x07", b"8"]), b"\x1b[38");
        assert_eq!(after(&[b"\x1b\r"]), b"\x1b");
        assert_eq!(after(&[b"\xd1\xff"]), b"\xd1");
        assert_eq!(after(&[b"\x1b[38;5\x1b[4"]), b"\x1b[4");
    }

    #[test]
    fn a_long_stream_that_never_rests_keeps_only_its_end() {
        let mut parser = Parser::new();
        let mut open = Unfinished::default();
        let chunk = [b"m text ".repeat(100), b"\x1b[3".to_vec()].concat();
        for _ in 0..1000 {
            for byte in &chunk {
                parser.advance(&mut Done(false), *byte);
            }
            open.follow(&chunk, parser.is_at_rest());
        }
        assert!(open.bytes.len() < COMPACT_AT * 3, "{}", open.bytes.len());
        assert_eq!(open.tail(), b"\x1b[3");
    }

    #[test]
    fn a_string_without_an_end_is_cut_and_its_end_still_found() {
        let mut parser = Parser::new();
        let mut open = Unfinished::default();
        let mut follow = |chunk: &[u8]| {
            for byte in chunk {
                parser.advance(&mut Done(false), *byte);
            }
            open.follow(chunk, parser.is_at_rest());
            (open.bytes.len(), open.tail())
        };
        follow(b"text\x1b]52;c;");
        for _ in 0..40 {
            let (kept, tail) = follow(&[b'A'; 32 * 1024]);
            assert!(kept <= LIMIT + 64 * 1024, "{kept}");
            assert!(tail.starts_with(b"\x1b]52;c;A"));
        }
        assert_eq!(follow(b"A\x1b").1, b"\x1b", "it took effect here");
        assert_eq!(follow(b"\\more\x1b[3").1, b"\x1b[3");
        assert_eq!(follow(b"8;5").1, b"\x1b[38;5");
    }
}
