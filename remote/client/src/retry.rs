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
use super::keys::{BACKSLASH, C, is_ctrl};
use super::leave::tell;
use super::resume::{LEAST, Place};
use super::terminal::{read_keyboard, readable};
use super::text::Fate;
use super::wire::{Result, error};
use std::io::{self, IsTerminal};
use std::os::{fd::AsRawFd, unix::net::UnixStream};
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

/// What has ended a `wait`.
pub(crate) enum Pause {
    /// The time is over.
    Over,
    /// There is something to read.
    Ready,
    /// The user does not want to wait.
    Left,
}

/// Waits `until` then for something to read from the `server`, and tells the user
/// of a break when it is time to. Until that it is no more than a slow connection,
/// and keys are for the session if it `keeps` them. After that they are not.
pub(crate) fn wait(
    place: &mut Place,
    options: &Options,
    keeps: bool,
    server: Option<&UnixStream>,
    until: Instant,
) -> Result<Pause> {
    let keyboard = io::stdin().is_terminal();
    let server = server.map_or(-1, AsRawFd::as_raw_fd);
    loop {
        let now = Instant::now();
        let kept = keeps && !place.told;
        let word = place.word.is_some_and(|word| word <= now);
        // The keyboard has a key that ends this, whatever comes before it.
        if keyboard && !kept && place.room() < LEAST {
            place.tear();
        }
        let listens = keyboard && place.room() >= LEAST;
        let next = place.word.map_or(until, |word| word.min(until));
        let mut time = next.saturating_duration_since(now);
        if listens {
            time = time.min(place.text.left(now));
        }
        // Always both at once: what is typed before an answer comes first.
        let fds = [if listens { 0 } else { -1 }, server];
        let time = time.as_micros().div_ceil(1000) as i32;
        let [typed, ready] = readable(fds, time)?;
        match typed {
            true if !take(place, options, kept)? => return Ok(Pause::Left),
            false if listens => place.text.nothing(now),
            _ => {}
        }
        if word {
            // Behind the look: what the user types after reading that is for nobody.
            let key = match options.no_detach_key {
                true => "Ctrl+C to stop",
                false => "Ctrl+\\ to detach",
            };
            place.tell();
            tell(place, &format!("{LOST} ({key})"))?;
        }
        if until <= now {
            return Ok(Pause::Over);
        }
        if ready {
            return Ok(Pause::Ready);
        }
    }
}

/// Takes what the keyboard has. Says no if the user does not want to wait.
fn take(place: &mut Place, options: &Options, kept: bool) -> Result<bool> {
    let mut keys = [0; 8192];
    let room = place.room().min(keys.len());
    let count = read_keyboard(&mut keys[..room]).map_err(error)?;
    let keys = &keys[..count];
    let fate = place.text.fate(match kept {
        true => Fate::Kept,
        false => Fate::Dropped,
    });
    // Among others that nobody wants it is a key, too.
    let among = |key: u8| fate == Fate::Dropped && keys.contains(&(key & 0x1f));
    let leaves = |key| is_ctrl(key, keys) || among(key);
    let left = match fate {
        Fate::Kept => !options.no_detach_key && leaves(BACKSLASH),
        _ => leaves(BACKSLASH) || leaves(C),
    };
    if !left && !options.view {
        place.typed(keys, fate);
    }
    Ok(count > 0 && !left)
}

#[cfg(test)]
#[path = "retry_tests.rs"]
mod tests;
