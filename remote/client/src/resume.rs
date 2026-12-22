// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

//! Where a client stands in a session's output and input: enough to come
//! back after a lost connection without a gap and without typing twice.
use super::terminal::Shape;
use serde_json::{Value, json};
use std::collections::VecDeque;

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
    pub session: Value,
    /// Live output has started: typing is allowed.
    pub ready: bool,
    /// This connection got as far as live output.
    pub joined: bool,
    /// Typed bytes that never reached the program.
    pub dropped: usize,
    /// Empty until the first attach, and without the extensions.
    epoch: String,
    /// The output byte the client expects next.
    offset: u64,
    /// The screen shows all output up to `offset`.
    whole: bool,
    /// The terminal as `look` last saw it.
    shape: Shape,
    /// The terminal changed its size, and the session may not know. It does
    /// once it has accepted the input byte with this number, which is typed
    /// after the change; u64::MAX if nobody told it.
    unsure: Option<u64>,
    /// A takeover has been asked for.
    asked: bool,
    /// An earlier connection has drawn something.
    drawn: bool,
    /// Sent and not reported as accepted; tracked only with a window.
    waiting: VecDeque<u8>,
    accepted: u64,
    window: usize,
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

    /// The server has given this client a place it can come back to.
    pub fn known(&self) -> bool {
        !self.epoch.is_empty()
    }

    /// Whether to ask for the takeover the user wants. Only once: when the
    /// reply is lost it may have happened, and by the next try the session
    /// can have a writer the user did not mean.
    pub fn take_over(&mut self, wanted: bool) -> bool {
        wanted && !std::mem::replace(&mut self.asked, true)
    }

    pub fn resume(&self) -> Value {
        // An offset nobody can have reached asks for the whole screen.
        let exact = self.whole && self.unsure.is_none();
        let offset = if exact { self.offset } else { u64::MAX };
        json!({"epoch":self.epoch,"outputOffset":offset.to_string()})
    }

    /// Takes in what the terminal is now. Returns whether the session has to
    /// be told its size, for which it has to be `connected`. A session that
    /// is not told goes on from another screen than the one that is there,
    /// even if the terminal has its old size back: it can have lost text.
    pub fn look(&mut self, now: Shape, connected: bool) -> bool {
        let before = std::mem::replace(&mut self.shape, now);
        if before == now {
            return false;
        }
        let tell = connected && before.size != now.size;
        let next = self.accepted + self.waiting.len() as u64;
        let known = if tell { next } else { u64::MAX };
        self.unsure = self.unsure.max(Some(known));
        tell
    }

    /// Takes over the attach reply.
    pub fn begin(&mut self, reply: &Value, resend: bool) -> Start {
        self.epoch = reply["epoch"].as_str().unwrap_or("").to_owned();
        // Without the extensions output is live from the first byte.
        self.ready = reply["ready"] != true;
        if self.ready {
            // Nobody will report accepted input: do not wait for it.
            self.window = 0;
        }
        self.whole = reply["restore"] == "delta";
        self.settle(reply, resend);
        // The request had the size, and the reply is for it.
        self.unsure = None;
        match std::mem::replace(&mut self.drawn, true) {
            _ if self.whole => Start::Keep,
            true => Start::Reset,
            false if self.ready => Start::Keep,
            false => Start::Clear,
        }
    }

    /// Compares what was typed over the previous connection with what the
    /// program got. That is known exactly while nobody else has written;
    /// what is left then goes out again if the user asked for it.
    fn settle(&mut self, reply: &Value, resend: bool) {
        let offset = number(&reply["inputOffset"]).unwrap_or(0);
        let same = reply["sameWriter"] == true;
        if same {
            self.accept_to(offset);
        }
        self.accepted = offset;
        if !(same && resend) {
            self.dropped += self.waiting.len();
            self.waiting.clear();
        }
    }

    /// What the previous connection typed and `settle` left to repeat.
    pub fn again(&self) -> Vec<u8> {
        self.waiting.iter().copied().collect()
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
        if self.window > 0 {
            self.waiting.extend(data);
        }
    }

    /// How many more bytes fit into what the session holds.
    pub fn room(&self) -> usize {
        if self.window == 0 {
            return usize::MAX;
        }
        self.window.saturating_sub(self.waiting.len())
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
        self.unsure = self.unsure.filter(|byte| *byte >= self.accepted);
    }
}

#[cfg(test)]
#[path = "resume_tests.rs"]
mod tests;
