/*
 * tako-core — remote terminal sessions
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako-core
 * SPDX-License-Identifier: MIT
 */

//! Frames on their way to the server. A connection that is stuck takes nothing
//! more after some keys, and the user's terminal does not wait for it.
use super::client::Client;
use super::wire::{END, Frame, Result};
use std::collections::VecDeque;
use std::io::{self, ErrorKind, Write};
use std::os::{fd::AsRawFd, unix::net::UnixStream};
use std::time::{Duration, Instant};

/// More does not wait here. A session that tells how much input it holds stays
/// far below that.
const MOST: usize = 4 << 20;
/// The user who has left waits this long until the server knows.
const FAREWELL: Duration = Duration::from_secs(1);

/// What the connection has not taken yet.
#[derive(Default)]
pub(crate) struct Unsent {
    bytes: VecDeque<u8>,
    /// Bytes that have gone out so far.
    pub sent: u64,
}

impl Unsent {
    pub fn room(&self) -> usize {
        MOST.saturating_sub(self.bytes.len())
    }

    /// Hands everything to `write`, until that fails.
    fn go(&mut self, mut write: impl FnMut(&[u8]) -> io::Result<usize>) -> io::Result<()> {
        while !self.bytes.is_empty() {
            match write(self.bytes.as_slices().0) {
                Ok(0) => return Err(ErrorKind::WriteZero.into()),
                Ok(count) => {
                    self.bytes.drain(..count);
                    self.sent += count as u64;
                }
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }
}

impl Client {
    /// Sends `frame`, after everything that is still here, and waits for that.
    pub(crate) fn send(&mut self, frame: Frame) -> Result<()> {
        let kept = frame.write(&mut self.unsent.bytes);
        let sent = kept.and_then(|_| self.unsent.go(|data| self.stream.write(data)));
        sent.map_err(|e| self.broken(e))
    }

    /// Sends `frame` as far as the connection takes it now. The rest is for
    /// `flush`.
    pub(crate) fn put(&mut self, frame: Frame) -> Result<()> {
        let kept = frame.write(&mut self.unsent.bytes);
        kept.map_err(|e| self.broken(e))?;
        self.flush().map(|_| ())
    }

    /// Sends what the connection takes now. Returns whether there is more.
    pub(crate) fn flush(&mut self) -> Result<bool> {
        match self.unsent.go(|data| write_now(&self.stream, data)) {
            Ok(()) => Ok(false),
            Err(e) if e.kind() == ErrorKind::WouldBlock => Ok(true),
            Err(e) => Err(self.broken(e)),
        }
    }

    /// Ends the stream for a user who has left.
    pub(crate) fn leave(&mut self) -> Result<()> {
        let until = Instant::now() + FAREWELL;
        self.put(Frame::packet(self.channel, END, &[]))?;
        while self.flush()? {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(self.broken(ErrorKind::TimedOut.into()));
            }
            wait_for_room(&self.stream, left);
        }
        Ok(())
    }
}

/// Never waits, although reading from the same stream does. macOS ignores
/// MSG_DONTWAIT when something is sent.
fn write_now(mut stream: &UnixStream, data: &[u8]) -> io::Result<usize> {
    stream.set_nonblocking(true)?;
    let count = stream.write(data);
    stream.set_nonblocking(false)?;
    count
}

fn wait_for_room(stream: &UnixStream, time: Duration) {
    let mut poll = libc::pollfd {
        fd: stream.as_raw_fd(),
        events: libc::POLLOUT,
        revents: 0,
    };
    // SAFETY: one initialized descriptor. An error shows at the next write.
    unsafe { libc::poll(&mut poll, 1, time.as_millis() as i32 + 1) };
}

#[cfg(test)]
#[path = "send_tests.rs"]
mod tests;
