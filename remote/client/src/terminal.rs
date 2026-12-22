// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

use super::wire::{Result, error, valid_size};
use serde_json::Value;
use std::io::{self, Write};

pub(crate) fn terminal_size() -> [u8; 8] {
    let mut ws: libc::winsize = unsafe { std::mem::zeroed() };
    unsafe {
        libc::ioctl(1, libc::TIOCGWINSZ, &mut ws);
    }
    let mut size = [0; 8];
    for (field, n) in size
        .chunks_mut(2)
        .zip([ws.ws_row, ws.ws_col, ws.ws_xpixel, ws.ws_ypixel])
    {
        field.copy_from_slice(&n.to_le_bytes());
    }
    if valid_size(&size) {
        size
    } else {
        [24, 0, 80, 0, 0, 0, 0, 0]
    }
}

pub(crate) struct Raw(Option<libc::termios>);
impl Raw {
    pub(crate) fn enter() -> Result<Self> {
        unsafe {
            if libc::isatty(0) != 1 {
                return Ok(Self(None));
            }
            let mut old = std::mem::zeroed();
            if libc::tcgetattr(0, &mut old) != 0 {
                return Err(error(io::Error::last_os_error()));
            }
            let mut raw = old;
            libc::cfmakeraw(&mut raw);
            if libc::tcsetattr(0, libc::TCSANOW, &raw) != 0 {
                return Err(error(io::Error::last_os_error()));
            }
            Ok(Self(Some(old)))
        }
    }
}
impl Drop for Raw {
    fn drop(&mut self) {
        if let Some(old) = &self.0 {
            unsafe {
                libc::tcsetattr(0, libc::TCSANOW, old);
            }
        }
    }
}

/// Reads fd 0 without a buffer of its own: `poll` has to see everything
/// that was not taken.
pub(crate) fn read_keyboard(buf: &mut [u8]) -> io::Result<usize> {
    // SAFETY: buf is valid for its length.
    let n = unsafe { libc::read(0, buf.as_mut_ptr().cast(), buf.len()) };
    if n < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(n as usize)
}

/// Output wraps and scrolls where the session's screen ends, so a viewer's
/// terminal has to have exactly that size. Most terminals take it when
/// asked; otherwise the person has to do it.
pub(crate) fn fit(out: &mut impl Write, shown: &Value) -> Result<()> {
    // SAFETY: a plain question about an open descriptor.
    if unsafe { libc::isatty(1) } != 1 {
        return Ok(());
    }
    let side = |key: &str| shown[key].as_u64().unwrap_or(0) as u16;
    let (rows, columns) = (side("rows"), side("columns"));
    let now = || {
        let size = terminal_size();
        let at = |i: usize| u16::from_le_bytes([size[i], size[i + 1]]);
        (at(0), at(2))
    };
    if rows == 0 || columns == 0 || now() == (rows, columns) {
        return Ok(());
    }
    write!(out, "\x1b[8;{rows};{columns}t")
        .and_then(|_| out.flush())
        .map_err(error)?;
    for _ in 0..50 {
        std::thread::sleep(std::time::Duration::from_millis(20));
        if now() == (rows, columns) {
            return Ok(());
        }
    }
    let (own_rows, own_columns) = now();
    Err(format!(
        "the session is {columns}x{rows} and this terminal {own_columns}x{own_rows}; \
         give it the same size to watch"
    ))
}
