// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

//! Opening a terminal stream. A connection that enabled `attach.ready`
//! gets the exact start and the reason of the end of its stream; any other
//! gets the original TRP 1 stream, byte for byte.
use super::fail::{Failure, Result, error, invalid};
use super::open::{busy, open_legacy, open_negotiated};
use super::protocol4 as p4;
use super::server::{Connection, LIMIT_STREAMS};
use super::{runtime as rt, wire::*};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

const LEASE: std::ops::RangeInclusive<u64> = 5..=3600;

/// What a stream opened with `attach.ready` needs besides its bytes.
#[derive(Default)]
pub struct Negotiated {
    pub viewer: bool,
    /// The client has been told where the live output starts.
    pub ready: AtomicBool,
    /// Why the broker itself ended the stream.
    ended: Mutex<Option<&'static str>>,
}

pub struct Stream {
    pub terminal: UnixStream,
    pub interactive: Arc<AtomicBool>,
    exit_reader: Option<UnixStream>,
    pub negotiated: Option<Arc<Negotiated>>,
}

impl Stream {
    pub fn end(&self, reason: &'static str) {
        if let Some(n) = &self.negotiated {
            n.ended.lock().unwrap().get_or_insert(reason);
        }
        // END means the client is leaving. Never wait for a live child to exit.
        if let Some(gate) = &self.exit_reader {
            let _ = gate.shutdown(Shutdown::Read);
        }
        let _ = self.terminal.shutdown(Shutdown::Both);
    }

    /// Input, a size or a terminal description from the client. A viewer's
    /// and anything before the start of the live output breaks the contract.
    /// Returns whether the session got it. A negotiated stream reports its
    /// own end, so one that is over is not an error of the connection.
    pub fn accept(&mut self, tag: u8, data: &[u8]) -> Result<bool> {
        let Some(n) = &self.negotiated else {
            self.interactive.store(true, Ordering::Release);
            return rt::write(&mut self.terminal, tag, data).map(|_| true);
        };
        if n.viewer || !n.ready.load(Ordering::Acquire) {
            self.end("protocol_error");
            return Ok(false);
        }
        self.interactive.store(true, Ordering::Release);
        let sent = rt::put(&mut self.terminal, tag, data);
        // The session's last words, and why it ended, may still be unread.
        if sent.as_ref().is_err_and(|e| !hung_up(e)) {
            // Part of the frame may be out: nothing can follow it.
            self.end("service_interruption");
        }
        Ok(sent.is_ok())
    }
}

fn hung_up(e: &std::io::Error) -> bool {
    use std::io::ErrorKind::{BrokenPipe, ConnectionReset, NotConnected};
    matches!(e.kind(), BrokenPipe | ConnectionReset | NotConnected)
}

impl Connection {
    pub fn attach(
        &mut self,
        n: u32,
        id: &Value,
        name: &str,
        params: &Value,
        method: &str,
    ) -> Result<()> {
        if n == 0 || self.streams.contains_key(&n) {
            return Err(invalid("invalid or occupied stream"));
        }
        if self.streams.len() >= LIMIT_STREAMS {
            let message = format!("{LIMIT_STREAMS} streams per connection");
            return Err(Failure::new("limit_exceeded", message));
        }
        let run = method == "session.run";
        let viewer = method == "session.view";
        self.may_retain(params)?;
        let old = ["sessionId", "resume", "takeover"];
        if run && self.enabled("attach.ready") && old.iter().any(|k| !params[*k].is_null()) {
            return Err(invalid("session.run starts a new session"));
        }
        let request = self.attach_request(params, viewer)?;
        let lease = self.lease(params)?;
        let legacy_lock = if self.enabled("attach.ready") {
            None
        } else {
            Some(rt::lock(&rt::directory()?.join(format!("writer-{name}"))).map_err(|_| busy())?)
        };
        let mut launch = if run {
            let gate = super::launch::Gate::new()?;
            rt::create_inner(name, params, Some(&gate))?;
            // From here on there is a session, whatever happens next.
            Some(gate.accept().map_err(|e| error(e).effects_unknown())?)
        } else {
            None
        };
        let lock = super::signals::gate(name);
        let publishing = lock.lock().unwrap();
        let opened = if self.enabled("attach.ready") {
            open_negotiated(name, params, &request, lease.is_some())
        } else {
            open_legacy(name, params, &request, legacy_lock)
        };
        let opened = opened.map_err(|e| if run { e.effects_unknown() } else { e })?;
        let late = |e: std::io::Error| error(e).effects_unknown();
        let reader = opened.socket.try_clone().map_err(late)?;
        let interactive = Arc::new(AtomicBool::new(true));
        let exit_reader = launch
            .as_ref()
            .map(UnixStream::try_clone)
            .transpose()
            .map_err(late)?;
        let negotiated = opened.details.is_some().then(|| {
            Arc::new(Negotiated {
                viewer,
                ..Negotiated::default()
            })
        });
        self.streams.insert(
            n,
            Stream {
                terminal: opened.socket,
                interactive: interactive.clone(),
                exit_reader,
                negotiated: negotiated.clone(),
            },
        );
        let mut reply = json!({"attached":name,"signal":opened.signal});
        if self.enabled("attach.ready") {
            reply["ready"] = json!(opened.details.is_some());
        }
        for (key, value) in opened.details.iter().flat_map(|v| v.as_object().unwrap()) {
            reply[key] = value.clone();
        }
        self.send(Frame::reply(n, id, Ok(reply)))?;
        let subscription = super::signals::subscribe(name, n, self.tx.clone());
        drop(publishing);
        if let Some(gate) = launch.as_mut()
            && gate.write_all(&[1]).is_err()
        {
            self.streams.remove(&n);
            if negotiated.is_some() {
                self.send(notification(n, "session.end", json!({"reason":"unknown"})))?;
            }
            return self.send(Frame::packet(n, END, &[]));
        }
        if let Some(lease) = lease {
            self.watch_lease(n, lease);
        }
        let done = self.finish.clone();
        let tx = self.tx.clone();
        let lock = opened.lock;
        thread::spawn(move || {
            let ended = super::batch::forward(reader, n, &interactive, &tx, negotiated.as_deref());
            drop(subscription);
            drop(lock);
            // The program ended, or the session does not say. After a
            // takeover it runs on, and its status is not this stream's.
            let over = ended.as_ref().is_none_or(|end| {
                matches!(
                    end["reason"].as_str(),
                    Some("exited" | "signaled" | "unknown")
                )
            });
            let mut code = [0];
            let exit = if launch
                .as_mut()
                .is_some_and(|gate| over && gate.read_exact(&mut code).is_ok())
            {
                &code[..]
            } else {
                &[]
            };
            if let Some(negotiated) = negotiated {
                let own = *negotiated.ended.lock().unwrap();
                let end = ended.unwrap_or_else(|| json!({"reason":own.unwrap_or("unknown")}));
                let _ = tx.send(notification(n, "session.end", end));
            }
            // The client may open the next stream as soon as it has the END.
            let _ = done.send(n);
            let _ = tx.send(Frame::packet(n, END, exit));
        });
        Ok(())
    }

    /// Everything the client asked for, checked before anything happens.
    fn attach_request(&self, params: &Value, viewer: bool) -> Result<p4::Attach> {
        let mut request = p4::Attach::default();
        if viewer {
            self.need("session.view")?;
            request.flags = p4::VIEW;
            request.size = vec![0; 8];
            request.id = p4::parse_id(&params["sessionId"])?;
            return Ok(request);
        }
        request.size = parse_size(&params["size"]).ok_or_else(|| invalid("invalid PTY size"))?;
        let resume = &params["resume"];
        if !resume.is_null() {
            self.need("attach.resume")?;
            request.flags |= p4::RESUME;
            request.epoch = p4::parse_u64(&resume["epoch"], "resume.epoch")?;
            request.output = p4::parse_u64(&resume["outputOffset"], "resume.outputOffset")?;
        }
        if params["takeover"] == true {
            self.need("attach.takeover")?;
            request.flags |= p4::TAKEOVER;
        }
        if params["accepted"] == true {
            self.need("attach.resume")?;
            request.flags |= p4::ACK;
        }
        match params["replies"].as_str() {
            Some("session") => {
                self.need("terminal.replies")?;
                request.flags |= p4::REPLIES;
            }
            None | Some("client") => {}
            Some(_) => return Err(invalid("replies is \"session\" or \"client\"")),
        }
        if !params["terminal"].is_null() {
            self.need("terminal.replies")?;
            request.terminal = p4::terminal(&params["terminal"])?;
        }
        if !params["modes"].is_null() {
            self.need("terminal.modes")?;
            request.modes = Some(p4::modes(&params["modes"])?);
        }
        if !params["sessionId"].is_null() {
            self.need("session.id")?;
            request.id = p4::parse_id(&params["sessionId"])?;
        } else if request.flags & (p4::RESUME | p4::TAKEOVER) != 0 {
            return Err(invalid("resume and takeover need the sessionId"));
        }
        Ok(request)
    }

    fn lease(&self, params: &Value) -> Result<Option<Duration>> {
        if params["lease"].is_null() {
            return Ok(None);
        }
        self.need("attach.lease")?;
        let seconds = params["lease"].as_u64().filter(|s| LEASE.contains(s));
        let seconds = seconds.ok_or_else(|| invalid("lease is 5 to 3600 seconds"))?;
        Ok(Some(Duration::from_secs(seconds)))
    }

    /// Ends the stream once the whole connection has been silent for the
    /// lease: a client that is gone must not keep others out.
    fn watch_lease(&self, n: u32, lease: Duration) {
        let Some(stream) = self.streams.get(&n) else {
            return;
        };
        let (Some(negotiated), Ok(terminal)) = (&stream.negotiated, stream.terminal.try_clone())
        else {
            return;
        };
        let alive = Arc::downgrade(negotiated);
        let seen = self.seen.clone();
        let stream = Stream {
            terminal,
            interactive: stream.interactive.clone(),
            exit_reader: stream.exit_reader.as_ref().and_then(|g| g.try_clone().ok()),
            negotiated: None,
        };
        thread::spawn(move || {
            loop {
                let silent = seen.lock().unwrap().elapsed();
                let Some(negotiated) = alive.upgrade() else {
                    return;
                };
                if silent >= lease {
                    negotiated
                        .ended
                        .lock()
                        .unwrap()
                        .get_or_insert("lease_expired");
                    return stream.end("lease_expired");
                }
                drop(negotiated);
                thread::sleep((lease - silent).min(Duration::from_secs(1)));
            }
        });
    }
}

pub fn notification(n: u32, method: &str, params: Value) -> Frame {
    Frame::json(n, json!({"jsonrpc":"2.0","method":method,"params":params}))
}
