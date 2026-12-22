// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

//! The user's own terminal joined to a session: attach, view and run.
use super::client::{Client, Event, FEATURES, REPLY_LIMIT};
use super::resume::{Place, Start};
use super::terminal::{Raw, fit, read_keyboard, terminal_size};
use super::wire::*;
use serde_json::{Value, json};
use std::io::{self, IsTerminal, Write};
use std::os::fd::AsRawFd;
use std::time::{Duration, Instant};

/// Ctrl+\
const DETACH: u8 = 0x1c;
/// Seconds the server keeps the writer's place after hearing nothing.
const LEASE: u64 = 30;
const PING: Duration = Duration::from_secs(10);
/// Together longer than the lease, so a place held by a connection that is
/// already dead comes free while the client still tries.
const RETRY: [u64; 5] = [1, 2, 4, 8, 16];
/// Makes the terminal forget what was drawn before.
const RESET: &[u8] = b"\x1bc";
/// The same for the user's own screen: its history stays.
const CLEAR: &[u8] = b"\x1b[!p\x1b[2J\x1b[H";

#[derive(Clone, Copy, Default)]
pub struct Options {
    /// Only watch: nothing typed reaches the session.
    pub view: bool,
    /// End the client that is attached now.
    pub takeover: bool,
    /// Come back when the connection breaks.
    pub reconnect: bool,
    /// After a break, type again what the program had not received.
    pub resend: bool,
}

impl Options {
    /// What the server has to turn on for more than a plain attach. Asked
    /// for on every new connection: a server without a feature ignores its
    /// parameters, and a takeover or an unchecked session would follow.
    fn needs(&self) -> [&'static str; 3] {
        let own = match self.view {
            true => "session.view",
            false => "attach.resume",
        };
        ["attach.ready", "session.id", own]
    }
}

fn pollin(fd: i32) -> libc::pollfd {
    libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    }
}

impl Client {
    pub fn attach(&mut self, name: &str) -> Result<()> {
        self.attach_checked(name, Value::Null)
    }

    /// Joins the terminal to a session with whatever of `options` the server
    /// can do. A session without the extensions gets the plain attach.
    pub fn join(mut self, host: Option<&str>, name: &str, options: Options) -> Result<()> {
        if options.view {
            self.need("session.view")?;
        }
        let info = self.info(name)?;
        let able = options.needs().iter().all(|f| self.enabled(f));
        if !able || info["sessionId"].is_null() {
            if options.view || options.takeover || options.resend {
                return Err("the session runs an older version; it can only be attached".into());
            }
            return if options.reconnect {
                self.reconnecting(host, name)
            } else {
                self.attach(name)
            };
        }
        let callback = self.on_signal;
        let guard = Raw::enter()?;
        let mut place = Place::new(&info["sessionId"], &self.hello["limits"]);
        let mut client = Some(self);
        let mut failed = 0;
        loop {
            let failure = match client.take() {
                Some(mut c) => match c.join_once(name, &mut place, options) {
                    Ok(_) => break,
                    Err(e) if !options.reconnect => return Err(e),
                    Err(e) if c.lost || (failed > 0 && c.refusal["retriable"] == true) => e,
                    Err(e) => return Err(e),
                },
                None => "cannot reach the server".into(),
            };
            if std::mem::take(&mut place.joined) {
                failed = 0;
            }
            let Some(seconds) = RETRY.get(failed) else {
                return Err(failure);
            };
            failed += 1;
            if !pause(Duration::from_secs(*seconds))? {
                return Err("detached while the connection was down".into());
            }
            client = Client::open_with(host, true, &FEATURES)
                .ok()
                .map(|c| c.with_signals(callback));
        }
        drop(guard);
        if place.dropped > 0 {
            eprintln!(
                "tako: {} typed bytes were lost with the connection; --resend types them again",
                place.dropped
            );
        }
        Ok(())
    }

    fn join_once(&mut self, name: &str, place: &mut Place, options: Options) -> Result<u8> {
        for feature in options.needs() {
            self.need(feature)?;
        }
        let mut params = json!({"name":name,"sessionId":place.session});
        if options.view {
            return self.interact("session.view", params, place, options);
        }
        params["accepted"] = json!(true);
        if options.reconnect && self.enabled("attach.lease") {
            params["lease"] = json!(LEASE);
        }
        if place.known() {
            params["resume"] = place.resume();
        } else if place.take_over(options.takeover) {
            self.need("attach.takeover")?;
            params["takeover"] = json!(true);
        }
        self.interact("session.attach", params, place, options)
    }

    /// Reattaches to a server without `attach.resume`.
    pub fn reconnecting(mut self, host: Option<&str>, name: &str) -> Result<()> {
        let identity = self.call("session.info", json!({"name":name}))?;
        let mut failure = match self.attach_checked(name, identity.clone()) {
            Ok(()) => return Ok(()),
            Err(e) if !self.lost => return Err(e),
            Err(e) => e,
        };
        let callback = self.on_signal;
        drop(self);
        for seconds in [1, 2, 4, 8] {
            eprintln!("Connection interrupted. Reattaching to {name} in {seconds}s…");
            std::thread::sleep(Duration::from_secs(seconds));
            let mut next = match Self::open(host, true) {
                Ok(c) => c.with_signals(callback),
                Err(e) => {
                    failure = e;
                    continue;
                }
            };
            match next.attach_checked(name, identity.clone()) {
                Ok(()) => return Ok(()),
                Err(e) if !next.lost => return Err(e),
                Err(e) => failure = e,
            }
        }
        Err(failure)
    }

    fn attach_checked(&mut self, name: &str, identity: Value) -> Result<()> {
        let params = json!({"name":name,"identity":identity});
        let _guard = Raw::enter()?;
        let mut place = Place::default();
        self.interact("session.attach", params, &mut place, Options::default())
            .map(|_| ())
    }

    pub fn run_program(&mut self, mut params: Value) -> Result<u8> {
        if let Some(features) = self.hello["features"].as_array()
            && !features.iter().any(|f| f == "session.run")
        {
            return Err("server does not advertise session.run".into());
        }
        let mut place = Place::default();
        if self.enabled("attach.resume") {
            params["accepted"] = json!(true);
            place = Place::new(&Value::Null, &self.hello["limits"]);
        }
        self.interact("session.run", params, &mut place, Options::default())
    }

    /// One stream from its request to its end. The connection stays usable.
    fn interact(
        &mut self,
        method: &str,
        params: Value,
        place: &mut Place,
        options: Options,
    ) -> Result<u8> {
        let result = self.relay(method, params, place, options);
        let _ = self.stream.set_read_timeout(REPLY_LIMIT);
        result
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
        let mut size = terminal_size();
        if !options.view {
            params["size"] = size_json(&size, self.enabled("attach.ready"));
        }
        if running {
            params["pipe_input"] = json!(!keyboard);
        }
        let attached = self.call(method, params)?;
        if running && keyboard {
            let name = attached["attached"].as_str().unwrap_or("");
            eprintln!("Session {name} (Ctrl+\\ to detach)");
        }
        (self.on_signal)(&attached["signal"]);
        wait_forever(&self.stream);
        let _guard = if running { Some(Raw::enter()?) } else { None };
        let mut stdout = io::stdout().lock();
        if options.view {
            fit(&mut stdout, &attached)?;
        }
        match place.begin(&attached, options.resend) {
            // A new program has nothing to restore.
            Start::Clear if !running => show(&mut stdout, CLEAR)?,
            Start::Reset => show(&mut stdout, RESET)?,
            _ => {}
        }
        let mut input = [0; 8192];
        let mut partial_line = false;
        let mut finished = false;
        let mut end = Value::Null;
        let mut pinged = Instant::now();
        let mut heard = Instant::now();
        let pings = options.reconnect && self.enabled("attach.lease");
        loop {
            // Nothing is read that could not be sent now: before the live
            // output starts, or past the input the session agreed to hold.
            let room = match (options.view, place.ready) {
                (true, _) => input.len(),
                (false, true) => place.room().min(input.len()),
                (false, false) => 0,
            };
            // The end of the input takes up to two bytes.
            let open = room > 1;
            let listen = if open && !finished { 0 } else { -1 };
            let mut poll = [pollin(listen), pollin(self.stream.as_raw_fd())];
            // SAFETY: two initialized descriptors.
            if unsafe { libc::poll(poll.as_mut_ptr(), 2, 250) } < 0 {
                let e = io::Error::last_os_error();
                if e.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(error(e));
            }
            let mut resize = false;
            if poll[1].revents != 0 {
                heard = Instant::now();
                match self.event()? {
                    Event::Output(data) => {
                        show(&mut stdout, &data)?;
                        place.shown(data.len());
                    }
                    Event::Resize => resize = true,
                    Event::Notice(notice) => match notice["method"].as_str() {
                        Some("session.ready") => {
                            place.start(&notice["params"]);
                            for part in place.again().chunks(input.len()) {
                                self.input(part)?;
                            }
                        }
                        Some("session.accepted") => place.accept(&notice["params"]),
                        Some("session.restore") => {
                            fit(&mut stdout, &notice["params"])?;
                            show(&mut stdout, RESET)?;
                        }
                        Some("session.end") => end = notice["params"].clone(),
                        _ => {}
                    },
                    Event::End(code) if running => return self.exit_code(&code, &end),
                    Event::End(_) => return self.ended(&end),
                }
            }
            if poll[0].revents != 0 {
                let count = read_keyboard(&mut input[..room]).map_err(error)?;
                if count == 0 && running {
                    finished = true;
                    // In canonical mode VEOF first flushes pending bytes.
                    // A second VEOF on an empty line ends the reader.
                    let eof: &[u8] = if partial_line { &[4, 4] } else { &[4] };
                    place.typed(eof);
                    self.input(eof)?;
                    continue;
                }
                if count == 0 || (input[..count] == [DETACH] && (!running || keyboard)) {
                    self.send(Frame::packet(self.channel, END, &[]))?;
                    return Ok(0);
                }
                if !options.view {
                    partial_line = !matches!(input[count - 1], b'\n' | b'\r' | 4);
                    place.typed(&input[..count]);
                    self.input(&input[..count])?;
                }
            }
            let next = terminal_size();
            if place.ready && !options.view && (resize || next != size) {
                size = next;
                self.send(Frame::packet(self.channel, RESIZE, &size))?;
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

fn show(out: &mut impl Write, data: &[u8]) -> Result<()> {
    out.write_all(data).and_then(|_| out.flush()).map_err(error)
}

/// Waits before the next try and prints nothing: the screen may continue
/// exactly where it stopped. Ctrl+\ or Ctrl+C gives up (false); other keys
/// are dropped, there is no session to take them.
fn pause(time: Duration) -> Result<bool> {
    let until = Instant::now() + time;
    if !io::stdin().is_terminal() {
        std::thread::sleep(time);
        return Ok(true);
    }
    loop {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Ok(true);
        }
        let mut poll = pollin(0);
        // SAFETY: one initialized descriptor.
        if unsafe { libc::poll(&mut poll, 1, left.as_millis() as i32 + 1) } > 0 {
            let mut keys = [0; 8192];
            let count = read_keyboard(&mut keys).map_err(error)?;
            if count == 0 || keys[..count].iter().any(|k| [DETACH, 3].contains(k)) {
                return Ok(false);
            }
        }
    }
}
