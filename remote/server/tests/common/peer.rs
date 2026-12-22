// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

//! A client that speaks TRP by hand and keeps everything it was sent.
use super::*;

pub const ALL: [&str; 10] = [
    "attach.ready",
    "attach.resume",
    "attach.takeover",
    "attach.lease",
    "terminal.replies",
    "terminal.modes",
    "session.id",
    "session.view",
    "session.retain",
    "metadata.v1",
];
pub const SIZE: [u8; 8] = [24, 0, 80, 0, 0, 0, 0, 0];

/// One connection that keeps everything it was sent.
pub struct Peer {
    pub s: UnixStream,
    pub id: u32,
    /// (stream, kind, payload) not consumed yet, in order.
    pub frames: Vec<(u32, u8, Vec<u8>)>,
}

impl Peer {
    pub fn raw(f: &Fixture) -> Self {
        let s = UnixStream::connect(f.0.join("run/broker.sock")).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        Self {
            s,
            id: 0,
            frames: vec![],
        }
    }

    pub fn new(f: &Fixture) -> Self {
        let mut p = Self::raw(f);
        let hello = p.ok(0, "hello", json!({"version":1,"features":ALL}));
        assert_eq!(hello["enabled"], json!(ALL));
        p
    }

    pub fn take(&mut self, mut want: impl FnMut(&(u32, u8, Vec<u8>)) -> bool) -> Vec<u8> {
        let mut at = 0;
        loop {
            while at < self.frames.len() {
                if want(&self.frames[at]) {
                    return self.frames.remove(at).2;
                }
                at += 1;
            }
            self.frames.push(receive(&mut self.s));
        }
    }

    pub fn call(&mut self, n: u32, method: &str, params: Value) -> Value {
        self.id += 1;
        let id = self.id;
        let request = json!({"jsonrpc":"2.0","id":id,"method":method,"params":params});
        frame(&mut self.s, n, 0, request.to_string().as_bytes());
        let mine = |v: &[u8]| serde_json::from_slice::<Value>(v).unwrap()["id"] == id;
        let reply = self.take(|(s, kind, data)| *s == n && *kind == 0 && mine(data));
        serde_json::from_slice(&reply).unwrap()
    }

    pub fn ok(&mut self, n: u32, method: &str, params: Value) -> Value {
        let mut reply = self.call(n, method, params);
        assert!(reply["error"].is_null(), "{method}: {reply}");
        reply["result"].take()
    }

    pub fn refused(&mut self, n: u32, method: &str, params: Value) -> Value {
        let mut reply = self.call(n, method, params);
        assert!(reply["result"].is_null(), "{method}: {reply}");
        reply["error"]["data"].take()
    }

    pub fn event(&mut self, n: u32, method: &str) -> Value {
        let named = |v: &[u8]| serde_json::from_slice::<Value>(v).unwrap()["method"] == method;
        let event = self.take(|(s, kind, data)| *s == n && *kind == 0 && named(data));
        let mut v: Value = serde_json::from_slice(&event).unwrap();
        assert!(v["id"].is_null());
        v["params"].take()
    }

    pub fn output(&mut self, n: u32, text: &str) -> Vec<u8> {
        let mut out = Vec::new();
        while !String::from_utf8_lossy(&out).contains(text) {
            out.extend(self.take(|(s, kind, _)| *s == n && *kind == 2));
        }
        out
    }

    pub fn input(&mut self, n: u32, data: &[u8]) {
        frame(&mut self.s, n, 1, data);
    }

    /// The reason of the end, then END itself.
    pub fn ended(&mut self, n: u32) -> (Value, Vec<u8>) {
        let reason = self.event(n, "session.end");
        (reason, self.take(|(s, kind, _)| *s == n && *kind == 4))
    }

    /// Output bytes received so far and not looked at, for one stream.
    pub fn pending(&mut self, n: u32) -> Vec<u8> {
        let mut out = Vec::new();
        self.frames.retain(|(s, kind, data)| {
            let mine = *s == n && *kind == 2;
            if mine {
                out.extend(data);
            }
            !mine
        });
        out
    }
}

pub fn number(v: &Value) -> u64 {
    v.as_str().unwrap().parse().unwrap()
}

/// A session that answers each line, waiting for the first one.
pub fn echo(f: &Fixture, name: &str) -> String {
    let script = "stty -echo; echo up; while read l; do echo \"<$l>\"; done";
    f.ok(&["session", "create", name, "--", "/bin/sh", "-c", script]);
    let mut p = Peer::new(f);
    let id = p.ok(0, "session.info", json!({"name":name}))["sessionId"].take();
    p.ok(1, "session.view", json!({"name":name,"sessionId":id}));
    p.output(1, "up");
    frame(&mut p.s, 1, 4, &[]);
    p.ended(1);
    id.as_str().unwrap().to_owned()
}
