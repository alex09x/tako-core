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
use super::traces::Traces;
use serde_json::{Value, json};
use std::collections::VecDeque;

/// How much can be typed before a session is ready that says nothing about
/// what it can hold.
const MOST_EARLY: usize = 65536;

/// What has to happen to the terminal before the output that follows.
#[derive(Debug, PartialEq)]
pub(crate) enum Start {
    /// It goes on where it stopped, or as the server always did it.
    Keep,
    /// A whole screen comes, over what the user had there before.
    Clear,
    /// A whole screen comes, over what an earlier connection drew.
    Reset,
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
    /// Typed bytes that never reached the program.
    pub dropped: usize,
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
    /// Typed and never sent, because no session was ready for it.
    early: Vec<u8>,
    /// Sent and not reported as accepted; tracked only with a window.
    waiting: VecDeque<u8>,
    accepted: u64,
    window: usize,
    /// After a break, both go out again.
    resend: bool,
}

fn number(v: &Value) -> Option<u64> {
    v.as_str()?.parse().ok()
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

    /// Another stream is asked for. What was typed too early for the last one
    /// goes to this one, or is lost.
    pub fn connect(&mut self, resend: bool) {
        self.ready = false;
        self.resend = resend;
        if !resend {
            self.dropped += self.early.len();
            self.early.clear();
        }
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
        self.whole = reply["restore"] == "delta";
        self.settle(reply);
        match self.drawn {
            _ if self.whole => Start::Keep,
            true => Start::Reset,
            false if self.ready => Start::Keep,
            false => Start::Clear,
        }
    }

    /// Compares what was typed over the previous connection with what the
    /// program got. That is known exactly while nobody else has written;
    /// what is left then goes out again if the user asked for it.
    fn settle(&mut self, reply: &Value) {
        let offset = number(&reply["inputOffset"]).unwrap_or(0);
        let same = reply["sameWriter"] == true;
        if same {
            self.accept_to(offset);
        }
        self.accepted = offset;
        if !(same && self.resend) {
            self.dropped += self.waiting.len();
            self.waiting.clear();
        }
    }

    /// What the session has to get now that it is ready: what `settle` left of
    /// the previous connection, and what was typed too early.
    pub fn due(&mut self) -> Vec<u8> {
        let early = std::mem::take(&mut self.early);
        let mut due: Vec<u8> = self.waiting.iter().copied().collect();
        due.extend(&early);
        self.typed(&early);
        due
    }

    pub fn start(&mut self, params: &Value) {
        self.offset = number(&params["offset"]).unwrap_or(0);
        self.ready = true;
        self.whole = true;
        self.joined = true;
    }

    pub fn shown(&mut self, count: usize) {
        // Before the start this is the missed output, or a whole screen
        // that `offset` does not count.
        if self.whole {
            self.offset += count as u64;
        }
    }

    pub fn typed(&mut self, data: &[u8]) {
        match self.ready {
            false => self.early.extend(data),
            true if self.window > 0 => self.waiting.extend(data),
            true => {}
        }
    }

    /// How many more bytes can be typed: they have to fit into what the session
    /// holds, also if they wait here for it to be ready.
    pub fn room(&self) -> usize {
        let most = match (self.window, self.ready) {
            (0, true) => return usize::MAX,
            (0, false) => MOST_EARLY,
            (window, _) => window,
        };
        let taken = match self.ready || self.resend {
            true => self.waiting.len(),
            // `settle` forgets it before the session is ready.
            false => 0,
        };
        most.saturating_sub(taken + self.early.len())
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
