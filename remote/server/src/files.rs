// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

//! How many files the server may open. A connection takes two of them and a
//! stream three more, and a Mac gives a program 256. The server takes more, and
//! its sessions start with the limit that it was given.
use std::os::unix::process::CommandExt;
use std::process::Command;
use std::sync::OnceLock;

/// macOS takes no more than this.
const MOST: libc::rlim_t = 10240;

static GIVEN: OnceLock<libc::rlimit> = OnceLock::new();

pub fn take_more() {
    let mut given = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: the limits are valid for both calls.
    unsafe {
        if libc::getrlimit(libc::RLIMIT_NOFILE, &mut given) != 0 {
            return;
        }
        let more = libc::rlimit {
            rlim_cur: given.rlim_max.min(MOST),
            ..given
        };
        if more.rlim_cur > given.rlim_cur && libc::setrlimit(libc::RLIMIT_NOFILE, &more) == 0 {
            let _ = GIVEN.set(given);
        }
    }
}

pub fn give_back(command: &mut Command) {
    let Some(&given) = GIVEN.get() else {
        return;
    };
    // SAFETY: setrlimit may be called between fork and exec.
    unsafe {
        command.pre_exec(move || {
            libc::setrlimit(libc::RLIMIT_NOFILE, &given);
            Ok(())
        });
    }
}
