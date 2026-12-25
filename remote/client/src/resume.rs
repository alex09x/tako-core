// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

//! Where a client stands in a session's output and input: enough to come
//! back after a lost connection without a gap and without typing twice.
use super::fit::Fit;
use super::terminal::Shape;
use super::text::{Fate, Text};
use super::traces::Traces;
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::time::Instant;

/// How much of the input is kept that a session cannot take yet.
const MOST_HELD: usize = 4 << 20;
/// Nothing is read with less room: the end of the input can take two bytes.
pub(crate) const LEAST: usize = 2;

/// What has to happen to the terminal before the output that follows.
#[derive(Debug, PartialEq)]
pub(crate) enum Start {
    /// It goes on where it stopped, or as the server always did it.
    Keep,
    /// A whole screen comes, over what the user had there before.
    Clear,
    /// A whole screen comes, over what an earlier connection drew.
    Reset,
    /// It would go on where it stopped, but the user has been told of the break
    /// since that was asked for, and the picture has the word in it. Another
    /// stream has to bring a whole screen.
    Again,
}

#[derive(Default)]
pub(crate) struct Place {
    /// What tells the session from a later one with its name: its id, or all
    /// that an older version says about it.
    pub session: Value,
    /// Live output has started: typing is allowed.
    pub ready: bool,
    /// This connection got as far as live output.
    pub joined: bool,
    /// The terminal of a viewer.
    pub fit: Fit,
    /// It has had another size, and the stream is over because of that: it
    /// needs a new screen.
    pub misfit: bool,
    /// The user has left with the key for it.
    pub left: bool,
    /// The server could not be told of that.
    pub unheard: bool,
    /// When the user is to be told that the connection is lost.
    pub word: Option<Instant>,
    /// That is done, and nobody keeps what is typed.
    pub told: bool,
    /// Somebody else can have typed into the session since this client did.
    pub others: bool,
    /// Typed bytes that never reached the program.
    pub dropped: usize,
    /// What the user types or pastes now.
    pub text: Text,
    /// The terminal has got output of the session, over this connection or
    /// before.
    pub drawn: bool,
    pub traces: Traces,
    /// Empty until the first attach, and without the extensions.
    epoch: String,
    /// The output byte the client expects next.
    offset: u64,
    /// The screen shows all output up to `offset`, as the session does.
    whole: bool,
    /// The terminal as `look` last saw it.
    shape: Shape,
    /// A takeover has been asked for.
    asked: bool,
    /// The session has been ready for this client before.
    been: bool,
    /// Typed and not sent: no session is ready for it, or its window is full.
    held: VecDeque<u8>,
    /// Sent and not reported as accepted; tracked only with a window.
    waiting: VecDeque<u8>,
    accepted: u64,
    window: usize,
    /// After a break, both go out again.
    resend: bool,
    /// But not if something that was typed after them is lost.
    torn: bool,
}

/// A count as the protocol writes it, without a sign or leading zeros.
fn number(v: &Value) -> Option<u64> {
    let text = v.as_str()?;
    let count: u64 = text.parse().ok()?;
    (count.to_string() == text).then_some(count)
}

impl Place {
    pub fn new(session: &Value, limits: &Value) -> Self {
        Self {
            session: session.clone(),
            window: limits["inputWindow"].as_u64().unwrap_or(65536) as usize,
            ..Self::default()
        }
    }

    /// For a session that only its `record` tells from another. Nobody says how
    /// much of the input has arrived.
    pub fn older(record: Value) -> Self {
        Self {
            session: record,
            ..Self::default()
        }
    }

    /// The server has given this client a place it can come back to. That needs
    /// the id of the session.
    pub fn known(&self) -> bool {
        self.session.is_string() && !self.epoch.is_empty()
    }

    /// Whether to ask for the takeover the user wants. Only once: when the
    /// reply is lost it may have happened, and by the next try the session
    /// can have a writer the user did not mean.
    pub fn take_over(&mut self, wanted: bool) -> bool {
        wanted && !std::mem::replace(&mut self.asked, true)
    }

    pub fn resume(&self) -> Value {
        // An offset nobody can have reached asks for the whole screen.
        let offset = if self.whole { self.offset } else { u64::MAX };
        json!({"epoch":self.epoch,"outputOffset":offset.to_string()})
    }

    /// Takes in what the terminal is now. Returns whether the session has to
    /// be told its size, for which it has to be `connected`. After any change
    /// only a whole screen is sure to be the session's: a terminal that was
    /// smaller for a moment can have lost text, and output that was on its
    /// way was made for the old size but shown at the new one.
    pub fn look(&mut self, now: Shape, connected: bool) -> bool {
        let before = std::mem::replace(&mut self.shape, now);
        self.whole &= before == now;
        connected && before.size != now.size
    }

    /// The terminal gets a `text` that is not the session's.
    pub fn disturb(&mut self, text: &str) {
        self.traces.follow(text.as_bytes());
        self.whole = false;
    }

    /// Another stream is asked for. What the last one did not get goes to this
    /// one, or is lost.
    pub fn connect(&mut self, resend: bool) {
        self.ready = false;
        self.resend = resend;
        if !resend {
            self.lose_held();
        }
    }

    fn lose_held(&mut self) {
        self.dropped += self.held.len();
        self.held.clear();
        self.text.lose();
    }

    /// The user has been told of a break, and new keys are dropped from now on.
    pub fn tell(&mut self) {
        (self.word, self.told) = (None, true);
    }

    /// There is no place for all of a text. Nothing of it goes out again then.
    pub fn tear(&mut self) {
        self.torn = true;
        self.lose_held();
    }

    /// Takes over the attach reply.
    pub fn begin(&mut self, reply: &Value) -> Start {
        self.epoch = reply["epoch"].as_str().unwrap_or("").to_owned();
        // Without the extensions output is live from the first byte.
        self.ready = reply["ready"] != true;
        if self.ready {
            // Nobody will report accepted input: do not wait for it.
            self.window = 0;
            self.joined = true;
        }
        // An older version says nothing about it.
        let same = self.is_sure(reply);
        self.others = self.been && !same;
        self.been |= self.ready;
        self.settle(reply, same);
        if reply["restore"] == "delta" && !self.whole {
            // What the user has been told is still true.
            return Start::Again;
        }
        (self.word, self.told) = (None, false);
        self.whole = reply["restore"] == "delta";
        match self.drawn {
            _ if self.whole => Start::Keep,
            true => Start::Reset,
            false if self.ready => Start::Keep,
            false => Start::Clear,
        }
    }

    /// Whether nobody else has written since, and the count of the input in the
    /// `reply` can be true: no less than was reported, and no more than was sent.
    /// With any other count nobody knows what has arrived.
    fn is_sure(&self, reply: &Value) -> bool {
        let sent = self.accepted.saturating_add(self.waiting.len() as u64);
        let taken = number(&reply["inputOffset"]);
        reply["sameWriter"] == true && taken.is_some_and(|n| (self.accepted..=sent).contains(&n))
    }

    /// Compares what was typed over the previous connection with what the
    /// program got. That is known exactly while it is the `same` writer;
    /// what is left then goes out again if the user asked for it. After others
    /// have written, nothing does: the last part of a command can be another one.
    fn settle(&mut self, reply: &Value, same: bool) {
        let offset = number(&reply["inputOffset"]).unwrap_or(0);
        if same {
            self.accept_to(offset);
        }
        self.accepted = offset;
        let torn = std::mem::take(&mut self.torn);
        let mut sent = std::mem::take(&mut self.waiting);
        if same && self.resend && !torn {
            sent.append(&mut self.held);
            self.held = sent;
            return;
        }
        self.dropped += sent.len();
        if self.others {
            self.lose_held();
        }
    }

    /// What goes out now of what was typed: no more than the session has agreed
    /// to hold, and `most` bytes.
    pub fn due(&mut self, most: usize) -> Vec<u8> {
        let free = match self.window {
            _ if !self.ready => 0,
            0 => usize::MAX,
            window => window.saturating_sub(self.waiting.len()),
        };
        let count = self.held.len().min(free).min(most);
        let due: Vec<u8> = self.held.drain(..count).collect();
        if self.window > 0 {
            self.waiting.extend(&due);
        }
        due
    }

    pub fn start(&mut self, params: &Value) {
        self.offset = number(&params["offset"]).unwrap_or(0);
        self.ready = true;
        self.whole = true;
        self.joined = true;
        self.been = true;
    }

    pub fn shown(&mut self, count: usize) {
        // Before the start this is the missed output, or a whole screen
        // that `offset` does not count.
        if self.whole {
            self.offset += count as u64;
        }
    }

    /// For the program, whatever happens to a connection.
    pub fn input(&mut self, data: &[u8]) {
        self.held.extend(data);
    }

    /// The same for what a user has typed, if that is its `fate`.
    pub fn typed(&mut self, keys: &[u8], fate: Fate) {
        self.text.part(Instant::now(), fate);
        match fate {
            Fate::Kept => self.input(keys),
            Fate::Dropped => {}
            Fate::Lost => self.dropped += keys.len(),
        }
    }

    /// How much is typed and not sent.
    pub fn held(&self) -> usize {
        self.held.len()
    }

    /// How much is typed and not taken by the session's terminal, as far as that
    /// is known.
    pub fn open(&self) -> usize {
        self.held.len() + self.waiting.len()
    }

    /// How many more can be typed.
    pub fn room(&self) -> usize {
        MOST_HELD.saturating_sub(self.held.len())
    }

    pub fn accept(&mut self, params: &Value) {
        if let Some(offset) = number(&params["offset"]) {
            self.accept_to(offset);
        }
    }

    fn accept_to(&mut self, offset: u64) {
        let count = offset.saturating_sub(self.accepted) as usize;
        self.waiting.drain(..count.min(self.waiting.len()));
        self.accepted = self.accepted.max(offset);
    }
}

#[cfg(test)]
#[path = "resume_tests.rs"]
mod tests;
