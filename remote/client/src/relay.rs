// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

//! One stream between the user's own terminal and a session.
use super::client::{Client, Event, REPLY_LIMIT};
use super::interactive::Options;
use super::keys::{BACKSLASH, is_ctrl};
use super::resume::{Place, Start};
use super::terminal::{Early, Pause, Raw, Shape, pause, read_keyboard, readable};
use super::wire::*;
use serde_json::{Value, json};
use std::io::{self, IsTerminal, Write};
use std::os::fd::AsRawFd;
use std::time::{Duration, Instant};

/// Seconds the server keeps the writer's place after hearing nothing.
pub(crate) const LEASE: u64 = 30;
const PING: Duration = Duration::from_secs(10);
/// Makes the terminal forget what was drawn before.
const RESET: &[u8] = b"\x1bc";
/// The same for the user's own screen: its history stays.
const CLEAR: &[u8] = b"\x1b[!p\x1b[2J\x1b[H";

impl Client {
    /// One stream from its request to its end. The connection stays usable.
    pub(crate) fn interact(
        &mut self,
        method: &str,
        params: Value,
        place: &mut Place,
        options: Options,
    ) -> Result<u8> {
        let result = self.relay(method, params, place, options);
        let _ = self.stream.set_read_timeout(REPLY_LIMIT);
        result.map_err(|e| match self.lost {
            true => format!("the connection is lost: {e}"),
            false => e,
        })
    }

    fn relay(
        &mut self,
        method: &str,
        mut params: Value,
        place: &mut Place,
        options: Options,
    ) -> Result<u8> {
        let running = method == "session.run";
        let keyboard = io::stdin().is_terminal();
        let now = Shape::now();
        // The session heard of no change since the last connection.
        place.look(now, false);
        place.connect(options.resend);
        if place.known() {
            params["resume"] = place.resume();
        }
        if !options.view {
            params["size"] = size_json(&now.size, self.enabled("attach.ready"));
        }
        if running {
            params["pipe_input"] = json!(!keyboard);
        }
        let answer = self.ask(method, params)?;
        let mut early = Early {
            room: place.room(),
            all: options.no_detach_key,
            ..Early::default()
        };
        let wait = |stream: &_, until| match running {
            // Ctrl+C ends the client as long as the keyboard is not raw.
            true => Ok(Pause::Ready),
            false => pause(Some(stream), until, Some(&mut early)),
        };
        let answer = self.answer_or_leave(method, answer, wait);
        if !options.view {
            // Also for the next connection, if this one does not answer.
            place.typed(&early.keys);
        }
        let Some(attached) = answer? else {
            (place.left, place.unheard) = (true, place.known());
            return Ok(0);
        };
        // A pipe has no key.
        let detaches = !options.no_detach_key && (!running || keyboard);
        if running && detaches {
            let name = attached["attached"].as_str().unwrap_or("");
            eprintln!("Session {name} (Ctrl+\\ to detach)");
        }
        self.showing(true);
        (self.callbacks.signal)(&attached["signal"]);
        wait_forever(&self.stream);
        let _guard = if running { Some(Raw::enter()?) } else { None };
        let mut stdout = io::stdout().lock();
        let first = match place.begin(&attached) {
            // A new program has nothing to restore.
            Start::Clear if !running => CLEAR,
            Start::Reset => RESET,
            _ => b"",
        };
        if place.ready {
            self.send_due(place)?;
        }
        // What a viewer's terminal gets as soon as it has the session's grid.
        let mut held = None;
        let watching = options.view && stdout.is_terminal();
        if watching {
            self.aim(place, &attached);
            held = Some(first);
        } else {
            show(&mut stdout, place, first)?;
        }
        // The end is asked for: the terminal has had another size.
        let mut leaving = false;
        let mut input = [0; 8192];
        let mut partial_line = false;
        let mut finished = false;
        let mut end = Value::Null;
        let mut pinged = Instant::now();
        let mut heard = Instant::now();
        let pings = options.reconnect && self.enabled("attach.lease");
        loop {
            if let Some(first) = held {
                // Until then nobody listens to the server, which can wait.
                heard = Instant::now();
                if place.fit.step(&mut stdout, Shape::now(), heard)? {
                    show(&mut stdout, place, first)?;
                    held = None;
                }
            }
            let room = match options.view {
                true => input.len(),
                // A pipe has no key to leave with, and its end would come
                // before the session has got the rest.
                false if !place.ready && !keyboard => 0,
                // Nothing is read that the session does not agree to hold.
                false => place.room().min(input.len()),
            };
            // The end of the input takes up to two bytes.
            let open = room > 1;
            let listen = if open && !finished { 0 } else { -1 };
            let (server, wait) = match held {
                Some(_) => (-1, 20),
                None => (self.stream.as_raw_fd(), 250),
            };
            // Without either the terminal may have a new size.
            let [typed, sent] = readable([listen, server], wait)?;
            let mut resize = false;
            if sent {
                heard = Instant::now();
                match self.arrived()? {
                    // The rest may take its time.
                    None => {}
                    Some(Event::Notice(notice)) if notice["method"] == "session.end" => {
                        end = notice["params"].clone();
                    }
                    Some(Event::End(_)) if leaving && end["reason"] == "detached" => {
                        place.misfit = true;
                        return Ok(0);
                    }
                    Some(Event::End(code)) if running => return self.exit_code(&code, &end),
                    Some(Event::End(_)) => return self.ended(&end),
                    _ if leaving => {}
                    Some(Event::Output(data)) => {
                        show(&mut stdout, place, &data)?;
                        place.shown(data.len());
                    }
                    Some(Event::Resize) => resize = true,
                    Some(Event::Notice(notice)) => match notice["method"].as_str() {
                        Some("session.ready") => {
                            place.start(&notice["params"]);
                            self.send_due(place)?;
                        }
                        Some("session.accepted") => place.accept(&notice["params"]),
                        Some("session.restore") if watching => {
                            self.aim(place, &notice["params"]);
                            held = Some(RESET);
                        }
                        Some("session.restore") => show(&mut stdout, place, RESET)?,
                        _ => {}
                    },
                }
            }
            if typed {
                let count = read_keyboard(&mut input[..room]).map_err(error)?;
                if count == 0 && running {
                    finished = true;
                    // In canonical mode VEOF first flushes pending bytes.
                    // A second VEOF on an empty line ends the reader.
                    let eof: &[u8] = if partial_line { &[4, 4] } else { &[4] };
                    self.typed(place, eof)?;
                    continue;
                }
                let key = detaches && is_ctrl(BACKSLASH, &input[..count]);
                if count == 0 || key {
                    // The server may know already that this stream is to end.
                    let told = match leaving {
                        true => Ok(()),
                        false => self.send(Frame::packet(self.channel, END, &[])),
                    };
                    // The user is gone, whether the server can hear of it or
                    // not. What a script has typed may have to go out again.
                    if key {
                        place.left = true;
                        place.unheard = told.is_err();
                    } else {
                        told?;
                    }
                    return Ok(0);
                }
                if !options.view {
                    partial_line = !matches!(input[count - 1], b'\n' | b'\r' | 4);
                    self.typed(place, &input[..count])?;
                }
            }
            if watching && held.is_none() && !leaving && place.fit.lost(Shape::now()) {
                self.send(Frame::packet(self.channel, END, &[]))?;
                leaving = true;
            }
            if place.ready && !options.view {
                let now = Shape::now();
                if place.look(now, true) || resize {
                    self.send(Frame::packet(self.channel, RESIZE, &now.size))?;
                }
            }
            if pings && pinged.elapsed() >= PING {
                if heard.elapsed() > Duration::from_secs(LEASE) {
                    self.lost = true;
                    return Err("the server stopped answering".into());
                }
                pinged = Instant::now();
                self.ping()?;
            }
        }
    }

    /// The session is ready for what it has not got so far.
    fn send_due(&mut self, place: &mut Place) -> Result<()> {
        for part in place.due().chunks(8192) {
            self.input(part)?;
        }
        Ok(())
    }

    /// The user has typed something. It is `due` when the session is ready.
    fn typed(&mut self, place: &mut Place, keys: &[u8]) -> Result<()> {
        place.typed(keys);
        match place.ready {
            true => self.input(keys),
            false => Ok(()),
        }
    }

    /// The session is `shown` with the grid that the terminal has to have.
    pub(crate) fn aim(&self, place: &mut Place, shown: &Value) {
        let grid = place.fit.aim(shown, Instant::now());
        if grid.is_some() {
            (self.callbacks.grid)(grid);
        }
    }

    /// The program's exit code, or why there is none.
    fn exit_code(&mut self, code: &[u8], end: &Value) -> Result<u8> {
        let reported = end["code"].as_u64().map(|code| code as u8);
        if let Some(code) = code.first().copied().or(reported) {
            return Ok(code);
        }
        self.ended(end)?;
        Err("missing remote exit code".into())
    }

    /// The end of a stream as the result of the command. A server that gives
    /// no reason is one that never does.
    fn ended(&mut self, end: &Value) -> Result<u8> {
        let message = match end["reason"].as_str() {
            None | Some("exited" | "signaled" | "closed" | "detached") => return Ok(0),
            Some("superseded") => "another client took over the session",
            Some("input_overflow") => "the session could not take more input",
            Some("lease_expired") => {
                self.lost = true;
                "the server gave up on this connection"
            }
            Some("service_interruption") => {
                self.lost = true;
                "the session's service stopped"
            }
            Some(other) => return Err(format!("the stream ended: {other}")),
        };
        Err(message.into())
    }
}

fn show(out: &mut impl Write, place: &mut Place, data: &[u8]) -> Result<()> {
    place.drawn |= !data.is_empty();
    place.traces.follow(data);
    out.write_all(data).and_then(|_| out.flush()).map_err(error)
}
