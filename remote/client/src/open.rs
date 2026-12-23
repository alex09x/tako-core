/*
 * tako-core — remote terminal sessions
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako-core
 * SPDX-License-Identifier: MIT
 */

//! How a connection begins: with the local broker, or with ssh to a host.
use super::client::{Client, FEATURES, REPLY_LIMIT};
use super::messages::Messages;
use super::{local, ssh, wire::*};
use serde_json::json;
use std::io::{self, IsTerminal};
use std::os::{fd::OwnedFd, unix::net::UnixStream};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

/// The ssh under a connection, which ends with it.
pub(crate) struct Carrier {
    process: Child,
    pub messages: Messages,
    /// What is printed as an error gets into the picture of a session.
    one_terminal: bool,
}

impl Carrier {
    /// Starts `ssh`. The terminal may show a session `already`.
    fn start(mut ssh: Command, already: bool) -> io::Result<(UnixStream, Self)> {
        let (stream, other) = UnixStream::pair()?;
        let mut process = ssh
            .stdin(Stdio::from(OwnedFd::from(other.try_clone()?)))
            .stdout(Stdio::from(OwnedFd::from(other)))
            .stderr(Stdio::piped())
            .spawn()?;
        let stderr = process.stderr.take().ok_or(io::ErrorKind::BrokenPipe)?;
        let one_terminal = one_terminal();
        let messages = Messages::of(stderr, io::stderr(), already && one_terminal)?;
        let carrier = Self {
            process,
            messages,
            one_terminal,
        };
        Ok((stream, carrier))
    }
}

/// Whether errors are printed on the terminal that shows a session. Both are
/// the terminal of this process then, also if one was opened as `/dev/tty`.
fn one_terminal() -> bool {
    // SAFETY: the calls only look at the descriptors.
    let session = |fd| unsafe { libc::tcgetsid(fd) };
    io::stderr().is_terminal() && session(1) == session(2)
}

impl Drop for Carrier {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

impl Client {
    /// A connection with the original TRP 1 behaviour.
    pub fn open(host: Option<&str>, start: bool) -> Result<Self> {
        Self::open_with(host, start, &[])
    }

    /// Offers `features`; `enabled` tells which of them the server turned
    /// on. Offering none is the original exchange, byte for byte.
    pub fn open_with(host: Option<&str>, start: bool, features: &[&str]) -> Result<Self> {
        Self::begin(host, start, features, false)?.welcome()
    }

    /// Comes back to a server while the terminal still shows its session. The
    /// user cannot be asked for a password there. Returns at once: there is
    /// something to read as soon as the server is ready for `welcome`.
    pub(crate) fn again(host: Option<&str>) -> Result<Self> {
        Self::begin(host, true, &FEATURES, true)
    }

    fn begin(host: Option<&str>, start: bool, features: &[&str], again: bool) -> Result<Self> {
        let (stream, carrier) = if let Some(host) = host {
            let mut ssh = ssh::command(host, !again)?;
            ssh.arg("exec \"$HOME/.local/bin/tako\" server connect");
            let (stream, carrier) = Carrier::start(ssh, again).map_err(error)?;
            (stream, Some(carrier))
        } else {
            (local::connect(start)?, None)
        };
        stream.set_read_timeout(REPLY_LIMIT).map_err(error)?;
        stream
            .set_write_timeout(Some(Duration::from_secs(15)))
            .map_err(error)?;
        let mut c = Self::over(stream, carrier);
        let mut offer = json!({"version":VERSION});
        if !features.is_empty() {
            offer["features"] = json!(features);
        }
        // If it cannot be sent there is no answer either.
        let _ = c.ask("hello", offer);
        Ok(c)
    }

    /// Reads the answer to `hello`.
    pub(crate) fn welcome(mut self) -> Result<Self> {
        self.hello = self.answer("hello", 0).map_err(|e| self.unreachable(e))?;
        if self.hello["version"] != VERSION {
            return Err("unsupported TRP version".into());
        }
        Ok(self)
    }

    /// Nobody waits for the answer to `hello` any longer.
    pub(crate) fn unanswered(mut self) -> String {
        let e = self.broken(io::ErrorKind::TimedOut.into());
        self.unreachable(e)
    }

    fn unreachable(&self, e: String) -> String {
        match self.lost {
            true => format!("cannot reach the server: {e}"),
            false => e,
        }
    }

    /// The terminal `shows` a session from now on, or no longer.
    pub(crate) fn showing(&self, shows: bool) {
        if let Some(carrier) = &self.carrier {
            carrier.messages.next(shows && carrier.one_terminal);
        }
    }
}

#[cfg(test)]
#[path = "open_tests.rs"]
mod tests;
