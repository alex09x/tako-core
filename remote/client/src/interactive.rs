// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

//! The user's own terminal joined to a session: attach, view and run.
use super::client::Client;
use super::leave::give_back;
use super::pulse::LEASE;
use super::resume::Place;
use super::retry::Retry;
use super::terminal::Raw;
use super::wire::*;
use serde_json::{Value, json};

/// What tells a session from a later one with its name. Every record of
/// `session.list` has both.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Identity {
    pub pid: u64,
    /// The seconds from 1970 to its start.
    pub created: u64,
}

impl Identity {
    fn is_of(self, record: &Value) -> bool {
        record["pid"] == self.pid && record["created"] == self.created
    }
}

impl std::str::FromStr for Identity {
    type Err = String;

    /// `PID@CREATED`.
    fn from_str(text: &str) -> Result<Self> {
        let numbers = text.split_once('@');
        numbers
            .and_then(|(pid, created)| {
                Some(Self {
                    pid: pid.parse().ok()?,
                    created: created.parse().ok()?,
                })
            })
            .ok_or("expected --only PID@CREATED".into())
    }
}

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
    /// Ctrl+\ is for the session like any other key. The host that shows the
    /// terminal has its own way to leave.
    pub no_detach_key: bool,
    /// Join this session, and no later one that has got its name.
    pub only: Option<Identity>,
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

impl Client {
    pub fn attach(&mut self, name: &str) -> Result<()> {
        let params = json!({"name":name});
        let _guard = Raw::enter()?;
        let mut place = Place::default();
        let result = self.interact("session.attach", params, &mut place, Options::default());
        give_back(&place, result.is_err());
        self.showing(false);
        tell_unsent(&place);
        result.map(|_| ())
    }

    /// Joins the terminal to a session with whatever of `options` the server
    /// can do. A session without the extensions gets the plain attach.
    pub fn join(mut self, host: Option<&str>, name: &str, mut options: Options) -> Result<()> {
        if options.view {
            self.need("session.view")?;
            // A viewer types nothing.
            options.resend = false;
        }
        let info = self.info(name)?;
        if options.only.is_some_and(|only| !only.is_of(&info)) {
            return Err(format!("{name} is another session now"));
        }
        // From here on the server tells the two apart.
        let able = options.needs().iter().all(|f| self.enabled(f));
        let older = !able || info["sessionId"].is_null();
        if older && (options.view || options.takeover || options.resend) {
            return Err("the session runs an older version; it can only be attached".into());
        }
        let callbacks = self.callbacks;
        let guard = Raw::enter()?;
        let mut place = match older {
            true => Place::older(info),
            false => Place::new(&info["sessionId"], &self.hello["limits"]),
        };
        let result = self.stay(host, name, &mut place, options);
        if options.view {
            (callbacks.grid)(None);
        }
        give_back(&place, result.is_err());
        result?;
        drop(guard);
        if place.unheard {
            eprintln!("tako: detached while the connection was down");
        }
        tell_unsent(&place);
        if place.dropped > 0 {
            let hint = match options.resend || older {
                true => "",
                false => "; --resend types them again",
            };
            let count = place.dropped;
            eprintln!("tako: {count} typed bytes were lost with the connection{hint}");
        }
        Ok(())
    }

    /// Joins again after each lost connection, until the user leaves or the
    /// session ends.
    fn stay(
        self,
        host: Option<&str>,
        name: &str,
        place: &mut Place,
        options: Options,
    ) -> Result<()> {
        let callbacks = self.callbacks;
        let mut next = Ok(self);
        let mut retry = Retry::default();
        let mut failure = String::new();
        loop {
            failure = match next {
                Ok(mut c) => match c.join_once(name, place, options) {
                    Ok(_) if std::mem::take(&mut place.misfit) => {
                        next = Ok(c);
                        continue;
                    }
                    // The host goes on showing the terminal, so it has to hear
                    // that the session is not there.
                    Ok(_) if options.no_detach_key && std::mem::take(&mut place.left) => {
                        return Err(failure);
                    }
                    Ok(_) => return Ok(()),
                    Err(e) if !options.reconnect => return Err(e),
                    Err(e) if c.lost || (retry.count > 0 && c.refusal["retriable"] == true) => e,
                    Err(e) => return Err(e),
                },
                Err(e) => e,
            };
            if std::mem::take(&mut place.joined) {
                retry = Retry::default();
            }
            let open = || Self::again(host);
            let Some(opened) = retry.next(place, &options, &failure, open)? else {
                if options.no_detach_key {
                    return Err(failure);
                }
                (place.left, place.unheard) = (true, true);
                return Ok(());
            };
            next = opened.map(|c| c.with_callbacks(callbacks));
        }
    }

    fn join_once(&mut self, name: &str, place: &mut Place, options: Options) -> Result<u8> {
        if place.session.is_object() {
            // A server that does not know the parameter would ignore it.
            let listed = self.hello["features"].as_array();
            let listed = listed.is_some_and(|all| all.iter().any(|f| f == "attach.identity"));
            if options.only.is_some() && !listed {
                return Err("the server does not offer attach.identity; update it".into());
            }
            let params = json!({"name":name,"identity":place.session});
            return self.interact("session.attach", params, place, options);
        }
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
        if !place.known() && place.take_over(options.takeover) {
            self.need("attach.takeover")?;
            params["takeover"] = json!(true);
        }
        self.interact("session.attach", params, place, options)
    }

    /// The same as `join` with `reconnect` alone.
    pub fn reconnecting(self, host: Option<&str>, name: &str) -> Result<()> {
        let reconnect = true;
        let rest = Options::default();
        self.join(host, name, Options { reconnect, ..rest })
    }

    pub fn run_program(&mut self, params: Value) -> Result<u8> {
        self.run_program_with(params, Options::default())
    }

    /// Of the `options` only `no_detach_key` is for a program.
    pub fn run_program_with(&mut self, mut params: Value, options: Options) -> Result<u8> {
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
        let options = Options {
            no_detach_key: options.no_detach_key,
            ..Options::default()
        };
        let result = self.interact("session.run", params, &mut place, options);
        give_back(&place, result.is_err());
        self.showing(false);
        tell_unsent(&place);
        result
    }
}

/// The user has left, and the session had no room for all of the input.
fn tell_unsent(place: &Place) {
    if place.left && place.held() > 0 {
        eprintln!("tako: {} typed bytes were not sent", place.held());
    }
}
