// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

use super::fit::Grid;
use super::ssh::ssh;
use super::{local, wire::*};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::os::{fd::OwnedFd, unix::net::UnixStream};
use std::process::{Child, Stdio};
use std::time::Duration;

/// Everything a client may ask a newer server to turn on.
pub const FEATURES: [&str; 10] = [
    "attach.ready",
    "attach.resume",
    "attach.takeover",
    "attach.lease",
    "terminal.replies",
    "terminal.modes",
    "session.id",
    "session.view",
    "session.retain",
    "metadata.v1",
];

/// The parameters of a new session, with what it has to know about the terminal
/// that this program runs in.
pub(crate) fn like_here(mut params: Value) -> Value {
    if std::env::var_os("TAKO_GRAPHEME_WIDTH").is_some_and(|width| width == "legacy") {
        params["graphemeClusters"] = json!(false);
    }
    params
}

pub(super) const REPLY_LIMIT: Option<Duration> = Some(Duration::from_secs(60));

/// What the program around a client is told besides the output.
#[derive(Clone, Copy)]
pub struct Callbacks {
    /// The status, the progress or a message of an agent in the session.
    pub signal: fn(&Value),
    /// The rows and columns of the session that a viewer shows, and `None`
    /// when it stops. The client asks its terminal for them as well, but in
    /// the output, where any program can print the same. A program that draws
    /// the terminal itself can tell from here who wants another size.
    pub grid: fn(Option<Grid>),
}

impl Default for Callbacks {
    fn default() -> Self {
        Self {
            signal: |_| {},
            grid: |_| {},
        }
    }
}

pub struct Client {
    pub(crate) stream: UnixStream,
    child: Option<Child>,
    id: u64,
    pub(crate) channel: u32,
    pub(crate) attached: bool,
    pub hello: Value,
    /// The connection failed, as opposed to the server refusing something.
    pub lost: bool,
    /// The `data` of the last refusal: `code`, `retriable`, `effects`.
    pub refusal: Value,
    /// Notifications that arrived while a reply was awaited.
    notices: VecDeque<Value>,
    pub(crate) callbacks: Callbacks,
}

/// What an open stream delivers.
#[derive(Debug, PartialEq)]
pub enum Event {
    Output(Vec<u8>),
    /// A JSON-RPC message, for the stream or for the whole connection.
    Notice(Value),
    /// The server asks for the current size.
    Resize,
    /// The stream is over; carries the exit code of `session.run`.
    End(Vec<u8>),
}

#[cfg(test)]
#[path = "output_tests.rs"]
mod output_tests;

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.stream.shutdown(std::net::Shutdown::Both);
        if let Some(child) = &mut self.child {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Client {
    fn over(stream: UnixStream, child: Option<Child>) -> Self {
        Self {
            stream,
            child,
            id: 0,
            channel: 0,
            attached: false,
            hello: Value::Null,
            lost: false,
            refusal: Value::Null,
            notices: VecDeque::new(),
            callbacks: Callbacks::default(),
        }
    }

    pub fn with_signals(mut self, callback: fn(&Value)) -> Self {
        self.callbacks.signal = callback;
        self
    }

    pub fn with_callbacks(mut self, callbacks: Callbacks) -> Self {
        self.callbacks = callbacks;
        self
    }

    pub fn list(&mut self) -> Result<Value> {
        self.call("session.list", json!({}))
    }
    pub fn info(&mut self, name: &str) -> Result<Value> {
        self.call("session.info", json!({"name":name}))
    }
    pub fn snapshot(&mut self, name: &str) -> Result<Value> {
        self.call("session.snapshot", json!({"name":name}))
    }
    pub fn close(&mut self, name: &str) -> Result<Value> {
        self.call("session.close", json!({"name":name}))
    }
    pub fn create(&mut self, name: &str, argv: &[&str], cwd: Option<&str>) -> Result<Value> {
        let params = json!({"name":name,"argv":argv,"cwd":cwd});
        self.call("session.create", like_here(params))
    }

    /// A connection with the original TRP 1 behaviour.
    pub fn open(host: Option<&str>, start: bool) -> Result<Self> {
        Self::open_with(host, start, &[])
    }

    /// Offers `features`; `enabled` tells which of them the server turned
    /// on. Offering none is the original exchange, byte for byte.
    pub fn open_with(host: Option<&str>, start: bool, features: &[&str]) -> Result<Self> {
        let (stream, child) = if let Some(host) = host {
            let (a, b) = UnixStream::pair().map_err(error)?;
            let input = OwnedFd::from(b.try_clone().map_err(error)?);
            let output = OwnedFd::from(b);
            let child = ssh(host)?
                .arg("exec \"$HOME/.local/bin/tako\" server connect")
                .stdin(Stdio::from(input))
                .stdout(Stdio::from(output))
                .spawn()
                .map_err(error)?;
            (a, Some(child))
        } else {
            (local::connect(start)?, None)
        };
        stream.set_read_timeout(REPLY_LIMIT).map_err(error)?;
        stream
            .set_write_timeout(Some(Duration::from_secs(15)))
            .map_err(error)?;
        let mut c = Self::over(stream, child);
        let mut offer = json!({"version":VERSION});
        if !features.is_empty() {
            offer["features"] = json!(features);
        }
        c.hello = c.call("hello", offer)?;
        if c.hello["version"] != VERSION {
            return Err("unsupported TRP version".into());
        }
        Ok(c)
    }

    pub fn enabled(&self, feature: &str) -> bool {
        let enabled = self.hello["enabled"].as_array();
        enabled.is_some_and(|v| v.iter().any(|f| f == feature))
    }

    pub fn need(&self, feature: &str) -> Result<()> {
        if self.enabled(feature) {
            return Ok(());
        }
        Err(format!("the server does not offer {feature}; update it"))
    }

    pub(crate) fn send(&mut self, frame: Frame) -> Result<()> {
        frame.write(&mut self.stream).map_err(|e| {
            self.lost = true;
            error(e)
        })
    }

    fn receive(&mut self) -> Result<Frame> {
        Frame::read(&mut self.stream).map_err(|e| {
            self.lost = true;
            error(e)
        })
    }

    pub fn call(&mut self, method: &str, params: Value) -> Result<Value> {
        if self.attached {
            return Err("stream active: use another client or drain through END".into());
        }
        self.id += 1;
        self.refusal = Value::Null;
        let n = if matches!(method, "session.attach" | "session.run" | "session.view") {
            self.channel = self
                .channel
                .checked_add(1)
                .ok_or("reconnect: no stream IDs left")?;
            self.channel
        } else {
            0
        };
        self.send(Frame::json(
            n,
            json!({"jsonrpc":"2.0","id":self.id,"method":method,"params":params}),
        ))?;
        let value = loop {
            let reply = self
                .receive()
                .map_err(|e| format!("no reply to {method}: {e}; not retried"))?;
            if reply.kind != JSON || (reply.stream != n && reply.stream != 0) {
                return Err("unexpected response".into());
            }
            let value: Value = serde_json::from_slice(&reply.data).map_err(error)?;
            if value["method"].is_string() && value["id"].is_null() {
                self.notices.push_back(value);
                continue;
            }
            // The answer to a ping sent while the last stream was open.
            if value["id"].as_u64().is_some_and(|id| id < self.id) {
                continue;
            }
            if reply.stream != n {
                return Err("unexpected response".into());
            }
            break value;
        };
        if value["id"] != self.id || value["jsonrpc"] != "2.0" {
            return Err("response id mismatch".into());
        }
        if let Some(msg) = value["error"]["message"].as_str() {
            self.refusal = value["error"]["data"].clone();
            return Err(msg.to_owned());
        }
        let result = value.get("result").cloned().ok_or("missing result")?;
        self.attached = n != 0;
        Ok(result)
    }

    /// Tells the server that the client is there, without waiting: the reply
    /// arrives as an ordinary `Event::Notice`.
    pub fn ping(&mut self) -> Result<()> {
        self.id += 1;
        let ping = json!({"jsonrpc":"2.0","id":self.id,"method":"connection.ping","params":{}});
        self.send(Frame::json(0, ping))
    }

    pub fn input(&mut self, data: &[u8]) -> Result<()> {
        if !self.attached {
            return Err("no active terminal".into());
        }
        self.send(Frame::packet(self.channel, INPUT, data))
    }

    /// The next thing the open stream delivers.
    pub fn event(&mut self) -> Result<Event> {
        if !self.attached {
            return Err("no active terminal".into());
        }
        if let Some(notice) = self.notices.pop_front() {
            return Ok(Event::Notice(notice));
        }
        let frame = self.receive()?;
        if frame.stream != self.channel && (frame.stream != 0 || frame.kind != JSON) {
            return Err("unexpected stream".into());
        }
        match frame.kind {
            OUTPUT => Ok(Event::Output(frame.data)),
            RESIZE => Ok(Event::Resize),
            JSON => {
                let message: Value = serde_json::from_slice(&frame.data).map_err(error)?;
                if message["method"] == "session.signal" && message["jsonrpc"] == "2.0" {
                    (self.callbacks.signal)(&message["params"]);
                }
                Ok(Event::Notice(message))
            }
            END => {
                self.attached = false;
                Ok(Event::End(frame.data))
            }
            _ => Err("unexpected stream response".into()),
        }
    }

    pub fn output(&mut self) -> Result<Vec<u8>> {
        loop {
            match self.event()? {
                Event::Output(data) => return Ok(data),
                Event::Resize => return Ok(Vec::new()),
                Event::Notice(_) => {}
                Event::End(_) => return Err("session ended".into()),
            }
        }
    }

    /// The next notification for the connection, such as `metadata.changed`.
    /// Waits as long as it takes.
    pub fn notice(&mut self) -> Result<Value> {
        if self.attached {
            return Err("stream active: read its events".into());
        }
        if let Some(notice) = self.notices.pop_front() {
            return Ok(notice);
        }
        wait_forever(&self.stream);
        let frame = self.receive();
        // The next call has to notice a dead connection again. macOS refuses
        // this on a closed one, which every later read reports by itself.
        let _ = self.stream.set_read_timeout(REPLY_LIMIT);
        let frame = frame?;
        if frame.stream != 0 || frame.kind != JSON {
            return Err("unexpected stream".into());
        }
        serde_json::from_slice(&frame.data).map_err(error)
    }
}
