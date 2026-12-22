// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

//! The session's side of a new stream: the exact attach of protocol 4, or
//! the original one, each checked on the connection that then attaches.
use super::fail::{Failure, Result, error};
use super::protocol4::{self as p4, Verdict};
use super::{runtime as rt, wire::*};
use serde_json::{Value, json};
use std::fs::File;
use std::os::unix::net::UnixStream;
use std::thread;
use std::time::{Duration, Instant};

/// How long a writer that just left may still look attached.
const GRACE: Duration = Duration::from_millis(500);

/// The session's side of a stream, attached but not forwarded yet.
pub struct Opened {
    pub socket: UnixStream,
    pub signal: Value,
    /// Attach details, for a negotiated stream.
    pub details: Option<Value>,
    /// The broker's own exclusion of a second TRP 1 client.
    pub lock: Option<File>,
}

pub fn busy() -> Failure {
    Failure::new("session_busy", "session already has an interactive client")
}

fn check_identity(params: &Value, info: &Value) -> Result<()> {
    let Some(identity) = params.get("identity").filter(|v| !v.is_null()) else {
        return Ok(());
    };
    if identity["pid"] != info["pid"] || identity["created"] != info["created"] {
        return Err(p4::replaced());
    }
    Ok(())
}

fn older(what: &str) -> Failure {
    let message = format!("the session runs an older runtime without {what}");
    Failure::new("unsupported_by_session", message)
}

/// The original attach. It has no place for a sessionId, so one that was
/// given is compared here, on the connection that attaches.
pub fn open_legacy(
    name: &str,
    params: &Value,
    request: &p4::Attach,
    lock: Option<File>,
) -> Result<Opened> {
    let until = Instant::now() + GRACE;
    let mut socket = loop {
        let mut socket = rt::guarded(name, false)?;
        let (status, info) = p4::status(&mut socket)?;
        check_identity(params, &rt::record(name, &info))?;
        if request.id != [0; 16] {
            match &status {
                None => return Err(older("a sessionId")),
                Some(status) if status.id != request.id => return Err(p4::replaced()),
                Some(_) => {}
            }
        }
        if !status.is_some_and(|s| s.writer) {
            break socket;
        }
        if Instant::now() >= until {
            return Err(busy());
        }
        thread::sleep(Duration::from_millis(10));
    };
    let signal = super::signals::initial(&mut socket)?;
    socket.set_read_timeout(None).map_err(error)?;
    rt::write(&mut socket, 7, &request.size)?;
    Ok(Opened {
        socket,
        signal,
        details: None,
        lock,
    })
}

pub fn open_negotiated(
    name: &str,
    params: &Value,
    request: &p4::Attach,
    lease: bool,
) -> Result<Opened> {
    let mut socket = rt::guarded(name, false)?;
    let (status, info) = p4::status(&mut socket)?;
    check_identity(params, &rt::record(name, &info))?;
    let Some(status) = status else {
        // Only the plain attach exists for a session from an older runtime.
        // Without input reports it is still useful, so that wish is dropped.
        // Nobody would check the modes, which is all `modes` asks for.
        let needs = lease || request.flags & !p4::ACK != 0 || request.modes.is_some();
        if needs || request.id != [0; 16] || !request.terminal.is_empty() {
            return Err(older("these extensions"));
        }
        drop(socket);
        let lock = rt::lock(&rt::directory()?.join(format!("writer-{name}")));
        return open_legacy(name, params, request, Some(lock.map_err(|_| busy())?));
    };
    let signal = super::signals::initial(&mut socket)?;
    let until = Instant::now() + GRACE;
    let mut details = loop {
        rt::write(&mut socket, p4::ATTACH, &request.encode())?;
        // Until the session has answered, it may have let the client in.
        let (tag, verdict) = rt::answer(&mut socket).map_err(Failure::effects_unknown)?;
        if tag != p4::ATTACHED {
            return Err(Failure::from("unexpected attach response").effects_unknown());
        }
        let verdict = p4::verdict(&verdict, request.flags & p4::VIEW != 0);
        match verdict.map_err(Failure::effects_unknown)? {
            Verdict::Accepted(details) => break details,
            Verdict::Refused(failure) => return Err(failure),
            Verdict::Busy if Instant::now() < until => thread::sleep(Duration::from_millis(10)),
            Verdict::Busy => return Err(busy()),
        }
    };
    details["sessionId"] = json!(p4::hex(&status.id));
    // A program that has ended already closed its side of the stream.
    wait_forever(&socket);
    Ok(Opened {
        socket,
        signal,
        details: Some(details),
        lock: None,
    })
}
