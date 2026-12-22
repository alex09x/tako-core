// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

//! What a refused request tells the client. The message is for people and
//! may change; a program decides by the code, whether trying again can
//! help, and whether the request may have taken effect anyway.
use serde_json::{Value, json};

pub type Result<T> = std::result::Result<T, Failure>;

#[derive(Debug, PartialEq)]
pub struct Failure {
    pub code: &'static str,
    pub message: String,
    /// The connection to the session broke after the request went out.
    pub effects_unknown: bool,
    /// Extra members of the error's `data`.
    pub detail: Value,
}

impl Failure {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            effects_unknown: false,
            detail: Value::Null,
        }
    }

    pub fn effects_unknown(mut self) -> Self {
        self.effects_unknown = true;
        self
    }

    pub fn with(mut self, detail: Value) -> Self {
        self.detail = detail;
        self
    }

    /// What a program decides by; the message is for a person.
    pub fn data(&self) -> Value {
        let mut data = json!({
            "code": self.code,
            "retriable": matches!(self.code, "session_busy" | "unavailable"),
            "effects": if self.effects_unknown { "unknown" } else { "none" },
        });
        if let Some(extra) = self.detail.as_object() {
            for (key, value) in extra {
                data[key] = value.clone();
            }
        }
        data
    }

    /// The error object; `extended` for a client that offered features.
    pub fn to_json(&self, extended: bool) -> Value {
        let mut out = json!({"code":-32000,"message":self.message});
        if extended {
            out["data"] = self.data();
        }
        out
    }
}

/// The code of everything without a more specific one.
impl From<String> for Failure {
    fn from(message: String) -> Self {
        Self::new("failed", message)
    }
}

impl From<&str> for Failure {
    fn from(message: &str) -> Self {
        message.to_owned().into()
    }
}

impl From<Failure> for String {
    fn from(failure: Failure) -> Self {
        failure.message
    }
}

pub fn error(e: impl std::fmt::Display) -> Failure {
    e.to_string().into()
}

pub fn invalid(message: impl Into<String>) -> Failure {
    Failure::new("invalid_request", message)
}
