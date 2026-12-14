// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

use super::wire::{Result, error, valid_size};
use std::io;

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
