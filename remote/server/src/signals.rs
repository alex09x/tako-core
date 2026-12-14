// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

use super::{runtime as rt, wire::*};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    os::unix::net::UnixStream,
    sync::{Mutex, OnceLock, mpsc::SyncSender},
};

type Targets = HashMap<String, (u32, SyncSender<Frame>)>;
static CLIENTS: OnceLock<Mutex<Targets>> = OnceLock::new();
fn targets() -> &'static Mutex<Targets> {
    CLIENTS.get_or_init(Default::default)
}

pub struct Subscription(String);
impl Drop for Subscription {
    fn drop(&mut self) {
        targets().lock().unwrap().remove(&self.0);
    }
}

pub fn subscribe(name: &str, n: u32, tx: SyncSender<Frame>) -> Subscription {
    targets().lock().unwrap().insert(name.into(), (n, tx));
    Subscription(name.into())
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
    let (tag, payload) = rt::read(s)?;
    if tag != 17 {
        return Err("invalid label response".into());
    }
    Ok(labels(&payload))
}

pub fn update(name: &str, p: &Value) -> Result<Value> {
    let mut stream = rt::guarded(name, false)?;
    let mut event = json!({});
    let text = p["text"].as_str().unwrap_or("");
    if text.len() > 512 || text.chars().any(char::is_control) {
        return Err("invalid signal text".into());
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
            return Err("invalid signal".into());
        };
        rt::write(&mut stream, 15, label.as_bytes())?;
        if rt::read(&mut stream)?.0 != 10 {
            return Err("signal not acknowledged".into());
        }
    }
    let clients = targets().lock().unwrap();
    let delivered = clients.get(name).is_some_and(|(n, tx)| {
        tx.try_send(Frame::json(
            *n,
            json!({"jsonrpc":"2.0","method":"session.signal","params":event}),
        ))
        .is_ok()
    });
    Ok(json!({"queued":delivered}))
}
