/*
 * tako-core — remote terminal sessions
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako-core
 * SPDX-License-Identifier: MIT
 */

//! After a lost connection: the next tries, which the user can end at any
//! time, and a word about it if they take long.
use super::client::Client;
use super::interactive::Options;
use super::leave::tell;
use super::resume::Place;
use super::terminal::{Pause, pause};
use super::wire::Result;
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

/// Together longer than the lease, so a place held by a connection that is
/// already dead comes free while the client still tries.
const SECONDS: [u64; 5] = [1, 2, 4, 8, 16];
/// A break that the first try has ended needs no word: the screen goes on where
/// it stopped.
const PATIENCE: Duration = Duration::from_secs(3);
const LOST: &str = "tako: the connection is lost, trying again";
/// How ssh ends if it would have to ask the user. That is no better later.
const ASKS: [&str; 2] = ["Permission denied (", "Host key verification failed"];

/// The tries since the connection was lost.
pub(crate) struct Retry {
    pub count: usize,
    /// How the user ends them.
    key: &'static str,
    /// When the user is told, unless that is done.
    word: Option<Instant>,
}

impl Retry {
    pub(crate) fn new(options: &Options) -> Self {
        let key = match options.no_detach_key {
            true => "Ctrl+C to stop",
            false => "Ctrl+\\ to detach",
        };
        Self {
            count: 0,
            key,
            word: None,
        }
    }

    /// Waits, and connects again with `open`. Returns `None` if the user does
    /// not want that, and the last `failure` if there is no use in another try.
    pub(crate) fn next(
        &mut self,
        place: &mut Place,
        failure: &str,
        open: impl FnOnce() -> Result<Client>,
    ) -> Result<Option<Result<Client>>> {
        let asks = ASKS.iter().any(|text| failure.contains(text));
        let Some(&seconds) = SECONDS.get(self.count).filter(|_| !asks) else {
            return Err(failure.into());
        };
        if self.count == 0 {
            self.word = Some(Instant::now() + PATIENCE);
        }
        self.count += 1;
        let until = Instant::now() + Duration::from_secs(seconds);
        if let Pause::Left = self.pause(place, None, until)? {
            return Ok(None);
        }
        let mut next = match open() {
            Ok(next) => next,
            Err(e) => return Ok(Some(Err(e))),
        };
        let wait = |stream: &UnixStream, until| self.pause(place, Some(stream), until);
        let hello = next.answer_or_leave("hello", 0, wait).transpose();
        Ok(hello.map(|hello| next.welcome(hello)))
    }

    /// Tells the user of the lost connection when it is time to.
    fn pause(
        &mut self,
        place: &mut Place,
        ready: Option<&UnixStream>,
        until: Instant,
    ) -> Result<Pause> {
        if let Some(word) = self.word.filter(|word| *word < until) {
            let end = pause(ready, word, None)?;
            if !matches!(end, Pause::Over) {
                return Ok(end);
            }
            self.word = None;
            tell(place, &format!("{LOST} ({})", self.key))?;
        }
        pause(ready, until, None)
    }
}

#[cfg(test)]
#[path = "retry_tests.rs"]
mod tests;
