// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

use super::fit::Grid;
use super::open::Carrier;
use super::send::Unsent;
use super::terminal::Pause;
use super::wire::*;
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::io;
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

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

pub(crate) const REPLY_LIMIT: Option<Duration> = Some(Duration::from_secs(60));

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
    pub(crate) unsent: Unsent,
    partial: Partial,
    pub(crate) carrier: Option<Carrier>,
    id: u64,
    pub(crate) channel: u32,
    /// The last stream that was left before its answer.
    left: u32,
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
        let _ = self.stream.shutdown(Shutdown::Both);
    }
}

impl Client {
    pub(crate) fn over(stream: UnixStream, carrier: Option<Carrier>) -> Self {
        Self {
            stream,
            unsent: Unsent::default(),
            partial: Partial::default(),
            carrier,
            id: 0,
            channel: 0,
            left: 0,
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

    /// Reads once, and returns a frame if it is whole then. What still comes on
    /// a stream that was left is dropped.
    fn read(&mut self) -> io::Result<Option<Frame>> {
        let frame = self.partial.read(&mut self.stream)?;
        Ok(frame.filter(|frame| frame.stream == 0 || frame.stream > self.left))
    }

    /// The connection is of no use any more. The best reason is the one that
    /// ssh gives.
    pub(crate) fn broken(&mut self, e: io::Error) -> String {
        use io::ErrorKind::*;
        self.lost = true;
        let ssh = self.carrier.as_ref().and_then(|ssh| ssh.messages.reason());
        ssh.unwrap_or_else(|| match e.kind() {
            UnexpectedEof | ConnectionReset | BrokenPipe => "the server hung up".into(),
            WouldBlock | TimedOut => "the server does not answer".into(),
            _ => error(e),
        })
    }

    pub fn call(&mut self, method: &str, params: Value) -> Result<Value> {
        let stream = self.ask(method, params)?;
        self.answer(method, stream)
    }

    /// Sends a request. Returns the stream that its `answer` belongs to.
    pub(crate) fn ask(&mut self, method: &str, params: Value) -> Result<u32> {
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
        Ok(n)
    }

    pub(crate) fn answer(&mut self, method: &str, n: u32) -> Result<Value> {
        loop {
            if let Some(answer) = self.answered(method, n)? {
                return Ok(answer);
            }
        }
    }

    /// The same for a request that the user need not wait for: `wait` looks at
    /// the keyboard meanwhile. Returns `None` if the user has left.
    pub(crate) fn answer_or_leave(
        &mut self,
        method: &str,
        n: u32,
        mut wait: impl FnMut(&UnixStream, Instant) -> Result<Pause>,
    ) -> Result<Option<Value>> {
        let limit = self.stream.read_timeout().ok().flatten().or(REPLY_LIMIT);
        let until = Instant::now() + limit.unwrap_or_default();
        loop {
            let answer = match wait(&self.stream, until)? {
                Pause::Ready => self.answered(method, n)?,
                Pause::Over => return Err(self.silent(method, io::ErrorKind::TimedOut.into())),
                Pause::Left => {
                    if n != 0 {
                        // The server may be attaching the session. It reads
                        // this after that.
                        let _ = self.leave();
                        self.left = n;
                    }
                    return Ok(None);
                }
            };
            if answer.is_some() {
                return Ok(answer);
            }
        }
    }

    /// There will be no answer to `method`.
    fn silent(&mut self, method: &str, e: io::Error) -> String {
        let e = self.broken(e);
        match method {
            "hello" => e,
            _ => format!("no reply to {method}, which is not retried: {e}"),
        }
    }

    /// Reads once, and returns the answer if it is there then.
    fn answered(&mut self, method: &str, n: u32) -> Result<Option<Value>> {
        let read = self.read();
        let Some(reply) = read.map_err(|e| self.silent(method, e))? else {
            return Ok(None);
        };
        if reply.kind != JSON || (reply.stream != n && reply.stream != 0) {
            return Err("unexpected response".into());
        }
        let value: Value = serde_json::from_slice(&reply.data).map_err(error)?;
        if value["method"].is_string() && value["id"].is_null() {
            self.notices.push_back(value);
            return Ok(None);
        }
        // The answer to a ping sent while the last stream was open.
        if value["id"].as_u64().is_some_and(|id| id < self.id) {
            return Ok(None);
        }
        if reply.stream != n {
            return Err("unexpected response".into());
        }
        if value["id"] != self.id || value["jsonrpc"] != "2.0" {
            return Err("response id mismatch".into());
        }
        if let Some(msg) = value["error"]["message"].as_str() {
            self.refusal = value["error"]["data"].clone();
            return Err(msg.to_owned());
        }
        let result = value.get("result").cloned().ok_or("missing result")?;
        self.attached = n != 0;
        Ok(Some(result))
    }

    /// Tells the server that the client is there, without waiting: the reply
    /// arrives as an ordinary `Event::Notice`.
    pub fn ping(&mut self) -> Result<()> {
        let ping = self.next_ping();
        self.send(ping)
    }

    pub(crate) fn next_ping(&mut self) -> Frame {
        self.id += 1;
        let ping = json!({"jsonrpc":"2.0","id":self.id,"method":"connection.ping","params":{}});
        Frame::json(0, ping)
    }

    pub fn input(&mut self, data: &[u8]) -> Result<()> {
        if !self.attached {
            return Err("no active terminal".into());
        }
        self.send(Frame::packet(self.channel, INPUT, data))
    }

    /// The next thing the open stream delivers.
    pub fn event(&mut self) -> Result<Event> {
        loop {
            if let Some(event) = self.arrived()? {
                return Ok(event);
            }
        }
    }

    /// Reads once, and returns the next event if it is there then.
    pub(crate) fn arrived(&mut self) -> Result<Option<Event>> {
        if !self.attached {
            return Err("no active terminal".into());
        }
        if let Some(notice) = self.notices.pop_front() {
            return Ok(Some(Event::Notice(notice)));
        }
        let read = self.read();
        let Some(frame) = read.map_err(|e| self.broken(e))? else {
            return Ok(None);
        };
        if frame.stream != self.channel && (frame.stream != 0 || frame.kind != JSON) {
            return Err("unexpected stream".into());
        }
        Ok(Some(match frame.kind {
            OUTPUT => Event::Output(frame.data),
            RESIZE => Event::Resize,
            JSON => {
                let message: Value = serde_json::from_slice(&frame.data).map_err(error)?;
                if message["method"] == "session.signal" && message["jsonrpc"] == "2.0" {
                    (self.callbacks.signal)(&message["params"]);
                }
                Event::Notice(message)
            }
            END => {
                self.attached = false;
                Event::End(frame.data)
            }
            _ => return Err("unexpected stream response".into()),
        }))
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
        let frame = loop {
            if let Some(frame) = self.read().transpose() {
                break frame;
            }
        };
        // The next call has to notice a dead connection again. macOS refuses
        // this on a closed one, which every later read reports by itself.
        let _ = self.stream.set_read_timeout(REPLY_LIMIT);
        let frame = frame.map_err(|e| self.broken(e))?;
        if frame.stream != 0 || frame.kind != JSON {
            return Err("unexpected stream".into());
        }
        serde_json::from_slice(&frame.data).map_err(error)
    }
}
