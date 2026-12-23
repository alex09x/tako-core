// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

//! The user's own terminal joined to a session: attach, view and run.
use super::client::{Client, FEATURES};
use super::leave::give_back;
use super::relay::LEASE;
use super::resume::Place;
use super::terminal::{Raw, pause};
use super::wire::*;
use serde_json::{Value, json};
use std::time::Duration;

/// Together longer than the lease, so a place held by a connection that is
/// already dead comes free while the client still tries.
const RETRY: [u64; 5] = [1, 2, 4, 8, 16];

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
        let callbacks = self.callbacks;
        let guard = Raw::enter()?;
        let mut place = Place::new(&info["sessionId"], &self.hello["limits"]);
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
        if place.dropped > 0 {
            eprintln!(
                "tako: {} typed bytes were lost with the connection; --resend types them again",
                place.dropped
            );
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
        let mut client = Some(self);
        let mut failed = 0;
        loop {
            let failure = match client.take() {
                Some(mut c) => match c.join_once(name, place, options) {
                    Ok(_) if std::mem::take(&mut place.misfit) => {
                        client = Some(c);
                        continue;
                    }
                    Ok(_) => return Ok(()),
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
                (place.left, place.unheard) = (true, true);
                return Ok(());
            }
            client = Client::open_with(host, true, &FEATURES)
                .ok()
                .map(|c| c.with_callbacks(callbacks));
        }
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
        if !place.known() && place.take_over(options.takeover) {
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
        let callbacks = self.callbacks;
        drop(self);
        for seconds in [1, 2, 4, 8] {
            eprintln!("Connection interrupted. Reattaching to {name} in {seconds}s…");
            std::thread::sleep(Duration::from_secs(seconds));
            let mut next = match Self::open(host, true) {
                Ok(c) => c.with_callbacks(callbacks),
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
        let result = self.interact("session.attach", params, &mut place, Options::default());
        give_back(&place, result.is_err());
        result.map(|_| ())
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
        let result = self.interact("session.run", params, &mut place, Options::default());
        give_back(&place, result.is_err());
        result
    }
}
