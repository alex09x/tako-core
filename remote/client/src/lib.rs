// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

//! Blocking TRP client. No embedded broker or dependency on the macOS app.
pub use tako_protocol as wire;
mod client;
mod fit;
mod interactive;
mod keys;
mod leave;
mod messages;
mod metadata;
mod open;
mod pulse;
mod relay;
mod resume;
mod retry;
mod send;
mod ssh;
mod terminal;
mod text;
mod traces;
pub use client::{Callbacks, Client, Event, FEATURES};
pub use interactive::{Identity, Options};
pub use ssh::{host_ok, ssh};
pub mod agent;
pub mod bench;
pub mod commands;
mod layout;

impl Client {
    pub fn close_all(&mut self, sessions: serde_json::Value) -> wire::Result<serde_json::Value> {
        if !self.hello["features"]
            .as_array()
            .is_some_and(|v| v.iter().any(|f| f == "session.closeAll"))
        {
            return Err(
                "Update Tako Server to end all sessions. Forget Only is still available.".into(),
            );
        }
        self.call("session.closeAll", serde_json::json!({"sessions":sessions}))
    }
}
pub mod local;
#[cfg(test)]
mod tests;
