// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

//! Blocking TRP client. No embedded broker or dependency on the macOS app.
pub use tako_protocol as wire;
mod client;
mod terminal;
pub use client::{Client, host_ok, ssh};
pub mod agent;
pub mod bench;
pub mod commands;
pub mod local;
#[cfg(test)]
mod tests;
