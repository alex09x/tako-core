/*
 * tako-session — session runtime for Tako
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako-core
 * SPDX-License-Identifier: MIT
 */

//! Protocol 4 attach: one exclusive writer with an epoch, any number of
//! viewers, and a restore that joins the live output without a gap. The
//! loop is single-threaded, so the restore and the offset it ends at are
//! taken together: nothing can be printed between them.

use super::handlers::{foreground_pgrp, set_winsize, usable_size};
use super::input_queue::Source;
use super::persona::Persona;
use super::{Client, Daemon, PTY_WRITE_BUF_MAX, Role};
use crate::ipc::{Attach, Attached, End, Exit, PROTOCOL, RESIZE_LEN, Resize, Status, Tag, Verdict};
use crate::ipc::{append_frame, attach_flags as flag, mode_bits as mode};
use crate::log;
use tako_core::modes::MouseTracking;

/// Unsent output a client may pile up instead of growing the daemon. Past
/// it a viewer skips ahead to a fresh restore, and a writer holds up the
/// program, as a slow terminal does.
pub const CLIENT_BACKLOG: usize = 4 * 1024 * 1024;

impl Client {
    /// Whether the client gets the live output now.
    pub fn follows_output(&self) -> bool {
        !self.write_closed && !self.closing && !self.lagging
    }

    /// Nothing the client sends counts any more; it is dropped once what is
    /// queued for it has gone out.
    fn retire(&mut self, end: End) {
        if matches!(self.role, Role::Writer | Role::Viewer) {
            append_frame(&mut self.write_buf, Tag::END, &end.encode());
        }
        self.has_pending_output = true;
        self.closing = true;
        self.last_output = matches!(self.role, Role::Writer | Role::Terminal)
            && matches!(end, End::Exited(_) | End::Signaled(_));
        self.role = Role::Request;
    }
}

impl Daemon {
    pub fn handle_status(&mut self, i: usize) {
        let viewers = self.clients.iter().filter(|c| c.role == Role::Viewer);
        let status = Status {
            protocol: PROTOCOL,
            viewers: viewers.count() as u32,
            id: self.id,
            output: self.output.offset(),
            input: self.input.accepted(),
            writer: self.has_terminal_client(),
            exit: self.exit,
        };
        self.send(i, Tag::STATUS, &status.encode());
    }

    /// The protocol 4 writer, when one is attached.
    pub fn writer(&self) -> Option<usize> {
        self.clients.iter().position(|c| c.role == Role::Writer)
    }

    /// Queries are answered here unless a client's terminal does it: always
    /// one reply, whoever watches.
    pub fn answers_queries(&self) -> bool {
        !self.has_terminal_client() || self.writer().is_some_and(|w| self.clients[w].replies_here)
    }

    pub fn handle_attach(&mut self, i: usize, payload: &[u8]) {
        if let Err(refusal) = self.try_attach(i, payload) {
            self.send(i, Tag::ATTACHED, &refusal.encode());
        }
    }

    /// Every check comes before the first change: a refused client leaves
    /// the writer, the size and the program as they were.
    fn try_attach(&mut self, i: usize, payload: &[u8]) -> Result<(), Attached> {
        let req = Attach::decode(payload).ok_or(Verdict::Invalid)?;
        if self.clients[i].role != Role::Request {
            return Err(Verdict::Invalid.into());
        }
        if req.id != [0; 16] && req.id != self.id {
            return Err(Verdict::WrongId.into());
        }
        crate::socket::cap_send_buffer(self.clients[i].fd());
        if req.has(flag::VIEW) {
            log::info(&format!("viewer attached fd={}", self.clients[i].fd()));
            self.clients[i].role = Role::Viewer;
            self.restore(i, None, false);
            return Ok(());
        }
        let size = usable_size(&payload[..RESIZE_LEN]).ok_or(Verdict::Invalid)?;
        let persona = Persona::parse(&req.persona).ok_or(Verdict::Invalid)?;
        // The same client coming back may replace its own old connection,
        // which can look alive for minutes; anybody else's needs a takeover.
        let same_writer = req.has(flag::RESUME) && req.epoch != 0 && req.epoch == self.epoch;
        let own = same_writer && self.writer().is_some();
        if self.has_terminal_client() && !own && !req.has(flag::TAKEOVER) {
            return Err(Verdict::Busy.into());
        }
        let missing = req.modes.map_or(0, |has| self.modes_in_use() & !has);
        if missing != 0 {
            return Err(Attached::without(missing));
        }
        // Still before the first change.
        let Ok(epoch) = self.random.bytes() else {
            log::error("no random numbers for a new writer");
            return Err(Verdict::Invalid.into());
        };
        self.fence_writers();
        self.epoch = u64::from_le_bytes(epoch).max(1);
        let c = &mut self.clients[i];
        c.role = Role::Writer;
        c.replies_here = req.has(flag::REPLIES);
        c.wants_ack = req.has(flag::ACK);
        let fd = c.fd();
        self.leader = Some(fd);
        log::info(&format!("writer attached fd={fd}"));
        self.apply_persona(&persona);
        let resized = self.resize_screen(size);
        self.output.keep_tail();
        let client_answers = !req.has(flag::REPLIES);
        let missed = (req.has(flag::RESUME) && !resized)
            .then(|| self.output.since(req.output, client_answers, same_writer))
            .flatten();
        let full = missed.is_none();
        self.restore(i, missed, same_writer);
        // An unchanged size sends no SIGWINCH; repainting programs need one.
        if full
            && !resized
            && let Some(pgrp) = foreground_pgrp(self.pty_fd)
        {
            // SAFETY: signalling the session's foreground group.
            unsafe { libc::kill(-pgrp, libc::SIGWINCH) };
        }
        Ok(())
    }

    /// The modes that decide what a key, a click or pasted text looks like
    /// to the program. One that has ended reads nothing any more.
    fn modes_in_use(&self) -> u16 {
        if self.exit.is_some() {
            return 0;
        }
        let modes = self.term.modes();
        let mouse = modes.mouse_tracking != MouseTracking::Off;
        let mut bits = 0;
        for (on, bit) in [
            (self.term.kitty_keyboard_flags() != 0, mode::KITTY_KEYBOARD),
            (modes.modify_other_keys != 0, mode::MODIFY_OTHER_KEYS),
            (mouse && modes.mouse_sgr, mode::SGR_MOUSE),
            (modes.bracketed_paste, mode::BRACKETED_PASTE),
        ] {
            if on {
                bits |= bit;
            }
        }
        bits
    }

    /// Ends every attached writer, old protocol or new, together with the
    /// input the PTY has not taken from it.
    fn fence_writers(&mut self) {
        for c in &mut self.clients {
            if matches!(c.role, Role::Writer | Role::Terminal) {
                c.retire(End::Superseded);
            }
        }
        self.leader = None;
        self.input.discard_typed();
    }

    /// Sends `Attached`, the restore bytes and `Ready`. `missed` is the
    /// output a returning client has not seen; without it the whole screen
    /// goes out, for a terminal the client has reset.
    fn restore(&mut self, i: usize, missed: Option<Vec<u8>>, same_writer: bool) {
        // Who types, and how much, is between the writer and the session.
        let writes = self.clients[i].role == Role::Writer;
        let grid = self.term.active_grid();
        let attached = Attached {
            verdict: Verdict::Accepted,
            delta: missed.is_some(),
            same_writer,
            rows: grid.rows() as u16,
            cols: grid.cols() as u16,
            epoch: if writes { self.epoch } else { 0 },
            input: if writes { self.input.accepted() } else { 0 },
        };
        self.send(i, Tag::ATTACHED, &attached.encode());
        let data = match missed {
            Some(data) => data,
            // The client a session was started for has the session's modes,
            // and what it gets may go to a file.
            None if writes && !self.has_had_client && !self.has_pty_output => Vec::new(),
            None => self.opening(),
        };
        self.send_output(i, &data);
        let offset = self.output.offset();
        self.send(i, Tag::READY, &offset.to_le_bytes());
        if writes {
            self.output.mark_shown();
            self.has_had_client = true;
        }
        // The restore itself is not a backlog, however long the history is.
        self.clients[i].backlog_limit = self.clients[i].write_buf.len() + CLIENT_BACKLOG;
        if let Some(exit) = self.exit {
            self.leader = None;
            self.clients[i].retire(end_of(exit));
        }
    }

    /// Gives the PTY and the screen a new size; returns whether it changed.
    pub fn resize_screen(&mut self, size: Resize) -> bool {
        let grid = self.term.active_grid();
        let (cols, rows) = (size.cols as usize, size.rows as usize);
        let changed = (grid.cols(), grid.rows()) != (cols, rows);
        self.term.resize(cols, rows);
        self.term
            .set_pixel_size(u32::from(size.xpixel), u32::from(size.ypixel));
        if self.pty_fd >= 0 {
            set_winsize(self.pty_fd, size);
        }
        if changed {
            self.output.cut();
            for i in 0..self.clients.len() {
                let c = &mut self.clients[i];
                if c.role != Role::Viewer || !c.follows_output() {
                    continue;
                }
                if c.write_buf.is_empty() {
                    self.restore(i, None, false);
                } else {
                    // One restore once it has read this, not one per size.
                    c.lagging = true;
                }
            }
        }
        changed
    }

    pub fn handle_persona(&mut self, i: usize, payload: &[u8]) {
        if self.clients[i].role != Role::Writer {
            return;
        }
        match Persona::parse(payload) {
            Some(persona) => self.apply_persona(&persona),
            None => log::warn("ignoring a malformed terminal description"),
        }
    }

    fn apply_persona(&mut self, persona: &Persona) {
        persona.apply(&mut self.term);
        // A program that asked to hear about the colour scheme does.
        let report = self.term.take_output();
        if self.answers_queries() {
            self.queue_pty_input(&report, Source::Session);
        }
    }

    /// Input of a protocol 4 writer: never dropped. A client that ignores
    /// the window loses its connection instead of a part of its text.
    pub fn handle_writer_input(&mut self, i: usize, payload: &[u8]) {
        if self.exit.is_some() {
            return;
        }
        if self.input.writer_len() + payload.len() > PTY_WRITE_BUF_MAX {
            self.leader = None;
            self.clients[i].retire(End::InputOverflow);
            return;
        }
        self.input.push(payload, Source::Writer);
    }

    pub fn report_accepted_input(&mut self) {
        let accepted = self.input.accepted();
        if accepted == self.acknowledged {
            return;
        }
        self.acknowledged = accepted;
        if let Some(w) = self.writer().filter(|&w| self.clients[w].wants_ack) {
            self.send(w, Tag::INPUT_ACK, &accepted.to_le_bytes());
        }
    }

    /// Whether the program has to wait for the writer to read. A writer that
    /// is gone for good leaves by its lease or by a takeover.
    pub fn output_held(&self) -> bool {
        self.writer().is_some_and(|w| {
            let c = &self.clients[w];
            !c.write_closed && c.write_buf.len() > c.backlog_limit
        })
    }

    /// A viewer too far behind stops getting output until its queue is
    /// empty, and then starts over from the current screen.
    pub fn pace_viewers(&mut self) {
        for i in 0..self.clients.len() {
            let c = &mut self.clients[i];
            // The room a restore was given goes away as the client reads it.
            c.backlog_limit = c.backlog_limit.min(c.write_buf.len() + CLIENT_BACKLOG);
            if c.role != Role::Viewer || c.closing || c.write_closed {
                continue;
            }
            if c.lagging && c.write_buf.is_empty() {
                c.lagging = false;
                self.restore(i, None, false);
            } else if c.write_buf.len() > c.backlog_limit {
                c.lagging = true;
            }
        }
    }

    /// Ends every attached client's stream; protocol 4 ones hear why.
    pub fn retire_streams(&mut self, end: End) {
        for i in 0..self.clients.len() {
            // A viewer that fell behind still ends on the last screen.
            if self.clients[i].role == Role::Viewer && self.clients[i].lagging {
                self.clients[i].lagging = false;
                self.restore(i, None, false);
            }
            let c = &mut self.clients[i];
            if c.role != Role::Request {
                c.retire(end);
            }
        }
    }
}

pub fn end_of(exit: Exit) -> End {
    match exit {
        Exit::Code(code) => End::Exited(code),
        Exit::Signal(signal) => End::Signaled(signal),
    }
}
