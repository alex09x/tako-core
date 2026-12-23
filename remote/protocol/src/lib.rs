// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

use serde_json::{Value, json};
use std::io::{self, Read, Write};

pub type Result<T> = std::result::Result<T, String>;
pub const JSON: u8 = 0;
pub const INPUT: u8 = 1;
pub const OUTPUT: u8 = 2;
pub const RESIZE: u8 = 3;
pub const END: u8 = 4;
pub const LIMIT: usize = 1024 * 1024;
pub const VERSION: u64 = 1;

/// Lets reads wait as long as it takes. macOS refuses to change a socket
/// whose peer has already closed it. What the peer sent can still be read,
/// and nothing would wait after that, so the refusal does not matter.
#[cfg(unix)]
pub fn wait_forever(socket: &std::os::unix::net::UnixStream) {
    let _ = socket.set_read_timeout(None);
}

pub struct Frame {
    pub stream: u32,
    pub kind: u8,
    pub data: Vec<u8>,
}

impl Frame {
    pub fn packet(stream: u32, kind: u8, data: &[u8]) -> Self {
        Self {
            stream,
            kind,
            data: data.to_vec(),
        }
    }

    pub fn json(stream: u32, data: Value) -> Self {
        Self {
            stream,
            kind: JSON,
            data: data.to_string().into_bytes(),
        }
    }

    pub fn reply(stream: u32, id: &Value, result: Result<Value>) -> Self {
        let mut value = json!({"jsonrpc":"2.0","id":id});
        match result {
            Ok(v) => value["result"] = v,
            Err(e) => value["error"] = json!({"code":-32000,"message":e}),
        }
        Self::json(stream, value)
    }

    pub fn read(r: &mut impl Read) -> io::Result<Self> {
        let mut partial = Partial::default();
        loop {
            if let Some(frame) = partial.read(r)? {
                return Ok(frame);
            }
        }
    }

    pub fn write(&self, w: &mut impl Write) -> io::Result<()> {
        if self.data.len() > LIMIT {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "TRP packet too large",
            ));
        }
        let mut h = *b"TR1\0\0\0\0\0\0\0\0\0";
        h[3] = self.kind;
        h[4..8].copy_from_slice(&self.stream.to_be_bytes());
        h[8..].copy_from_slice(&(self.data.len() as u32).to_be_bytes());
        w.write_all(&h)?;
        w.write_all(&self.data)?;
        w.flush()
    }
}

/// What has come of a frame. A reader that has something else to wait for, too,
/// takes it in parts.
#[derive(Default)]
pub struct Partial {
    head: [u8; 12],
    data: Vec<u8>,
    /// Bytes of both together.
    have: usize,
}

impl Partial {
    /// Reads once. Returns the frame if that was the rest of it, and takes
    /// nothing of the next one.
    pub fn read(&mut self, r: &mut impl Read) -> io::Result<Option<Frame>> {
        let rest = match self.have.checked_sub(self.head.len()) {
            None => &mut self.head[self.have..],
            Some(have) => &mut self.data[have..],
        };
        match r.read(rest) {
            Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(count) => self.have += count,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => return Ok(None),
            Err(e) => return Err(e),
        }
        let h = &self.head;
        let number = |at: usize| u32::from_be_bytes([h[at], h[at + 1], h[at + 2], h[at + 3]]);
        if self.have == h.len() {
            let len = number(8) as usize;
            if h[..3] != *b"TR1" || h[3] > END || len > LIMIT {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "invalid TRP header",
                ));
            }
            self.data = vec![0; len];
        }
        if self.have < h.len() + self.data.len() {
            return Ok(None);
        }
        self.have = 0;
        Ok(Some(Frame {
            stream: number(4),
            kind: h[3],
            data: std::mem::take(&mut self.data),
        }))
    }
}

pub fn valid_name(name: &str) -> bool {
    (1..=48).contains(&name.len())
        && name.as_bytes()[0].is_ascii_alphanumeric()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        && name != "logs"
}

pub fn error(e: impl std::fmt::Display) -> String {
    e.to_string()
}

pub fn valid_size(size: &[u8]) -> bool {
    if size.len() != 8 {
        return false;
    }
    let cells = u32::from(u16::from_le_bytes([size[0], size[1]]))
        * u32::from(u16::from_le_bytes([size[2], size[3]]));
    (1..=4194304).contains(&cells)
}

/// A size as TRP 1 writes it: the eight bytes of a RESIZE frame in an array.
/// With `attach.ready` it is an object with names instead.
pub fn size_json(size: &[u8; 8], named: bool) -> Value {
    if !named {
        return json!(size);
    }
    let at = |i: usize| u16::from_le_bytes([size[i], size[i + 1]]);
    json!({"rows":at(0),"columns":at(2),"width":at(4),"height":at(6)})
}

/// Either form of a size. The pixels may be left out of an object.
pub fn parse_size(v: &Value) -> Option<Vec<u8>> {
    let size = match v.as_object() {
        None => serde_json::from_value(v.clone()).ok()?,
        Some(o) => {
            let mut bytes = Vec::with_capacity(8);
            for (key, needed) in [
                ("rows", true),
                ("columns", true),
                ("width", false),
                ("height", false),
            ] {
                let side = match o.get(key) {
                    None if !needed => 0,
                    side => u16::try_from(side?.as_u64()?).ok()?,
                };
                bytes.extend(side.to_le_bytes());
            }
            bytes
        }
    };
    valid_size(&size).then_some(size)
}

pub fn state(s: &str) -> bool {
    matches!(
        s,
        "working" | "idle" | "done" | "error" | "needs_approval" | "waiting_for_input"
    )
}

pub fn progress(s: &str) -> bool {
    matches!(s, "pause" | "indeterminate" | "clear" | "error")
        || s.parse::<u8>().is_ok_and(|v| v <= 100)
}

pub mod base64;
pub mod local;
#[cfg(test)]
mod tests;
