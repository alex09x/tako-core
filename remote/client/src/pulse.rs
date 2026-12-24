/*
 * tako-core — remote terminal sessions
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako-core
 * SPDX-License-Identifier: MIT
 */

//! Whether the server is still there. A network that has changed, or a laptop
//! that has slept, can leave a connection that is only silent.
use std::time::{Duration, Instant};

/// Seconds the server keeps the writer's place after hearing nothing.
pub(crate) const LEASE: u64 = 30;
/// The server is asked this often.
const PING: Duration = Duration::from_secs(5);
/// It has this long for a sign of life, which need not be the answer.
const PATIENCE: Duration = Duration::from_secs(10);
/// A longer time without a look at the connection is no silence of the server:
/// somebody had stopped the client, or the computer had no time for it.
const LOOK: Duration = Duration::from_secs(1);

pub(crate) struct Pulse {
    asked: Instant,
    looked: Instant,
    /// How long nothing has come since the first open question.
    silent: Option<Duration>,
}

/// What is to be done now.
#[derive(Debug, PartialEq)]
pub(crate) enum Beat {
    Nothing,
    Ask,
    /// The connection is dead.
    GiveUp,
}

impl Pulse {
    pub(crate) fn new(now: Instant) -> Self {
        Self {
            asked: now,
            looked: now,
            silent: None,
        }
    }

    /// The server has sent something. Also if nobody listens to it just now.
    pub(crate) fn heard(&mut self) {
        self.silent = None;
    }

    /// To be called after every look at the connection.
    pub(crate) fn beat(&mut self, now: Instant) -> Beat {
        let passed = now - self.looked;
        self.looked = now;
        if let Some(silent) = &mut self.silent {
            if passed <= LOOK {
                *silent += passed;
            }
            if *silent > PATIENCE {
                return Beat::GiveUp;
            }
        }
        if now - self.asked < PING {
            return Beat::Nothing;
        }
        self.asked = now;
        self.silent.get_or_insert_default();
        Beat::Ask
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a client does in each of the first seconds, if the server answers
    /// in the seconds that `answers` names.
    fn beats(answers: &[u64], until: u64) -> Vec<(u64, Beat)> {
        let start = Instant::now();
        let mut pulse = Pulse::new(start);
        let mut all = Vec::new();
        for second in 0..=until {
            if answers.contains(&second) {
                pulse.heard();
            }
            match pulse.beat(start + Duration::from_secs(second)) {
                Beat::Nothing => {}
                beat => all.push((second, beat)),
            }
        }
        all
    }

    #[test]
    fn a_server_that_answers_is_asked_again_and_again() {
        let asked = [5, 10, 15, 20, 25, 30].map(|second| (second, Beat::Ask));
        assert_eq!(beats(&[5, 14, 15, 24, 25], 30), asked);
        assert!(LEASE >= 3 * PING.as_secs());
    }

    #[test]
    fn a_silent_server_is_given_up() {
        use Beat::*;
        assert_eq!(
            beats(&[], 16),
            [(5, Ask), (10, Ask), (15, Ask), (16, GiveUp)]
        );
        // Its last word was the output of a program.
        let after = [(5, Ask), (10, Ask), (15, Ask), (20, Ask), (21, GiveUp)];
        assert_eq!(beats(&[7], 21), after);
    }

    #[test]
    fn a_break_of_the_client_is_no_silence() {
        let mut now = Instant::now();
        let mut pulse = Pulse::new(now);
        let mut after = |seconds| {
            now += Duration::from_secs(seconds);
            pulse.beat(now)
        };
        assert_eq!([after(60), after(3600)], [Beat::Ask, Beat::Ask]);
        // From now on it looks every second.
        let more: Vec<_> = (1..=11).map(|_| after(1)).collect();
        assert!(!more[..10].contains(&Beat::GiveUp));
        assert_eq!(more[10], Beat::GiveUp);
    }
}
