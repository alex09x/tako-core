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
use super::pulse::{Beat, Pulse};
use super::resume::{LEAST, Place, Start};
use super::retry::{self, Pause};
use super::terminal::{Raw, Shape, read_keyboard, readable_or_free};
use super::text::Fate;
use super::wire::*;
use serde_json::{Value, json};
use std::io::{self, IsTerminal, Write};
use std::os::fd::AsRawFd;
use std::time::{Duration, Instant};

/// Makes the terminal forget what was drawn before.
const RESET: &[u8] = b"\x1bc";
/// The same for the user's own screen: its history stays.
const CLEAR: &[u8] = b"\x1b[!p\x1b[2J\x1b[H";
/// A server that has answered `hello` again answers the rest as soon.
const AGAIN: Duration = Duration::from_secs(15);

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
        if place.word.is_some() || place.told {
            let _ = self.stream.set_read_timeout(Some(AGAIN));
        }
        let wait = |stream: &_, until| match running {
            // Ctrl+C ends the client as long as the keyboard is not raw.
            true => Ok(Pause::Ready),
            // Keys are for the session.
            false => retry::wait(place, &options, true, Some(stream), until),
        };
        let Some(attached) = self.answer_or_leave(method, answer, wait)? else {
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
        let start = place.begin(&attached);
        if !keyboard && !options.view {
            // The rest of a script is another script.
            if place.dropped > 0 {
                return Err(format!("{} bytes of the input were lost", place.dropped));
            }
            if place.others {
                let why = "the session can have missed some of the input, or got another one";
                return Err(why.into());
            }
        }
        let first = match start {
            // A new program has nothing to restore.
            Start::Clear if !running => CLEAR,
            Start::Reset => RESET,
            Start::Again => return self.give_up(place, options),
            _ => b"",
        };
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
        // The input is at its end. If nobody waits for the program, the stream
        // ends as well, as soon as the session has all of the input.
        let (mut finished, mut closing) = (false, false);
        let mut end = Value::Null;
        let pings = options.reconnect && self.enabled("attach.lease");
        let mut pulse = Pulse::new(Instant::now(), pings);
        loop {
            for part in place.due(self.unsent.room()).chunks(8192) {
                self.put(Frame::packet(self.channel, INPUT, part))?;
            }
            if finished && !running && !closing && place.open() == 0 {
                if !leaving {
                    self.put(Frame::packet(self.channel, END, &[]))?;
                }
                closing = true;
            }
            // What the connection could not take at once.
            let more = self.flush()?;
            pulse.sent(self.unsent.sent, more);
            if closing && !more {
                return Ok(0);
            }
            if let Some(first) = held {
                // Until then nobody listens to the server, which can wait.
                pulse.heard();
                if place.fit.step(&mut stdout, Shape::now(), Instant::now())? {
                    show(&mut stdout, place, first)?;
                    held = None;
                }
            }
            let room = match options.view {
                true => input.len(),
                // A pipe has no key to leave with.
                false if !place.ready && !keyboard => 0,
                false => place.room().min(input.len()),
            };
            let open = room >= LEAST;
            let listen = if open && !finished { 0 } else { -1 };
            let (server, wait) = match held {
                Some(_) => (-1, 20),
                None => (self.stream.as_raw_fd(), 250),
            };
            // Without either the terminal may have a new size, or a text its end.
            let now = Instant::now();
            let left = place.text.left(now).as_micros().div_ceil(1000);
            let wait = if listen == 0 { left.min(wait) } else { wait };
            let [typed, sent] = readable_or_free([listen, server], more, wait as i32)?;
            if listen == 0 && !typed {
                place.text.nothing(now);
            }
            let mut resize = false;
            if sent {
                pulse.heard();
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
                    Some(Event::End(_)) => return self.ended(&end, place),
                    _ if leaving => {}
                    Some(Event::Output(data)) => {
                        show(&mut stdout, place, &data)?;
                        place.shown(data.len());
                    }
                    Some(Event::Resize) => resize = true,
                    Some(Event::Notice(notice)) => match notice["method"].as_str() {
                        Some("session.ready") => place.start(&notice["params"]),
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
                if count == 0 {
                    finished = true;
                    // In canonical mode VEOF first flushes pending bytes.
                    // A second VEOF on an empty line ends the reader.
                    let eof: &[u8] = if partial_line { &[4, 4] } else { &[4] };
                    place.input(if running { eof } else { b"" });
                    continue;
                }
                if detaches && is_ctrl(BACKSLASH, &input[..count]) {
                    // The user is gone, whether the server can hear of it or
                    // not. It may know already that this stream is to end.
                    place.left = true;
                    place.unheard = !leaving && self.leave().is_err();
                    return Ok(0);
                }
                if !options.view {
                    partial_line = !matches!(input[count - 1], b'\n' | b'\r' | 4);
                    match keyboard {
                        // The rest of a text can belong to a break.
                        true => place.typed(&input[..count], place.text.fate(Fate::Kept)),
                        false => place.input(&input[..count]),
                    }
                }
            }
            if watching && held.is_none() && !leaving && place.fit.lost(Shape::now()) {
                self.put(Frame::packet(self.channel, END, &[]))?;
                leaving = true;
            }
            // Nothing goes out behind the end of the stream.
            if place.ready && !options.view && !closing {
                let now = Shape::now();
                if place.look(now, true) || resize {
                    self.put(Frame::packet(self.channel, RESIZE, &now.size))?;
                }
            }
            match pulse.beat(Instant::now()) {
                Beat::Nothing => {}
                Beat::Ask => {
                    let ping = self.next_ping();
                    self.put(ping)?;
                }
                Beat::GiveUp => {
                    self.lost = true;
                    return Err("the server stopped answering".into());
                }
            }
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
        self.ended(end, &Place::default())?;
        Err("missing remote exit code".into())
    }

    /// Ends a stream of which nothing can be shown, and waits until the server
    /// has done so. Another one follows.
    fn give_up(&mut self, place: &mut Place, options: Options) -> Result<u8> {
        self.send(Frame::packet(self.channel, END, &[]))?;
        let until = Instant::now() + AGAIN;
        let mut end = Value::Null;
        loop {
            match retry::wait(place, &options, false, Some(&self.stream), until)? {
                Pause::Left => {
                    (place.left, place.unheard) = (true, true);
                    return Ok(0);
                }
                Pause::Over => return Err(self.broken(io::ErrorKind::TimedOut.into())),
                Pause::Ready => {}
            }
            match self.arrived()? {
                Some(Event::Notice(notice)) if notice["method"] == "session.end" => {
                    end = notice["params"].clone();
                }
                Some(Event::End(_)) if end["reason"] == "detached" => {
                    place.misfit = true;
                    return Ok(0);
                }
                Some(Event::End(_)) => return self.ended(&end, place),
                _ => {}
            }
        }
    }

    /// The end of a stream as the result of the command. A server that gives
    /// no reason is one that never does.
    fn ended(&mut self, end: &Value, place: &Place) -> Result<u8> {
        let message = match end["reason"].as_str() {
            None | Some("exited" | "signaled" | "closed" | "detached") => {
                let rest = place.open();
                if rest == 0 || io::stdin().is_terminal() {
                    return Ok(0);
                }
                let why = format!("the session ended before it got {rest} bytes of the input");
                return Err(why);
            }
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
