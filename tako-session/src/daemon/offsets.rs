/*
 * tako-session — session runtime for Tako
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako-core
 * SPDX-License-Identifier: MIT
 */

//! The output side of resuming: how many bytes the session has printed, and
//! a bounded tail of them for a client that comes back.

use std::collections::VecDeque;

/// Output kept for a client that comes back with its screen intact.
pub const OUTPUT_TAIL: usize = 256 * 1024;

/// The output stream as clients receive it. Offsets count its bytes since
/// the program started; the tail is kept only once somebody can use it.
#[derive(Default)]
pub struct OutputLog {
    offset: u64,
    /// Where the screen last changed in a way the stream does not say.
    cut: Option<u64>,
    /// The end of the last output whose queries the daemon answered.
    answered: u64,
    tail: Option<VecDeque<u8>>,
}

impl OutputLog {
    /// The offset of the next byte.
    pub fn offset(&self) -> u64 {
        self.offset
    }

    pub fn keep_tail(&mut self) {
        self.tail.get_or_insert_with(VecDeque::new);
    }

    /// The screen changed in a way the stream does not say (a new size):
    /// no offset up to here leads to it any more, this one included.
    pub fn cut(&mut self) {
        self.cut = Some(self.offset);
        if let Some(tail) = &mut self.tail {
            tail.clear();
        }
    }

    /// The daemon answered a query in the output up to here.
    pub fn mark_answered(&mut self) {
        self.answered = self.offset;
    }

    pub fn push(&mut self, data: &[u8]) {
        self.offset += data.len() as u64;
        let Some(tail) = &mut self.tail else { return };
        let data = &data[data.len().saturating_sub(OUTPUT_TAIL)..];
        let excess = (tail.len() + data.len()).saturating_sub(OUTPUT_TAIL);
        tail.drain(..excess);
        tail.extend(data);
    }

    /// Everything from `offset` on, or None when that is not known any more.
    /// A terminal that answers queries itself (`client_answers`) must not
    /// see one the daemon has answered: the program would get two replies.
    pub fn since(&self, offset: u64, client_answers: bool) -> Option<Vec<u8>> {
        if self.cut.is_some_and(|cut| offset <= cut) {
            return None;
        }
        if client_answers && offset < self.answered {
            return None;
        }
        let tail = self.tail.as_ref()?;
        let missing = usize::try_from(self.offset.checked_sub(offset)?).ok()?;
        let from = tail.len().checked_sub(missing)?;
        Some(tail.range(from..).copied().collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tail_answers_only_offsets_it_still_holds() {
        let mut log = OutputLog::default();
        log.push(b"before");
        assert_eq!(log.since(6, false), None, "nothing was kept yet");
        log.keep_tail();
        assert_eq!(log.since(6, false).as_deref(), Some(&b""[..]));
        assert_eq!(log.since(5, false), None);
        log.push(b"abc");
        assert_eq!(log.since(7, false).as_deref(), Some(&b"bc"[..]));
        assert_eq!(log.since(10, false), None, "from the future");

        log.push(&vec![b'x'; OUTPUT_TAIL - 1]);
        log.push(b"yz");
        let end = log.offset();
        assert_eq!(log.since(end - OUTPUT_TAIL as u64 - 1, false), None);
        let all = log.since(end - OUTPUT_TAIL as u64, false).unwrap();
        assert_eq!(
            (all.len(), &all[all.len() - 3..]),
            (OUTPUT_TAIL, &b"xyz"[..])
        );
        log.push(&vec![b'q'; OUTPUT_TAIL * 2]);
        let last = log.since(log.offset() - 1, false);
        assert_eq!(last.as_deref(), Some(&b"q"[..]));
    }

    #[test]
    fn a_cut_makes_its_own_offset_useless_too() {
        let mut log = OutputLog::default();
        log.keep_tail();
        log.push(b"abc");
        // 80x24, 90x24 and 80x24 again print nothing in between, and the
        // screen the client left at offset 3 is still not this one.
        log.cut();
        assert_eq!(log.since(2, false), None);
        assert_eq!(log.since(3, false), None);
        log.push(b"de");
        assert_eq!(log.since(3, false), None);
        assert_eq!(log.since(4, false).as_deref(), Some(&b"e"[..]));
    }

    #[test]
    fn an_answered_query_is_not_replayed_to_a_terminal_that_answers() {
        let mut log = OutputLog::default();
        log.keep_tail();
        log.push(b"a");
        log.push(b"\x1b[c");
        log.mark_answered();
        log.push(b"b");
        assert_eq!(log.since(1, true), None);
        assert_eq!(log.since(1, false).as_deref(), Some(&b"\x1b[cb"[..]));
        assert_eq!(log.since(4, true).as_deref(), Some(&b"b"[..]));
    }
}
