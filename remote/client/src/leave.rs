/*
 * tako-core — remote terminal sessions
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako-core
 * SPDX-License-Identifier: MIT
 */

//! The user's terminal after a session. The program there goes on without it
//! or is gone, and cannot take back what it has turned on.
use super::resume::Place;
use std::io::{self, IsTerminal, Write};

/// Below the text of a program that is still running.
const BELOW: &str = "\r\n\x1b[J";

/// The session has no use for the user's terminal any more. What it has shown
/// last stays there if that is a failure.
pub(crate) fn give_back(place: &Place, failed: bool) {
    let mut out = io::stdout().lock();
    if !place.drawn || !out.is_terminal() {
        return;
    }
    let below = if place.left { BELOW } else { "" };
    let _ = write!(out, "{}{below}", place.traces.undo(failed));
    let _ = out.flush();
}
