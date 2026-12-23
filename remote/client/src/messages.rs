/*
 * tako-core — remote terminal sessions
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako-core
 * SPDX-License-Identifier: MIT
 */

//! What ssh prints. It knows nothing of the session that the terminal shows,
//! and would write into the middle of the picture.
use std::io::{self, Read, Write};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// Of a longer text only the end is kept.
const MOST: usize = 4096;
/// How long to wait for the reason after a connection has failed. An ssh that
/// takes longer has not noticed it yet.
const REST: Duration = Duration::from_millis(500);

#[derive(Default)]
struct Text {
    /// It is not printed.
    quiet: bool,
    kept: Vec<u8>,
    /// Nothing more can come.
    over: bool,
}

#[derive(Default)]
struct Shared {
    text: Mutex<Text>,
    more: Condvar,
    /// Held while something is printed.
    printing: Mutex<()>,
}

#[derive(Clone)]
pub(crate) struct Messages(Arc<Shared>);

impl Messages {
    /// Takes everything that comes from `source`, and copies it to `out` unless
    /// it is to be `quiet`.
    pub(crate) fn of(
        mut source: impl Read + Send + 'static,
        mut out: impl Write + Send + 'static,
        quiet: bool,
    ) -> io::Result<Self> {
        let messages = Self(Arc::default());
        messages.text().quiet = quiet;
        let own = messages.clone();
        std::thread::Builder::new().spawn(move || {
            let mut part = [0; 1024];
            loop {
                match source.read(&mut part) {
                    Ok(0) => break,
                    // `out` may take nothing for a long time, and nobody who
                    // wants the reason of a failure waits for that.
                    Ok(count) => {
                        let _printing = own.printing();
                        if own.keep(&part[..count]) {
                            let _ = out.write_all(&part[..count]);
                        }
                    }
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                    Err(_) => break,
                }
            }
            own.text().over = true;
            own.0.more.notify_all();
        })?;
        Ok(messages)
    }

    fn text(&self) -> MutexGuard<'_, Text> {
        self.0.text.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn printing(&self) -> MutexGuard<'_, ()> {
        (self.0.printing.lock()).unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether this `part` is to be printed as well.
    fn keep(&self, part: &[u8]) -> bool {
        let mut text = self.text();
        text.kept.extend(part);
        let over = text.kept.len().saturating_sub(MOST);
        text.kept.drain(..over);
        !text.quiet
    }

    /// Something else begins, and what has been said is no reason for its end.
    /// Nothing is printed any more when this has returned, if it is `quiet`.
    pub(crate) fn next(&self, quiet: bool) {
        let _printing = quiet.then(|| self.printing());
        let mut text = self.text();
        text.quiet = quiet;
        text.kept.clear();
    }

    #[cfg(test)]
    pub(crate) fn quiet(&self) -> bool {
        self.text().quiet
    }

    /// Waits until ssh has said everything about a failure. Returns the last
    /// line of it.
    pub(crate) fn reason(&self) -> Option<String> {
        let more = |text: &mut Text| !text.over;
        let (text, _) = (self.0.more)
            .wait_timeout_while(self.text(), REST, more)
            .unwrap_or_else(PoisonError::into_inner);
        if !text.over {
            return None;
        }
        let kept = String::from_utf8_lossy(&text.kept);
        let line = kept.lines().rfind(|line| !line.trim().is_empty())?;
        Some(line.chars().filter(|c| !c.is_control()).collect())
    }
}

#[cfg(test)]
#[path = "messages_tests.rs"]
mod tests;
