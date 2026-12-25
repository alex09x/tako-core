/*
 * tako-session — session runtime for Tako
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako-core
 * SPDX-License-Identifier: MIT
 */

//! The per-session daemon: it owns the PTY and the program on it, keeps the
//! screen in a `tako_core` terminal, and serves any number of clients over
//! the session socket. One daemon per session, so a crash ends one session.

mod attach;
mod client;
mod ending;
mod event_loop;
mod handlers;
mod inject;
mod input_queue;
mod labels;
mod offsets;
mod persona;
mod run;
mod screen;
pub mod spawn;
mod unfinished;

pub use client::{Client, Role};
pub use run::{Started, create_only, ensure_session};

use crate::ipc::{End, Exit, SessionId, Tag, append_frame};
use crate::{log, osc7};
use input_queue::{InputQueue, Source};
use offsets::OutputLog;
use std::collections::BTreeMap;
use std::path::PathBuf;
use tako_core::terminal::{GraphemeWidthMethod, Terminal};
use unfinished::Unfinished;

/// Most bytes queued for the program's input; more is dropped, newest first.
pub const PTY_WRITE_BUF_MAX: usize = 256 * 1024;

/// The largest output frame. A broker refuses frames over 32 MiB, and a
/// screen inside an unfinished image or what a client hands back can be larger.
const MAX_OUTPUT: usize = 1024 * 1024;

/// How a daemon is set up before it starts.
#[derive(Clone, Debug, Default)]
pub struct Options {
    pub session: String,
    pub socket_path: PathBuf,
    pub log_dir: PathBuf,
    pub log_mode: u32,
    /// The program to run; None runs a login shell.
    pub command: Option<Vec<String>>,
    pub shell: String,
    pub task_mode: bool,
    /// `k=v` pairs the session starts with.
    pub initial_labels: Option<String>,
    /// Where the program starts: an OSC 7 URI or an absolute path.
    pub cwd: Option<Vec<u8>>,
    pub max_scrollback_lines: usize,
    /// The terminal of whoever starts the session does not join characters to
    /// grapheme clusters until a program asks for that (mode 2027).
    pub legacy_width: bool,
    /// Stay reachable after the program ends, to say how it ended.
    pub retain: Option<Retain>,
}

/// What an ended session keeps, and for how long.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Retain {
    pub seconds: u32,
    /// Keep the last screen too, not only the exit status.
    pub screen: bool,
}

pub struct Daemon {
    pub opts: Options,
    pub clients: Vec<Client>,
    pub labels: BTreeMap<String, String>,
    /// The client whose size and input lead the session, by socket fd.
    pub leader: Option<i32>,
    /// Bytes waiting for the PTY.
    input: InputQueue,
    output: OutputLog,
    unfinished: Unfinished,
    /// Names this PTY and no other, for as long as it lives.
    pub id: SessionId,
    /// Known only to the last protocol 4 writer, so that nobody else can
    /// come back as that writer; 0 once an older terminal has led since.
    /// It opens the session for typing: never shown to others or logged.
    pub epoch: u64,
    /// The input offset last reported to a writer.
    acknowledged: u64,
    /// Set once the program has been waited for.
    pub exit: Option<Exit>,
    /// Why the loop stopped, for the clients still attached.
    end: End,
    /// Until when an ended session stays reachable.
    retained_until: Option<std::time::Instant>,
    pub running: bool,
    pub pid: i32,
    pub pty_fd: i32,
    /// The working directory as OSC 7 reports it (`file://host/path`).
    pub cwd: Vec<u8>,
    /// The same directory as a local path; empty when it is on another host.
    pub cwd_path: Vec<u8>,
    pub has_pty_output: bool,
    pub has_had_client: bool,
    /// Unix seconds.
    pub created_at: u64,
    pub task_mode: bool,
    pub task_id: [u8; 4],
    pub task_exit_code: Option<u8>,
    pub task_ended_at: Option<u64>,
    pub term: Terminal,
}

fn random<const N: usize>() -> [u8; N] {
    let mut bytes = [0; N];
    // SAFETY: bytes is valid for its length, far below the 256-byte limit.
    let ok = unsafe { libc::getentropy(bytes.as_mut_ptr().cast(), N) } == 0;
    assert!(ok, "no system randomness");
    bytes
}

pub fn unix_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

impl Daemon {
    pub fn new(opts: Options) -> Daemon {
        let task_mode = opts.task_mode;
        let mut d = Daemon {
            clients: Vec::new(),
            labels: BTreeMap::new(),
            leader: None,
            input: InputQueue::default(),
            output: OutputLog::default(),
            unfinished: Unfinished::default(),
            // A broker takes zeros for a session without an id.
            id: u128::from_le_bytes(random()).max(1).to_le_bytes(),
            epoch: 0,
            acknowledged: 0,
            exit: None,
            end: End::Unknown,
            retained_until: None,
            running: true,
            pid: 0,
            pty_fd: -1,
            cwd: Vec::new(),
            cwd_path: Vec::new(),
            has_pty_output: false,
            has_had_client: false,
            created_at: unix_seconds(),
            task_mode,
            task_id: *b"0000",
            task_exit_code: None,
            task_ended_at: None,
            term: Terminal::with_scrollback(80, 24, opts.max_scrollback_lines),
            opts,
        };
        if d.opts.legacy_width {
            d.term
                .set_grapheme_width_method(GraphemeWidthMethod::Legacy);
        }
        if let Some(cwd) = d.opts.cwd.clone() {
            d.set_cwd(&cwd);
        }
        d
    }

    /// Stores the working directory from an OSC 7 value or a plain path.
    pub fn set_cwd(&mut self, value: &[u8]) {
        let host = osc7::hostname();
        let Some(cwd) = osc7::parse(value, &host) else {
            log::warn(&format!(
                "ignoring unusable cwd={}",
                String::from_utf8_lossy(value)
            ));
            return;
        };
        self.cwd = if value.first() == Some(&b'/') {
            osc7::to_uri(value, &host)
        } else {
            value.to_vec()
        };
        self.cwd_path = if cwd.is_local { cwd.path } else { Vec::new() };
        log::info(&format!(
            "set cwd={} path={}",
            String::from_utf8_lossy(&self.cwd),
            String::from_utf8_lossy(&self.cwd_path)
        ));
    }

    /// Picks up a directory change the program reported.
    pub fn set_pwd(&mut self) {
        let Some(pwd) = self.term.working_directory().map(|p| p.as_bytes().to_vec()) else {
            return;
        };
        if pwd != self.cwd {
            self.set_cwd(&pwd);
        }
    }

    /// Queues input that is not the protocol 4 writer's, which has a limit
    /// of its own: a long paste must not cost a program its reply. Returns
    /// false when there was no room.
    pub fn queue_pty_input(&mut self, data: &[u8], source: Source) -> bool {
        let queued = self.input.len() - self.input.writer_len();
        if queued + data.len() > PTY_WRITE_BUF_MAX {
            log::warn(&format!(
                "pty input dropped {} bytes (buffer full, shell not reading)",
                data.len()
            ));
            return false;
        }
        self.input.push(data, source);
        true
    }

    pub fn has_terminal_client(&self) -> bool {
        let writes = |c: &Client| matches!(c.role, Role::Terminal | Role::Writer);
        self.clients.iter().any(writes)
    }

    pub fn client_index(&self, fd: i32) -> Option<usize> {
        self.clients.iter().position(|c| c.fd() == fd)
    }

    /// Queues a frame for the client at `i`.
    pub fn send(&mut self, i: usize, tag: Tag, payload: &[u8]) {
        let c = &mut self.clients[i];
        if c.write_closed || c.closing {
            return;
        }
        append_frame(&mut c.write_buf, tag, payload);
        c.has_pending_output = true;
    }

    /// Queues output of any size in frames a client accepts.
    pub fn send_output(&mut self, i: usize, data: &[u8]) {
        for part in data.chunks(MAX_OUTPUT) {
            self.send(i, Tag::OUTPUT, part);
        }
    }

    /// Shows output of any size to every client, and later to those that
    /// come back.
    pub fn show(&mut self, data: &[u8]) {
        self.output.push(data);
        for part in data.chunks(MAX_OUTPUT) {
            self.broadcast(Tag::OUTPUT, part);
        }
    }

    pub fn broadcast(&mut self, tag: Tag, payload: &[u8]) {
        for c in self.clients.iter_mut().filter(|c| c.follows_output()) {
            append_frame(&mut c.write_buf, tag, payload);
            c.has_pending_output = true;
        }
    }

    /// Makes the client at `i`, a terminal of protocol 3 or older, the
    /// leader and asks it for its size. It may type now: a writer that comes
    /// back later is not the only one that did.
    pub fn set_leader(&mut self, i: usize) {
        let fd = self.clients[i].fd();
        log::info(&format!("setting new leader client_fd={fd}"));
        self.leader = Some(fd);
        self.epoch = 0;
        self.input.discard_writer();
        self.send(i, Tag::RESIZE, b"");
    }

    pub fn is_leader(&self, i: usize) -> bool {
        self.leader == Some(self.clients[i].fd())
    }

    /// Drops the client at `i`. With `shutdown_on_last`, the last one leaving
    /// ends the session; returns whether it did.
    pub fn close_client(&mut self, i: usize, shutdown_on_last: bool) -> bool {
        let fd = self.clients[i].fd();
        if self.leader == Some(fd) {
            log::info(&format!(
                "unsetting leader session={} fd={fd}",
                self.opts.session
            ));
            self.leader = None;
        }
        self.clients.remove(i);
        log::info(&format!(
            "client disconnected fd={fd} remaining={}",
            self.clients.len()
        ));
        if shutdown_on_last && self.clients.is_empty() {
            self.shutdown();
            return true;
        }
        false
    }

    pub fn shutdown(&mut self) {
        log::info(&format!(
            "shutting down daemon session={}",
            self.opts.session
        ));
        self.running = false;
        self.clients.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::{Client, Daemon, MAX_OUTPUT, Options};
    use crate::ipc::{Exit, FrameBuffer, Tag};

    fn with_client() -> Daemon {
        let (ours, _) = std::os::unix::net::UnixStream::pair().unwrap();
        let mut d = Daemon::new(Options::default());
        d.clients.push(Client::new(ours));
        d
    }

    /// The output that waits for the client, whose frames have to be small.
    fn sent(d: &Daemon) -> Vec<u8> {
        let mut frames = FrameBuffer::new();
        frames.push(&d.clients[0].write_buf);
        let mut got = Vec::new();
        while let Some(frame) = frames.next_frame() {
            assert_eq!(frame.header.tag, Tag::OUTPUT);
            assert!(frame.payload.len() <= MAX_OUTPUT);
            got.extend_from_slice(frame.payload);
        }
        got
    }

    #[test]
    fn a_large_restore_goes_out_in_small_frames() {
        let mut d = with_client();
        let data: Vec<u8> = (0..MAX_OUTPUT * 2 + 5).map(|n| n as u8).collect();
        d.send_output(0, &data);
        assert!(sent(&d) == data);
    }

    /// It gets longer on the way: the mode is added behind each reset.
    #[test]
    fn what_a_client_hands_back_goes_out_in_small_frames() {
        let mut d = with_client();
        // There is no program to tell about it.
        d.exit = Some(Exit::Code(0));
        let mut data = vec![0; MAX_OUTPUT - 2];
        data.extend_from_slice(b"\x1bc");
        d.dispatch(0, Tag::OUTPUT, &data);
        d.dispatch(0, Tag::OUTPUT, b"later");
        data.extend_from_slice(b"\x1b[?2027hlater");
        assert!(sent(&d) == data);
        assert_eq!(d.output.offset(), data.len() as u64);
    }

    #[test]
    fn a_query_split_anywhere_gets_exactly_one_reply() {
        let asked = b"\x1b[c text \x1b[>0c\x1b[6n";
        let whole = Daemon::new(Options::default()).feed(asked).replies;
        assert!(whole.starts_with(b"\x1b[?62;22c\x1b[>1;"), "{whole:?}");
        for at in 0..=asked.len() {
            let mut d = Daemon::new(Options::default());
            let mut got = d.feed(&asked[..at]).replies;
            got.extend(d.feed(&asked[at..]).replies);
            assert_eq!(got, whole, "split at {at}");
        }
    }

    #[test]
    fn a_title_query_never_types_the_title() {
        let mut d = Daemon::new(Options::default());
        let got = d.feed(b"\x1b]2;rm -rf x\x07\x1b[21t\x1b[c\x1b[21t").replies;
        let expected = b"\x1b]l\x1b\\\x1b[?62;22c\x1b]l\x1b\\";
        assert_eq!(got, expected, "{:?}", String::from_utf8_lossy(&got));
    }

    #[test]
    fn a_query_inside_a_string_or_a_reply_is_text() {
        let mut d = Daemon::new(Options::default());
        for text in [
            &b"\x1b]2;a[c >0c\x07"[..],
            b"\x1bP1$r\x1b\\",
            b"\x1b[?62;22c",
        ] {
            assert_eq!(d.feed(text).replies, b"", "{text:?}");
        }
    }
}
