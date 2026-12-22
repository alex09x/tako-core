/*
 * tako-session — session runtime for Tako
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako-core
 * SPDX-License-Identifier: MIT
 */

//! Bytes waiting for the PTY, and how much of the writer's input it has
//! accepted: the counter a returning writer continues from.

use std::collections::VecDeque;

/// Who a run of queued bytes came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// The protocol 4 writer: counted, and forgotten when it is replaced.
    Writer,
    /// A terminal of protocol 3 or older: only forgotten when replaced.
    Terminal,
    /// The daemon's replies to queries, and one-shot commands.
    Session,
}

#[derive(Default)]
pub struct InputQueue {
    buf: Vec<u8>,
    /// Lengths and sources of consecutive runs in `buf`.
    runs: VecDeque<(usize, Source)>,
    accepted: u64,
    /// The PTY failed: nothing it was given later can arrive.
    closed: bool,
}

impl InputQueue {
    pub fn len(&self) -> usize {
        self.buf.len()
    }

    pub fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }

    pub fn bytes(&self) -> &[u8] {
        &self.buf
    }

    /// Writer bytes still waiting.
    pub fn writer_len(&self) -> usize {
        let writers = self.runs.iter().filter(|(_, from)| *from == Source::Writer);
        writers.map(|(len, _)| len).sum()
    }

    /// Writer bytes the PTY accepted since the session started.
    pub fn accepted(&self) -> u64 {
        self.accepted
    }

    pub fn push(&mut self, data: &[u8], source: Source) {
        if data.is_empty() || self.closed {
            return;
        }
        self.buf.extend_from_slice(data);
        match self.runs.back_mut() {
            Some((len, from)) if *from == source => *len += data.len(),
            _ => self.runs.push_back((data.len(), source)),
        }
    }

    /// The PTY took the first `n` bytes.
    pub fn consume(&mut self, mut n: usize) {
        self.buf.drain(..n);
        while n > 0 {
            let Some((len, from)) = self.runs.front_mut() else {
                return;
            };
            let take = n.min(*len);
            *len -= take;
            n -= take;
            if *from == Source::Writer {
                self.accepted += take as u64;
            }
            if *len == 0 {
                self.runs.pop_front();
            }
        }
    }

    /// Forgets what replaced clients typed and the PTY has not taken, so
    /// none of it can arrive after the new writer's first byte.
    pub fn discard_typed(&mut self) {
        self.keep(|from| from == Source::Session);
    }

    /// The same for the protocol 4 writer alone: older terminals share a
    /// session, and one of them leading now does not undo another's keys.
    pub fn discard_writer(&mut self) {
        self.keep(|from| from != Source::Writer);
    }

    fn keep(&mut self, wanted: impl Fn(Source) -> bool) {
        let buf = std::mem::take(&mut self.buf);
        let mut at = 0;
        for (len, from) in std::mem::take(&mut self.runs) {
            if wanted(from) {
                self.push(&buf[at..at + len], from);
            }
            at += len;
        }
    }

    /// The PTY takes nothing any more. What waits is lost, and later input
    /// must not be counted after that hole, so it is not taken either.
    pub fn close(&mut self) {
        self.buf.clear();
        self.runs.clear();
        self.closed = true;
    }
}

#[cfg(test)]
mod tests {
    use super::Source::{Session, Terminal, Writer};
    use super::*;

    #[test]
    fn only_the_writers_bytes_are_counted_and_typed_ones_discarded() {
        let mut q = InputQueue::default();
        q.push(b"abc", Writer);
        q.push(b"REPLY", Session);
        q.push(b"old", Terminal);
        q.push(b"de", Writer);
        q.push(b"f", Writer);
        q.consume(2);
        assert_eq!((q.accepted(), q.writer_len()), (2, 4));
        q.consume(4);
        assert_eq!(q.accepted(), 3, "the reply is not input");
        q.discard_typed();
        assert_eq!(q.bytes(), b"LY");
        q.push(b"old", Terminal);
        q.push(b"gone", Writer);
        q.discard_writer();
        assert_eq!((q.bytes(), q.writer_len()), (&b"LYold"[..], 0));
        q.discard_typed();
        q.push(b"new", Writer);
        q.consume(5);
        assert_eq!((q.accepted(), q.is_empty()), (6, true));
    }

    #[test]
    fn nothing_is_counted_after_lost_input() {
        let mut q = InputQueue::default();
        q.push(b"abcdef", Writer);
        q.consume(2);
        q.close();
        q.push(b"later", Writer);
        assert_eq!((q.accepted(), q.is_empty()), (2, true));
    }
}
