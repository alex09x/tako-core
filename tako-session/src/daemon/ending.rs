/*
 * tako-session — session runtime for Tako
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako-core
 * SPDX-License-Identifier: MIT
 */

//! The program's end: its exit status, the time an ended session stays
//! reachable, and the last frame each attached client gets.

use super::Daemon;
use super::attach::end_of;
use super::event_loop::{pollfd, write_fd};
use crate::ipc::{End, Exit};
use crate::log;
use std::io::ErrorKind::{Interrupted, WouldBlock};
use std::time::{Duration, Instant};
use tako_core::terminal::Terminal;

/// How long a program that closed its terminal has to exit before its
/// status is reported as unknown.
const EXIT_WAIT: Duration = Duration::from_millis(200);

/// How long a writer that still has output to get may read nothing after
/// the program's end, and how long it may take in all.
const WRITER_STALL: Duration = Duration::from_secs(5);
const WRITER_DRAIN: Duration = Duration::from_secs(60);

impl Daemon {
    /// The PTY hung up. A session told to stay reachable keeps its status
    /// (and its screen, when asked) for the time it was given.
    pub fn program_ended(&mut self) {
        self.exit = wait_for_exit(self.pid);
        self.end = self.exit.map_or(End::Unknown, end_of);
        // Reachable without a status would only look alive.
        let (Some(retain), Some(_)) = (self.opts.retain, self.exit) else {
            self.running = false;
            return;
        };
        log::info(&format!("keeping the ended session {retain:?}"));
        // SAFETY: the PTY master is ours, and closed only here or in `run`.
        unsafe { libc::close(self.pty_fd) };
        self.pty_fd = -1;
        self.input.close();
        self.leader = None;
        self.retire_streams(self.end);
        if !retain.screen {
            // The tail is the screen's text as much as the screen is.
            self.output.cut();
            let grid = self.term.active_grid();
            self.term = Terminal::with_scrollback(grid.cols(), grid.rows(), 0);
            self.has_pty_output = false;
        }
        self.retained_until = Some(Instant::now() + Duration::from_secs(u64::from(retain.seconds)));
    }

    /// The poll timeout: -1 while the program runs, the time left once it
    /// has ended, None when that is over.
    pub fn retained_for(&self) -> Option<i32> {
        let Some(until) = self.retained_until else {
            return Some(-1);
        };
        let left = until.checked_duration_since(Instant::now())?;
        // One more millisecond than the truncated rest, so it never spins.
        Some(i32::try_from(left.as_millis() + 1).unwrap_or(i32::MAX))
    }

    /// The last word to every attached client, before the session goes.
    pub fn say_goodbye(&mut self) {
        self.retire_streams(self.end);
        self.flush_retired(1000);
    }

    /// Writes out what retired clients still have queued, side by side, all
    /// of them within `timeout_ms`. Only a writer whose program has ended
    /// gets longer, while it reads: this is the end of the output.
    pub fn flush_retired(&mut self, timeout_ms: u64) {
        let start = Instant::now();
        let mut moved = start;
        loop {
            let late = start.elapsed() >= Duration::from_millis(timeout_ms);
            let waiting = moved.elapsed() < WRITER_STALL && start.elapsed() < WRITER_DRAIN;
            let mut fds = Vec::new();
            for c in self.clients.iter_mut().filter(|c| c.closing) {
                if c.write_buf.is_empty() || late && !(c.last_output && waiting) {
                    continue;
                }
                match write_fd(c.fd(), &c.write_buf) {
                    Ok(n) => {
                        c.write_buf.drain(..n);
                        if n > 0 && c.last_output {
                            moved = Instant::now();
                        }
                    }
                    Err(e) if [WouldBlock, Interrupted].contains(&e.kind()) => {}
                    Err(_) => c.write_buf.clear(),
                }
                if !c.write_buf.is_empty() {
                    fds.push(pollfd(c.fd(), libc::POLLOUT));
                }
            }
            if fds.is_empty() {
                break;
            }
            // SAFETY: fds is a valid array of its length.
            unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, 50) };
        }
        for c in self.clients.iter_mut().filter(|c| c.closing) {
            c.write_buf.clear();
        }
    }
}

fn wait_for_exit(pid: i32) -> Option<Exit> {
    let until = Instant::now() + EXIT_WAIT;
    loop {
        let mut status = 0;
        // SAFETY: status is valid for waitpid to write; the pid is our child.
        let got = unsafe { libc::waitpid(pid, &mut status, libc::WNOHANG) };
        if got == pid {
            return Some(if libc::WIFSIGNALED(status) {
                Exit::Signal(libc::WTERMSIG(status))
            } else {
                Exit::Code(libc::WEXITSTATUS(status))
            });
        }
        if got < 0 || Instant::now() >= until {
            return None;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}
