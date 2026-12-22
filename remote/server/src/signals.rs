// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

use super::fail::{Result, invalid};
use super::{runtime as rt, wire::*};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    os::unix::net::UnixStream,
    sync::atomic::{AtomicU64, Ordering},
    sync::{Arc, Mutex, OnceLock, Weak, mpsc::SyncSender},
};

struct Target {
    id: u64,
    stream: u32,
    tx: SyncSender<Frame>,
}
/// Everybody who sees a session: its writer and its viewers.
type Targets = HashMap<String, Vec<Target>>;
static CLIENTS: OnceLock<Mutex<Targets>> = OnceLock::new();
fn targets() -> &'static Mutex<Targets> {
    CLIENTS.get_or_init(Default::default)
}

// Serialize snapshot + reply + subscribe with label write + notification
// for this session only. Never hold the shared map lock during runtime I/O.
type Gates = HashMap<String, Weak<Mutex<()>>>;
pub fn gate(name: &str) -> Arc<Mutex<()>> {
    static GATES: OnceLock<Mutex<Gates>> = OnceLock::new();
    let mut gates = GATES.get_or_init(Default::default).lock().unwrap();
    if let Some(lock) = gates.get(name).and_then(Weak::upgrade) {
        return lock;
    }
    gates.retain(|_, lock| lock.strong_count() != 0);
    let lock = Arc::new(Mutex::new(()));
    gates.insert(name.into(), Arc::downgrade(&lock));
    lock
}

pub struct Subscription(String, u64);
impl Drop for Subscription {
    fn drop(&mut self) {
        let mut all = targets().lock().unwrap();
        if let Some(rows) = all.get_mut(&self.0) {
            rows.retain(|t| t.id != self.1);
            if rows.is_empty() {
                all.remove(&self.0);
            }
        }
    }
}

pub fn subscribe(name: &str, stream: u32, tx: SyncSender<Frame>) -> Subscription {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let mut all = targets().lock().unwrap();
    let rows = all.entry(name.into()).or_default();
    rows.push(Target { id, stream, tx });
    Subscription(name.into(), id)
}

pub fn labels(data: &[u8]) -> Value {
    let mut result = json!({});
    for pair in String::from_utf8_lossy(data).split(' ') {
        match pair.split_once('=') {
            Some(("status", v)) if state(v) => result["status"] = json!(v),
            Some(("progress", v)) if progress(v) => result["progress"] = json!(v),
            _ => {}
        }
    }
    result
}

pub fn initial(s: &mut UnixStream) -> Result<Value> {
    rt::write(s, 14, &[])?;
    Ok(labels(&rt::expect(s, 17)?))
}

pub fn update(name: &str, p: &Value) -> Result<Value> {
    let lock = gate(name);
    let _guard = lock.lock().unwrap();
    let mut stream = rt::guarded(name, false)?;
    let mut event = json!({});
    let text = p["text"].as_str().unwrap_or("");
    if text.len() > 512 || text.chars().any(char::is_control) {
        return Err(invalid("invalid signal text"));
    }
    if !text.is_empty() {
        event["text"] = json!(text);
    }
    if p["notify"] == true {
        event["notify"] = json!(true);
    } else {
        let label = if let Some(key) = p["event"].as_str() {
            let (status, progress, detail) = tako_client::agent::transition(key)?;
            event = json!({"status":status,"progress":progress,"text":detail});
            format!("status={status} progress={progress}")
        } else if let Some(v) = p["status"].as_str().filter(|v| state(v)) {
            event["status"] = json!(v);
            format!("status={v}")
        } else if let Some(v) = p["progress"].as_str().filter(|v| progress(v)) {
            event["progress"] = json!(v);
            format!("progress={v}")
        } else {
            return Err(invalid("invalid signal"));
        };
        rt::write(&mut stream, 15, label.as_bytes())?;
        rt::expect(&mut stream, 10)?;
    }
    let clients = targets().lock().unwrap();
    let mut delivered = false;
    for target in clients.get(name).into_iter().flatten() {
        let frame = super::attach::notification(target.stream, "session.signal", event.clone());
        delivered |= target.tx.try_send(frame).is_ok();
    }
    Ok(json!({"queued":delivered}))
}
