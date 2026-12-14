// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

use super::{
    client::Client,
    wire::{Result, error},
};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

fn sample(mut v: Vec<f64>) -> Value {
    v.sort_by(f64::total_cmp);
    let p = |n: usize| v[(v.len() * n).div_ceil(100) - 1];
    json!({"samples":v.len(),"p50_ms":p(50),"p95_ms":p(95),"p99_ms":p(99)})
}

pub fn run(host: Option<&str>, count: usize) -> Result<Value> {
    if !(1..=10000).contains(&count) {
        return Err("samples must be 1..10000".into());
    }
    let now = Instant::now();
    let mut c = Client::open(host, true)?;
    let connect = now.elapsed().as_secs_f64() * 1000.;
    let name = format!(
        "bench-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(error)?
            .as_millis()
    );
    c.call("session.create", json!({"name":name,"argv":["/bin/cat"]}))?;
    let result = (|| {
        let mut info = Vec::new();
        let mut snapshot = Vec::new();
        let mut echo = Vec::new();
        for _ in 0..count {
            let start = Instant::now();
            c.call("session.info", json!({"name":name}))?;
            info.push(start.elapsed().as_secs_f64() * 1000.);
            let start = Instant::now();
            c.call("session.snapshot", json!({"name":name}))?;
            snapshot.push(start.elapsed().as_secs_f64() * 1000.);
        }
        let mut a = Client::open(host, true)?;
        let start = Instant::now();
        a.call(
            "session.attach",
            json!({"name":name,"size":[24,0,80,0,0,0,0,0]}),
        )?;
        let attach = start.elapsed().as_secs_f64() * 1000.;
        let mut bytes = 0;
        for seq in 0..count {
            let text = format!("trp-{seq:06}");
            let start = Instant::now();
            a.input(format!("{text}\n").as_bytes())?;
            let mut buf = Vec::new();
            loop {
                if start.elapsed() > Duration::from_secs(10) || buf.len() > 1024 * 1024 {
                    return Err("echo timeout".into());
                }
                let block = a.output()?;
                bytes += block.len();
                buf.extend_from_slice(&block);
                if buf
                    .windows(text.len())
                    .filter(|s| *s == text.as_bytes())
                    .count()
                    >= 2
                {
                    break;
                }
            }
            echo.push(start.elapsed().as_secs_f64() * 1000.);
        }
        Ok(
            json!({"platform":c.hello,"connect_ms":connect,"attach_ack_ms":attach,
            "info":sample(info),"empty_snapshot":sample(snapshot),"pty_cat_round_trip":sample(echo),
            "received_bytes":bytes}),
        )
    })();
    c.call("session.close", json!({"name":name}))?;
    result
}
