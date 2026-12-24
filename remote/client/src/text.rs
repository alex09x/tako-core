/*
 * tako-core — remote terminal sessions
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako-core
 * SPDX-License-Identifier: MIT
 */

//! A text that is pasted comes in parts, and connections break and come back in
//! between. If one of them is dropped, so is the rest: a part of a command can be
//! another command.
use std::time::{Duration, Instant};

/// The parts of a text come faster than that. On a Mac with too much to do there
/// were up to 60 ms between them.
const GAP: Duration = Duration::from_millis(100);

/// What becomes of keys.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum Fate {
    /// They are for the program.
    #[default]
    Kept,
    /// There is a break, and the user has not asked for more.
    Dropped,
    /// They were to be kept, but others before them are gone.
    Lost,
}

/// The text that is coming now, if any. A key that is typed alone is one, too.
#[derive(Default)]
pub(crate) struct Text {
    /// When its last part was read.
    last: Option<Instant>,
    fate: Fate,
}

impl Text {
    /// The fate of a part that is read next. That of a `new` text is another one.
    pub fn fate(&self, new: Fate) -> Fate {
        match self.last {
            Some(_) => self.fate,
            None => new,
        }
    }

    /// A part with this `fate` was read.
    pub fn part(&mut self, now: Instant, fate: Fate) {
        (self.last, self.fate) = (Some(now), fate);
    }

    /// How long to listen for the next part. After that somebody has to look
    /// whether there is `nothing`.
    pub fn left(&self, now: Instant) -> Duration {
        self.last.map_or(Duration::MAX, |last| {
            GAP.saturating_sub(now.saturating_duration_since(last))
        })
    }

    /// The keyboard had nothing after a look that began at `start`. If this was
    /// after a whole gap, the text is at its end. An earlier look says nothing:
    /// the client can have been stopped in it.
    pub fn nothing(&mut self, start: Instant) {
        if self.left(start).is_zero() {
            self.last = None;
        }
    }

    /// Something that was typed is gone. So is the rest of it.
    pub fn lose(&mut self) {
        if self.fate == Fate::Kept {
            self.fate = Fate::Lost;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_has_one_fate() {
        let (mut text, start) = (Text::default(), Instant::now());
        let at = |millis| start + Duration::from_millis(millis);
        assert_eq!(
            (text.fate(Fate::Dropped), text.left(start)),
            (Fate::Dropped, Duration::MAX)
        );
        text.part(start, Fate::Dropped);
        assert_eq!(text.left(at(30)), Duration::from_millis(70));
        // Neither look has begun after the gap.
        text.nothing(start);
        text.nothing(at(99));
        assert_eq!(text.fate(Fate::Kept), Fate::Dropped);
        text.part(at(3000), Fate::Dropped);
        text.nothing(at(3099));
        assert_eq!(
            (text.fate(Fate::Kept), text.left(at(9999))),
            (Fate::Dropped, Duration::ZERO)
        );
        text.nothing(at(3100));
        assert_eq!(
            (text.fate(Fate::Kept), text.left(at(3100))),
            (Fate::Kept, Duration::MAX)
        );
    }

    #[test]
    fn the_rest_of_a_text_is_lost_with_a_part_of_it() {
        for (fate, rest) in [(Fate::Kept, Fate::Lost), (Fate::Dropped, Fate::Dropped)] {
            let (mut text, now) = (Text::default(), Instant::now());
            text.part(now, fate);
            text.lose();
            assert_eq!(text.fate(Fate::Kept), rest);
            text.nothing(now + GAP);
            text.lose();
            assert_eq!(text.fate(Fate::Kept), Fate::Kept, "the next one is whole");
            text.part(now + GAP, Fate::Kept);
            assert_eq!(text.fate(Fate::Dropped), Fate::Kept);
        }
    }
}
