// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

//! Telling a client which metadata changed. Each watch has its own thread
//! and remembers the revision it last reported, so a slow connection gets
//! fewer, larger notifications and never a gap.
use super::attach::notification;
use super::fail::{Failure, Result, invalid};
use super::{metadata, protocol4 as p4, wire::Frame};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc::SyncSender};
use std::time::Duration;

const MAX_WATCHES: usize = 16;
/// How often an idle watch checks whether its client is still there.
const CHECK: Duration = Duration::from_secs(5);

#[derive(Default)]
struct Watch {
    stopped: AtomicBool,
    /// Held while a notification goes out.
    sending: Mutex<()>,
}

impl Watch {
    fn is_stopped(&self) -> bool {
        self.stopped.load(Ordering::Acquire)
    }

    /// Sends unless the watch is over; returns whether it goes on.
    fn send(&self, tx: &SyncSender<Frame>, event: Value) -> bool {
        let _sending = self.sending.lock().unwrap();
        !self.is_stopped() && tx.send(notification(0, "metadata.changed", event)).is_ok()
    }

    fn stop(&self) {
        self.stopped.store(true, Ordering::Release);
    }
}

#[derive(Default)]
pub struct Watches {
    next: u64,
    active: HashMap<u64, Arc<Watch>>,
}

impl Drop for Watches {
    fn drop(&mut self) {
        for watch in self.active.values() {
            watch.stop();
        }
        if !self.active.is_empty() {
            metadata::wake();
        }
    }
}

impl Watches {
    /// The reply carries the changes since the client's revision; the
    /// notifications continue exactly from there, once the returned function
    /// has been called: the reply has to go out first.
    pub fn start(
        &mut self,
        p: &Value,
        tx: &SyncSender<Frame>,
    ) -> Result<(Value, impl FnOnce() + use<>)> {
        self.active.retain(|_, watch| !watch.is_stopped());
        if self.active.len() >= MAX_WATCHES {
            return Err(Failure::new("limit_exceeded", "16 watches per connection"));
        }
        let scope = metadata::parse_scope(&p["scope"])?;
        let prefix = p["prefix"].as_str().unwrap_or("").to_owned();
        let since = p4::parse_u64(&p["since"], "since")?;
        let mut seen = metadata::saved();
        let (mut revision, changes) = metadata::changes(&scope, &prefix, since)?;
        self.next += 1;
        let id = self.next;
        let watch = Arc::new(Watch::default());
        self.active.insert(id, watch.clone());
        let tx = tx.clone();
        let reply = json!({"watch":id,"revision":revision.to_string(),"changes":changes});
        let follow = move || {
            while !watch.is_stopped() {
                let now = metadata::wait(seen, CHECK);
                if now == seen {
                    continue;
                }
                seen = now;
                let goes_on = match metadata::changes(&scope, &prefix, revision) {
                    Ok((next, changes)) if changes.is_empty() => {
                        revision = next;
                        true
                    }
                    Ok((next, changes)) => {
                        revision = next;
                        let changed =
                            json!({"watch":id,"revision":next.to_string(),"changes":changes});
                        watch.send(&tx, changed)
                    }
                    // The client has to list again; this watch is over.
                    Err(failure) => {
                        watch.send(&tx, json!({"watch":id,"error":failure.data()}));
                        false
                    }
                };
                if !goes_on {
                    watch.stop();
                }
            }
        };
        Ok((reply, || drop(std::thread::spawn(follow))))
    }

    /// After this returns, nothing more is sent for the watch.
    pub fn stop(&mut self, p: &Value) -> Result<Value> {
        let id = p["watch"].as_u64().unwrap_or(0);
        let watch = self.active.remove(&id);
        let watch = watch.ok_or_else(|| invalid("no such watch"))?;
        watch.stop();
        drop(watch.sending.lock().unwrap());
        metadata::wake();
        Ok(json!({"stopped":id}))
    }
}
