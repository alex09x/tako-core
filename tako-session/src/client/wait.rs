/*
 * tako-session — session runtime for Tako
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako-core
 * SPDX-License-Identifier: MIT
 */

//! Waiting for the terminal and the session at the same time.

use std::io;

/// `poll` without a time limit.
pub fn wait(fds: &mut [libc::pollfd]) -> io::Result<()> {
    // SAFETY: fds is valid for its length.
    if unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, -1) } < 0 {
        return Err(io::Error::last_os_error());
    }
    #[cfg(target_os = "macos")]
    if fds.iter().any(|fd| fd.revents & libc::POLLNVAL != 0) {
        return select(fds);
    }
    Ok(())
}

/// macOS cannot poll a terminal that was opened as `/dev/tty`. It returns at
/// once, and the client would try again and again.
#[cfg(target_os = "macos")]
fn select(fds: &mut [libc::pollfd]) -> io::Result<()> {
    unsafe extern "C" {
        /// The one that programs in C get. It takes a set of any length.
        #[link_name = "select$DARWIN_EXTSN"]
        fn select(
            count: i32,
            read: *mut u32,
            write: *mut u32,
            failed: *mut u32,
            time: *mut libc::timeval,
        ) -> i32;
    }
    // A bit for every descriptor up to the last one.
    let last = fds.iter().map(|fd| fd.fd).max().unwrap_or(0);
    let place = |fd: &libc::pollfd| (fd.fd as usize / 32, 1 << (fd.fd % 32));
    let mut sets = [libc::POLLIN, libc::POLLOUT].map(|event| {
        let mut set = vec![0_u32; last as usize / 32 + 1];
        for fd in fds.iter().filter(|fd| fd.events & event != 0) {
            let (word, bit) = place(fd);
            set[word] |= bit;
        }
        set
    });
    let [read, write] = &mut sets;
    let (none, forever) = (std::ptr::null_mut(), std::ptr::null_mut());
    // SAFETY: both sets are long enough for `last`.
    if unsafe {
        select(
            last + 1,
            read.as_mut_ptr(),
            write.as_mut_ptr(),
            none,
            forever,
        )
    } < 0
    {
        return Err(io::Error::last_os_error());
    }
    for fd in fds {
        let (word, bit) = place(fd);
        let found = |set: &[u32], event| if set[word] & bit != 0 { event } else { 0 };
        fd.revents = found(read, libc::POLLIN) | found(write, libc::POLLOUT);
    }
    Ok(())
}
