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
use super::wire::{Result, error};
use std::io::{self, IsTerminal, Write};

/// Below the text of a program that is still running.
const BELOW: &str = "\r\n\x1b[J";

/// A row of its own below a picture that stays. A program with a screen of its
/// own has used all rows, so its picture moves up.
fn under(place: &Place) -> &'static str {
    match place.traces.on_alternate() {
        true => "\x1b[999;1H\r\n",
        false => "\r\n\x1b[K",
    }
}

/// The session has no use for the user's terminal any more. What it has shown
/// last stays there if that is a failure.
pub(crate) fn give_back(place: &Place, failed: bool) {
    let mut out = io::stdout().lock();
    if !place.drawn || !out.is_terminal() {
        return;
    }
    let below = match (place.left, failed) {
        (true, _) => BELOW,
        (_, true) => under(place),
        _ => "",
    };
    let _ = write!(out, "{}{below}", place.traces.undo(failed));
    let _ = out.flush();
}

/// Tells the user something while the session cannot be reached.
pub(crate) fn tell(place: &mut Place, text: &str) -> Result<()> {
    let mut out = io::stdout().lock();
    if !place.drawn || !out.is_terminal() {
        return Ok(());
    }
    let all = format!("{}{}{text}", place.traces.undo(true), under(place));
    place.disturb(&all);
    write!(out, "{all}")
        .and_then(|_| out.flush())
        .map_err(error)
}
