// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

//! The terminal of a client that only watches. Output wraps and scrolls
//! where the session's screen ends, so it has to have exactly that grid.
use super::terminal::Shape;
use super::wire::{Result, error};
use serde_json::Value;
use std::io::Write;
use std::time::{Duration, Instant};

/// A terminal that has not changed for this long has the size it stays with.
const SETTLED: Duration = Duration::from_millis(100);
/// Without a change for this long it does not do what it was asked for.
const PATIENCE: Duration = Duration::from_secs(1);
/// How often it is asked for the same grid. Something else may decide about
/// its size, such as a window manager, and take each one back.
const TRIES: usize = 10;

/// Rows and columns.
pub type Grid = (u16, u16);

#[derive(Default)]
pub(crate) struct Fit {
    /// What the session has, if the server tells it.
    grid: Option<Grid>,
    /// The terminal at the last look, and when it was found changed.
    shape: Option<Shape>,
    changed: Option<Instant>,
    /// When it was asked for the grid. Another change calls for a new try.
    asked: Option<Instant>,
    tries: usize,
    /// When it had the grid and could be left alone.
    fitted: Option<Instant>,
}

fn grid(shown: &Value) -> Option<Grid> {
    let side = |key: &str| {
        let side = shown[key].as_u64().filter(|side| *side > 0)?;
        u16::try_from(side).ok()
    };
    Some((side("rows")?, side("columns")?))
}

impl Fit {
    /// The session is `shown` with the grid that this returns.
    pub fn aim(&mut self, shown: &Value, now: Instant) -> Option<Grid> {
        let grid = grid(shown);
        let kept = |fitted| now - fitted >= PATIENCE;
        if self.fitted.take().is_some_and(kept) || grid != self.grid {
            self.tries = 0;
        }
        self.grid = grid;
        self.asked = None;
        grid
    }

    /// Looks at the terminal and returns whether it has the grid. Until then
    /// it is called again and again, and never waits by itself. Most terminals
    /// take a size when asked; otherwise the person has to do it. Nothing is
    /// asked while somebody still moves the edge of the window.
    pub fn step(&mut self, out: &mut impl Write, shape: Shape, now: Instant) -> Result<bool> {
        let before = self.shape.replace(shape);
        let Some((rows, columns)) = self.grid else {
            return Ok(true);
        };
        if before.is_some_and(|before| before != shape) {
            (self.changed, self.asked) = (Some(now), None);
        }
        let passed = |since: Option<Instant>, time| since.is_none_or(|at| now - at >= time);
        if !passed(self.changed, SETTLED) {
            return Ok(false);
        }
        if shape.grid() == (rows, columns) {
            self.fitted = Some(now);
            return Ok(true);
        }
        if self.asked.is_none() && self.tries < TRIES {
            write!(out, "\x1b[8;{rows};{columns}t")
                .and_then(|_| out.flush())
                .map_err(error)?;
            self.tries += 1;
            self.asked = Some(now);
        } else if passed(self.asked, PATIENCE) {
            let (own_rows, own_columns) = shape.grid();
            return Err(format!(
                "the session is {columns}x{rows} and this terminal \
                 {own_columns}x{own_rows}; give it the same size to watch"
            ));
        }
        Ok(false)
    }

    /// The terminal has another size since then, or had one for a moment and
    /// may have lost text.
    pub fn lost(&self, now: Shape) -> bool {
        let changes = self.shape.map(|shape| shape.changes);
        self.grid
            .is_some_and(|grid| now.grid() != grid || Some(now.changes) != changes)
    }
}

#[cfg(test)]
#[path = "fit_tests.rs"]
mod tests;
