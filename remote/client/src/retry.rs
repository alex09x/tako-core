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
use super::terminal::{Early, Pause, pause};
use super::wire::Result;
use std::io::{self, IsTerminal};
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
#[derive(Default)]
pub(crate) struct Retry {
    pub count: usize,
}

impl Retry {
    /// Waits, and connects again with `open`. Returns `None` if the user does
    /// not want that, and the last `failure` if there is no use in another try.
    pub(crate) fn next(
        &mut self,
        place: &mut Place,
        options: &Options,
        failure: &str,
        open: impl FnOnce() -> Result<Client>,
    ) -> Result<Option<Result<Client>>> {
        let asks = ASKS.iter().any(|text| failure.contains(text));
        let Some(&seconds) = SECONDS.get(self.count).filter(|_| !asks) else {
            return Err(failure.into());
        };
        if self.count == 0 {
            place.word = Some(Instant::now() + PATIENCE);
        }
        self.count += 1;
        let until = Instant::now() + Duration::from_secs(seconds);
        // Where input goes out again, keys of the break do so, too.
        let keeps = options.resend;
        if let Pause::Left = wait(place, options, keeps, None, until)? {
            return Ok(None);
        }
        let mut next = match open() {
            Ok(next) => next,
            Err(e) => return Ok(Some(Err(e))),
        };
        let wait = |stream: &UnixStream, until| wait(place, options, keeps, Some(stream), until);
        let hello = next.answer_or_leave("hello", 0, wait).transpose();
        Ok(hello.map(|hello| next.welcome(hello)))
    }
}

/// Waits `until` then for something to read from `ready`, and tells the user of
/// a break when it is time to. Until that it is no more than a slow connection,
/// and keys are for the session if it `keeps` them. After that they are not.
pub(crate) fn wait(
    place: &mut Place,
    options: &Options,
    keeps: bool,
    ready: Option<&UnixStream>,
    until: Instant,
) -> Result<Pause> {
    let quiet = |place: &mut Place, until| {
        let mut early = Early {
            room: place.room(),
            all: options.no_detach_key,
            ..Early::default()
        };
        let end = pause(ready, until, keeps.then_some(&mut early));
        if !options.view {
            place.typed(&early.keys);
        }
        end
    };
    if let Some(word) = place.word {
        let end = quiet(place, until.min(word))?;
        if until <= word || !matches!(end, Pause::Over) {
            return Ok(end);
        }
        place.tell(io::stdin().is_terminal());
        let key = match options.no_detach_key {
            true => "Ctrl+C to stop",
            false => "Ctrl+\\ to detach",
        };
        tell(place, &format!("{LOST} ({key})"))?;
    }
    match place.told {
        true => pause(ready, until, None),
        false => quiet(place, until),
    }
}

#[cfg(test)]
#[path = "retry_tests.rs"]
mod tests;
