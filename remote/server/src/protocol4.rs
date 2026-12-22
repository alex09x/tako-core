// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

//! The session daemon's protocol 4 as the broker uses it (tags and layouts
//! in docs/session-protocol.md). Offsets and epochs are 64-bit, which JSON
//! numbers do not carry exactly everywhere: they travel as decimal strings.
use super::fail::{Failure, Result, invalid};
use super::runtime as rt;
use serde_json::{Value, json};
use std::os::unix::net::UnixStream;

pub const STATUS: u8 = 25;
pub const ATTACH: u8 = 26;
pub const ATTACHED: u8 = 27;
pub const READY: u8 = 28;
pub const TERMINAL: u8 = 29;
pub const INPUT_ACK: u8 = 30;
pub const END: u8 = 31;

pub const VIEW: u8 = 1;
pub const REPLIES: u8 = 2;
pub const TAKEOVER: u8 = 4;
pub const RESUME: u8 = 8;
pub const ACK: u8 = 16;

/// What a client's terminal has to do for a program that switched it on.
/// Without it keys, clicks or pasted text arrive in a form the program
/// takes for something else.
const MODES: [(&str, u16); 4] = [
    ("kitty-keyboard", 1),
    ("modify-other-keys", 2),
    ("sgr-mouse", 4),
    ("bracketed-paste", 8),
];

pub type SessionId = [u8; 16];

fn u64_at(b: &[u8], i: usize) -> u64 {
    u64::from_le_bytes(b[i..i + 8].try_into().unwrap())
}

fn i32_at(b: &[u8], i: usize) -> i32 {
    i32::from_le_bytes(b[i..i + 4].try_into().unwrap())
}

pub fn hex(id: &SessionId) -> String {
    id.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn parse_id(v: &Value) -> Result<SessionId> {
    let text = v
        .as_str()
        .filter(|s| s.len() == 32 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
        .ok_or_else(|| invalid("expected a sessionId of 32 lowercase hex digits"))?;
    let mut id = [0; 16];
    for (i, byte) in id.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[i * 2..i * 2 + 2], 16).unwrap();
    }
    // To the session this means "any": it must not pass for a check.
    if id == [0; 16] {
        return Err(invalid("no session has the sessionId 0"));
    }
    Ok(id)
}

pub fn parse_u64(v: &Value, name: &str) -> Result<u64> {
    v.as_str()
        .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| invalid(format!("expected {name} as a decimal string")))
}

#[derive(Debug, PartialEq)]
pub struct Status {
    pub viewers: u32,
    pub id: SessionId,
    pub writer: bool,
    /// `{"code":N}`, `{"signal":N}` or null while the program runs.
    pub exit: Value,
}

impl Status {
    pub fn decode(b: &[u8]) -> Option<Self> {
        if b.len() < 56 || i32_at(b, 0) < 4 {
            return None;
        }
        Some(Self {
            viewers: i32_at(b, 4) as u32,
            id: b[8..24].try_into().unwrap(),
            writer: b[48] != 0,
            exit: match b[49] {
                1 => json!({"code":i32_at(b, 52)}),
                2 => json!({"signal":i32_at(b, 52)}),
                _ => Value::Null,
            },
        })
    }
}

/// Asks a session that may be older than protocol 4: such a daemon ignores
/// the first request and answers only the Info behind it.
pub fn status(s: &mut UnixStream) -> Result<(Option<Status>, Vec<u8>)> {
    rt::write(s, STATUS, &[])?;
    rt::write(s, 6, &[])?;
    let mut status = None;
    loop {
        match rt::answer(s)? {
            (STATUS, b) => status = Status::decode(&b),
            (6, info) if info.len() == 552 => return Ok((status, info)),
            _ => return Err("invalid session info".into()),
        }
    }
}

#[derive(Default)]
pub struct Attach {
    pub size: Vec<u8>,
    pub flags: u8,
    pub id: SessionId,
    pub epoch: u64,
    pub output: u64,
    pub terminal: String,
    /// The modes the client's terminal has, if the client says so.
    pub modes: Option<u16>,
}

impl Attach {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = vec![0; 48];
        out[..8].copy_from_slice(&self.size);
        out[8] = self.flags;
        if let Some(modes) = self.modes {
            out[9] = 1;
            out[10..12].copy_from_slice(&modes.to_le_bytes());
        }
        out[16..32].copy_from_slice(&self.id);
        out[32..40].copy_from_slice(&self.epoch.to_le_bytes());
        out[40..48].copy_from_slice(&self.output.to_le_bytes());
        out.extend_from_slice(self.terminal.as_bytes());
        out
    }
}

#[derive(Debug, PartialEq)]
pub enum Verdict {
    /// The members the attach reply and `session.restore` share.
    Accepted(Value),
    Busy,
    Refused(Failure),
}

/// The session's answer to an attach. A viewer is told nothing about the
/// writer's place: the epoch opens the session for typing.
pub fn verdict(b: &[u8], viewer: bool) -> Result<Verdict> {
    if b.len() < 24 {
        return Err("invalid attach response".into());
    }
    let two = |i: usize| u16::from_le_bytes([b[i], b[i + 1]]);
    Ok(match b[0] {
        0 => {
            let mut details = json!({
                "restore": if b[1] == 0 { "full" } else { "delta" },
                "rows": two(4),
                "columns": two(6),
            });
            if !viewer {
                details["sameWriter"] = json!(b[2] != 0);
                details["epoch"] = json!(u64_at(b, 8).to_string());
                details["inputOffset"] = json!(u64_at(b, 16).to_string());
            }
            Verdict::Accepted(details)
        }
        1 => Verdict::Refused(replaced()),
        2 => Verdict::Busy,
        4 => {
            let missing = u64_at(b, 16);
            let has = |(_, bit): &&(&str, u16)| missing & u64::from(*bit) != 0;
            let names: Vec<_> = MODES.iter().filter(has).map(|(name, _)| *name).collect();
            let message = format!(
                "the program uses {}, which this terminal does not have",
                names.join(", ")
            );
            Verdict::Refused(
                Failure::new("unsupported_modes", message).with(json!({"missing":names})),
            )
        }
        _ => Verdict::Refused(invalid(
            "the session refused the size or terminal description",
        )),
    })
}

pub fn replaced() -> Failure {
    Failure::new("session_replaced", "session replaced; reconnect refused")
}

/// The offset in a Ready or InputAck frame.
pub fn offset(b: &[u8]) -> Value {
    json!({"offset": if b.len() < 8 { "0".into() } else { u64_at(b, 0).to_string() }})
}

pub fn end(b: &[u8]) -> Value {
    if b.len() < 8 {
        return json!({"reason":"unknown"});
    }
    let value = i32_at(b, 4);
    match b[0] {
        1 => json!({"reason":"exited","code":value}),
        2 => json!({"reason":"signaled","signal":value}),
        3 => json!({"reason":"closed"}),
        4 => json!({"reason":"superseded"}),
        5 => json!({"reason":"detached"}),
        6 => json!({"reason":"service_interruption"}),
        7 => json!({"reason":"input_overflow"}),
        _ => json!({"reason":"unknown"}),
    }
}

/// Names from a newer client mean nothing to this server and are skipped.
pub fn modes(v: &Value) -> Result<u16> {
    let bad = || invalid("expected modes as an array of names");
    let mut bits = 0;
    for name in v.as_array().ok_or_else(bad)? {
        let name = name.as_str().ok_or_else(bad)?;
        bits |= MODES.iter().find(|(m, _)| *m == name).map_or(0, |m| m.1);
    }
    Ok(bits)
}

/// The `terminal` object as the daemon's `key=value` lines. The daemon drops
/// a description with anything wrong in it and does not say so: every value
/// is checked here. A line break would smuggle in another key.
pub fn terminal(v: &Value) -> Result<String> {
    if v.is_null() {
        return Ok(String::new());
    }
    let object = v
        .as_object()
        .ok_or_else(|| invalid("expected a terminal object"))?;
    let mut out = String::new();
    let mut add = |key: &str, value: &str| out.push_str(&format!("{key}={value}\n"));
    let color = |v: &Value| {
        v.as_str()
            .filter(|s| s.len() == 6 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            .map(str::to_owned)
            .ok_or_else(|| invalid("expected a color as six hex digits"))
    };
    let plain = |b: u8| b.is_ascii_alphanumeric() || b" ._-()/+".contains(&b);
    for (key, value) in object {
        match key.as_str() {
            "name" => {
                let name = value
                    .as_str()
                    .filter(|s| (1..=64).contains(&s.len()) && s.bytes().all(plain))
                    .ok_or_else(|| invalid("invalid terminal name"))?;
                add("name", name);
            }
            "foreground" => add("fg", &color(value)?),
            "background" => add("bg", &color(value)?),
            "cursor" => add("cursor", &color(value)?),
            "dark" => {
                let dark = value
                    .as_bool()
                    .ok_or_else(|| invalid("expected dark as a boolean"))?;
                add("dark", if dark { "1" } else { "0" });
            }
            "palette" => {
                let entries = value
                    .as_object()
                    .ok_or_else(|| invalid("expected a palette object"))?;
                for (index, value) in entries {
                    let index: u8 = index
                        .parse()
                        .map_err(|_| invalid("invalid palette index"))?;
                    add(&format!("p{index}"), &color(value)?);
                }
            }
            _ => {}
        }
    }
    if out.len() > 4096 {
        return Err(invalid("the terminal description is too long"));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_terminal_description_cannot_smuggle_a_line() {
        let v = json!({"name":"tako","background":"102030","dark":true,
            "palette":{"1":"ff0000"},"later":[1]});
        let mut lines: Vec<_> = terminal(&v).unwrap().lines().map(str::to_owned).collect();
        lines.sort();
        assert_eq!(lines, ["bg=102030", "dark=1", "name=tako", "p1=ff0000"]);
        for bad in [
            json!({"name":"a\nfg=000000"}),
            json!({"name":1}),
            json!({"name":""}),
            json!({"name":"a".repeat(65)}),
            json!({"background":"not-a-color"}),
            json!({"palette":{"1":"+12345"}}),
            json!({"palette":{"256":"ff0000"}}),
            json!([]),
        ] {
            assert_eq!(terminal(&bad).unwrap_err().code, "invalid_request");
        }
    }

    #[test]
    fn ids_and_offsets_are_strict() {
        let id = parse_id(&json!("000102030405060708090a0b0c0d0eff")).unwrap();
        assert_eq!((id[1], id[15]), (1, 255));
        assert_eq!(hex(&id), "000102030405060708090a0b0c0d0eff");
        for bad in [
            json!("00"),
            json!("0".repeat(32)),
            json!("000102030405060708090A0B0C0D0EFF"),
            json!("é00102030405060708090a0b0c0d0ef"),
            json!(7),
        ] {
            assert!(parse_id(&bad).is_err());
        }
        assert_eq!(
            parse_u64(&json!("18446744073709551615"), "x").unwrap(),
            u64::MAX
        );
        for bad in [
            json!("+1"),
            json!(""),
            json!("18446744073709551616"),
            json!(1),
        ] {
            assert!(parse_u64(&bad, "x").is_err());
        }
    }
}
