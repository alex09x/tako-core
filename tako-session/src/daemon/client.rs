/*
 * tako-session — session runtime for Tako
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako-core
 * SPDX-License-Identifier: MIT
 */

//! One connection to a daemon: an attached terminal, or a short command.

use crate::ipc::FrameBuffer;
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;

/// What a connection is to the session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// A command (info, send, history), or not attached yet.
    Request,
    /// Sent `Init`: a terminal of protocol 3 or older.
    Terminal,
    /// The one protocol 4 client that types and sets the size.
    Writer,
    /// Sees the output and nothing else.
    Viewer,
}

pub struct Client {
    pub stream: UnixStream,
    /// Frames queued for the client; flushed when the socket is writable.
    pub write_buf: Vec<u8>,
    pub read_buf: FrameBuffer,
    pub has_pending_output: bool,
    /// Some bytes of `write_buf` already went out (a partial flush).
    pub has_flushed_bytes: bool,
    /// A write found the client gone: nothing more is queued for it, and
    /// what it sent is still read until EOF.
    pub write_closed: bool,
    pub role: Role,
    /// Replaced, or told its stream is over: only its queue still matters.
    pub closing: bool,
    /// A viewer waiting for its queue to drain (see `pace_viewers`).
    pub lagging: bool,
    /// The queue length at which a viewer counts as lagging.
    pub backlog_limit: usize,
    /// It was typing when the program ended: its last output is waited for.
    pub last_output: bool,
    /// The daemon answers terminal queries for this writer.
    pub replies_here: bool,
    /// The writer wants to hear how much input the PTY accepted.
    pub wants_ack: bool,
    /// The tracked environment the client sent (`EnvSet`).
    pub env_str: Option<Vec<u8>>,
}

impl Client {
    pub fn new(stream: UnixStream) -> Client {
        Client {
            stream,
            write_buf: Vec::with_capacity(65536),
            read_buf: FrameBuffer::new(),
            has_pending_output: false,
            has_flushed_bytes: false,
            write_closed: false,
            role: Role::Request,
            closing: false,
            lagging: false,
            backlog_limit: usize::MAX,
            last_output: false,
            replies_here: false,
            wants_ack: false,
            env_str: None,
        }
    }

    pub fn fd(&self) -> i32 {
        self.stream.as_raw_fd()
    }

    pub fn set_env(&mut self, env_str: &[u8]) {
        self.env_str = (!env_str.is_empty()).then(|| env_str.to_vec());
    }
}
