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
use super::leave::tell;
use super::resume::Place;
use super::terminal::{Pause, pause};
use super::wire::{Result, error};
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

/// Together longer than the lease, so a place held by a connection that is
/// already dead comes free while the client still tries.
const SECONDS: [u64; 5] = [1, 2, 4, 8, 16];
/// A break that the first try has ended needs no word: the screen goes on where
/// it stopped.
const PATIENCE: Duration = Duration::from_secs(3);
const LOST: &str = "tako: the connection is lost, trying again (Ctrl+\\ to detach)";
/// How ssh ends if it would have to ask the user. That is no better later.
const ASKS: [&str; 2] = ["Permission denied (", "Host key verification failed"];

/// The tries since the connection was lost.
#[derive(Default)]
pub(crate) struct Retry {
    pub count: usize,
    /// When the user is told, unless that is done.
    word: Option<Instant>,
}

impl Retry {
    /// Waits, and connects again with `open`. Returns `None` if the user has
    /// left, and the last `failure` if there is no use in another try.
    pub(crate) fn next(
        &mut self,
        place: &mut Place,
        failure: String,
        open: impl FnOnce() -> Result<Client>,
    ) -> Result<Option<Result<Client>>> {
        let asks = ASKS.iter().any(|text| failure.contains(text));
        let Some(&seconds) = SECONDS.get(self.count).filter(|_| !asks) else {
            return Err(failure);
        };
        if self.count == 0 {
            self.word = Some(Instant::now() + PATIENCE);
        }
        self.count += 1;
        if let Pause::Left = self.pause(place, None, Duration::from_secs(seconds))? {
            return Ok(None);
        }
        let next = match open() {
            Ok(next) => next,
            Err(e) => return Ok(Some(Err(e))),
        };
        // A server that is away can take as long as any other answer.
        let limit = next.stream.read_timeout().map_err(error)?;
        let end = self.pause(place, Some(&next.stream), limit.unwrap_or_default())?;
        Ok(match end {
            Pause::Ready => Some(next.welcome()),
            Pause::Over => Some(Err(next.unanswered())),
            Pause::Left => None,
        })
    }

    /// Tells the user of the lost connection when it is time to.
    fn pause(
        &mut self,
        place: &mut Place,
        ready: Option<&UnixStream>,
        time: Duration,
    ) -> Result<Pause> {
        let until = Instant::now() + time;
        if let Some(word) = self.word.filter(|word| *word < until) {
            let end = pause(ready, word)?;
            if !matches!(end, Pause::Over) {
                return Ok(end);
            }
            self.word = None;
            tell(place, LOST)?;
        }
        pause(ready, until)
    }
}

#[cfg(test)]
#[path = "retry_tests.rs"]
mod tests;
