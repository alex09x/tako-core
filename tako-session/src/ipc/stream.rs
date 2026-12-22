/*
 * tako-session — session runtime for Tako
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako-core
 * SPDX-License-Identifier: MIT
 */

//! Protocol 4 payloads: what a session is (`Status`), a resumable or
//! read-only attach (`Attach`, `Attached`, `Ready`) and why a stream ended
//! (`End`). All integers are little-endian. A reader accepts a longer
//! payload than it knows and ignores the rest, so fields can be appended.

use super::payload::{RESIZE_LEN, Resize};

/// The protocol a daemon reports in `Status`.
pub const PROTOCOL: u32 = 4;
pub const STATUS_LEN: usize = 56;
/// The fixed part of `Attach`; the terminal description follows it.
pub const ATTACH_LEN: usize = 48;
pub const ATTACHED_LEN: usize = 24;
pub const END_LEN: usize = 8;

/// 128 random bits, made when the daemon starts its program and never
/// written anywhere else: the same value means the same PTY.
pub type SessionId = [u8; 16];

fn u32_at(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]])
}

fn u64_at(b: &[u8], i: usize) -> u64 {
    let mut v = [0; 8];
    v.copy_from_slice(&b[i..i + 8]);
    u64::from_le_bytes(v)
}

fn id_at(b: &[u8], i: usize) -> SessionId {
    let mut v = [0; 16];
    v.copy_from_slice(&b[i..i + 16]);
    v
}

/// How the session's program ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Exit {
    Code(i32),
    Signal(i32),
}

/// What a session is right now. Protocol, viewers, id, output and input
/// offsets, whether a writer is attached, and the exit status. The epoch is
/// not here (its bytes are zero): only the writer itself may know it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Status {
    pub protocol: u32,
    pub viewers: u32,
    pub id: SessionId,
    pub output: u64,
    pub input: u64,
    pub writer: bool,
    pub exit: Option<Exit>,
}

impl Status {
    pub fn encode(&self) -> [u8; STATUS_LEN] {
        let mut out = [0; STATUS_LEN];
        out[..4].copy_from_slice(&self.protocol.to_le_bytes());
        out[4..8].copy_from_slice(&self.viewers.to_le_bytes());
        out[8..24].copy_from_slice(&self.id);
        out[32..40].copy_from_slice(&self.output.to_le_bytes());
        out[40..48].copy_from_slice(&self.input.to_le_bytes());
        out[48] = u8::from(self.writer);
        let (kind, value) = match self.exit {
            None => (0, 0),
            Some(Exit::Code(v)) => (1, v),
            Some(Exit::Signal(v)) => (2, v),
        };
        out[49] = kind;
        out[52..56].copy_from_slice(&value.to_le_bytes());
        out
    }

    pub fn decode(b: &[u8]) -> Option<Status> {
        if b.len() < STATUS_LEN {
            return None;
        }
        let value = u32_at(b, 52) as i32;
        Some(Status {
            protocol: u32_at(b, 0),
            viewers: u32_at(b, 4),
            id: id_at(b, 8),
            output: u64_at(b, 32),
            input: u64_at(b, 40),
            writer: b[48] != 0,
            exit: match b[49] {
                1 => Some(Exit::Code(value)),
                2 => Some(Exit::Signal(value)),
                _ => None,
            },
        })
    }
}

/// `Attach` flag bits.
pub mod attach_flags {
    /// Watch only: no input, no size, no replies, never the leader.
    pub const VIEW: u8 = 1;
    /// The daemon answers terminal queries; the client's emulator must not.
    pub const REPLIES: u8 = 2;
    /// Replace whoever writes now.
    pub const TAKEOVER: u8 = 4;
    /// `epoch` and `output` say where this client's last connection stopped.
    pub const RESUME: u8 = 8;
    /// Report the input bytes the PTY accepted.
    pub const ACK: u8 = 16;
}

/// Terminal modes a program can depend on, as bits of `Attach::modes`.
pub mod mode_bits {
    pub const KITTY_KEYBOARD: u16 = 1;
    pub const MODIFY_OTHER_KEYS: u16 = 2;
    pub const SGR_MOUSE: u16 = 4;
    pub const BRACKETED_PASTE: u16 = 8;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attach {
    pub size: Resize,
    pub flags: u8,
    /// The session the client means; all zero when it does not say.
    pub id: SessionId,
    pub epoch: u64,
    pub output: u64,
    /// The modes the client's terminal has. A client that does not say is
    /// let in whatever the program uses.
    pub modes: Option<u16>,
    /// The client's terminal, as `key=value` lines (see `daemon::persona`).
    pub persona: Vec<u8>,
}

impl Attach {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = vec![0; ATTACH_LEN];
        out[..RESIZE_LEN].copy_from_slice(&self.size.encode());
        out[8] = self.flags;
        if let Some(modes) = self.modes {
            out[9] = 1;
            out[10..12].copy_from_slice(&modes.to_le_bytes());
        }
        out[16..32].copy_from_slice(&self.id);
        out[32..40].copy_from_slice(&self.epoch.to_le_bytes());
        out[40..48].copy_from_slice(&self.output.to_le_bytes());
        out.extend_from_slice(&self.persona);
        out
    }

    pub fn decode(b: &[u8]) -> Option<Attach> {
        if b.len() < ATTACH_LEN {
            return None;
        }
        Some(Attach {
            size: Resize::decode(&b[..RESIZE_LEN])?,
            flags: b[8],
            id: id_at(b, 16),
            epoch: u64_at(b, 32),
            output: u64_at(b, 40),
            modes: (b[9] != 0).then(|| u16::from_le_bytes([b[10], b[11]])),
            persona: b[ATTACH_LEN..].to_vec(),
        })
    }

    pub fn has(&self, flag: u8) -> bool {
        self.flags & flag != 0
    }
}

impl From<Verdict> for Attached {
    fn from(verdict: Verdict) -> Attached {
        Attached::refused(verdict)
    }
}

/// The daemon's verdict on an `Attach`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Accepted,
    /// Another session has this name now.
    WrongId,
    /// Someone else writes, and the request did not ask to replace them.
    Busy,
    Invalid,
    /// The program uses modes the client's terminal does not have.
    Modes,
}

impl Verdict {
    fn byte(self) -> u8 {
        self as u8
    }

    fn from_byte(b: u8) -> Verdict {
        match b {
            0 => Verdict::Accepted,
            1 => Verdict::WrongId,
            2 => Verdict::Busy,
            4 => Verdict::Modes,
            _ => Verdict::Invalid,
        }
    }
}

/// Precedes the restore bytes. A viewer gets it again, with a full restore,
/// when the size changed or it fell too far behind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Attached {
    pub verdict: Verdict,
    /// The restore is only what the client missed: it keeps its screen.
    pub delta: bool,
    /// Nobody else wrote since the epoch the client named.
    pub same_writer: bool,
    pub rows: u16,
    pub cols: u16,
    pub epoch: u64,
    /// Input bytes the PTY has accepted so far. With `Verdict::Modes` the
    /// bits of the missing modes.
    pub input: u64,
}

impl Attached {
    pub fn refused(verdict: Verdict) -> Attached {
        Attached {
            verdict,
            delta: false,
            same_writer: false,
            rows: 0,
            cols: 0,
            epoch: 0,
            input: 0,
        }
    }

    pub fn without(missing: u16) -> Attached {
        Attached {
            input: u64::from(missing),
            ..Attached::refused(Verdict::Modes)
        }
    }

    pub fn encode(&self) -> [u8; ATTACHED_LEN] {
        let mut out = [0; ATTACHED_LEN];
        out[0] = self.verdict.byte();
        out[1] = u8::from(self.delta);
        out[2] = u8::from(self.same_writer);
        out[4..6].copy_from_slice(&self.rows.to_le_bytes());
        out[6..8].copy_from_slice(&self.cols.to_le_bytes());
        out[8..16].copy_from_slice(&self.epoch.to_le_bytes());
        out[16..24].copy_from_slice(&self.input.to_le_bytes());
        out
    }

    pub fn decode(b: &[u8]) -> Option<Attached> {
        if b.len() < ATTACHED_LEN {
            return None;
        }
        Some(Attached {
            verdict: Verdict::from_byte(b[0]),
            delta: b[1] != 0,
            same_writer: b[2] != 0,
            rows: u16::from_le_bytes([b[4], b[5]]),
            cols: u16::from_le_bytes([b[6], b[7]]),
            epoch: u64_at(b, 8),
            input: u64_at(b, 16),
        })
    }
}

/// Why the daemon ends a protocol 4 stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    Unknown,
    Exited(i32),
    Signaled(i32),
    /// Somebody asked for the session to end.
    Closed,
    /// Another writer took over.
    Superseded,
    Detached,
    /// The daemon itself was told to stop.
    Interrupted,
    /// More unaccepted input than the window allows.
    InputOverflow,
}

impl End {
    pub fn encode(self) -> [u8; END_LEN] {
        let (reason, value) = match self {
            End::Unknown => (0, 0),
            End::Exited(v) => (1, v),
            End::Signaled(v) => (2, v),
            End::Closed => (3, 0),
            End::Superseded => (4, 0),
            End::Detached => (5, 0),
            End::Interrupted => (6, 0),
            End::InputOverflow => (7, 0),
        };
        let mut out = [0; END_LEN];
        out[0] = reason;
        out[4..8].copy_from_slice(&i32::to_le_bytes(value));
        out
    }

    pub fn decode(b: &[u8]) -> Option<End> {
        if b.len() < END_LEN {
            return None;
        }
        let value = u32_at(b, 4) as i32;
        Some(match b[0] {
            1 => End::Exited(value),
            2 => End::Signaled(value),
            3 => End::Closed,
            4 => End::Superseded,
            5 => End::Detached,
            6 => End::Interrupted,
            7 => End::InputOverflow,
            _ => End::Unknown,
        })
    }
}

/// The payload of `Ready` and `InputAck`: one offset.
pub fn decode_offset(b: &[u8]) -> Option<u64> {
    (b.len() >= 8).then(|| u64_at(b, 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_round_trip_and_tolerate_appended_fields() {
        let status = Status {
            protocol: PROTOCOL,
            viewers: 2,
            id: *b"0123456789abcdef",
            output: 1 << 40,
            input: 9,
            writer: true,
            exit: Some(Exit::Signal(15)),
        };
        let mut bytes = status.encode().to_vec();
        assert_eq!(Status::decode(&bytes[..STATUS_LEN - 1]), None);
        bytes.push(1);
        assert_eq!(Status::decode(&bytes), Some(status));

        let attach = Attach {
            size: Resize {
                rows: 24,
                cols: 80,
                xpixel: 0,
                ypixel: 0,
            },
            flags: attach_flags::RESUME | attach_flags::ACK,
            id: [3; 16],
            epoch: 5,
            output: 6,
            modes: Some(mode_bits::SGR_MOUSE),
            persona: b"fg=ffffff\n".to_vec(),
        };
        assert_eq!(Attach::decode(&attach.encode()), Some(attach.clone()));
        assert!(attach.has(attach_flags::ACK) && !attach.has(attach_flags::VIEW));
        assert_eq!(Attach::decode(&attach.encode()[..ATTACH_LEN - 1]), None);

        let attached = Attached {
            verdict: Verdict::Accepted,
            delta: true,
            same_writer: true,
            rows: 24,
            cols: 80,
            epoch: 6,
            input: 11,
        };
        assert_eq!(Attached::decode(&attached.encode()), Some(attached));
        for verdict in [
            Verdict::WrongId,
            Verdict::Busy,
            Verdict::Invalid,
            Verdict::Modes,
        ] {
            let refused = Attached::refused(verdict);
            assert_eq!(Attached::decode(&refused.encode()), Some(refused));
        }
    }

    #[test]
    fn end_reasons_round_trip_and_new_ones_read_as_unknown() {
        for end in [
            End::Exited(37),
            End::Signaled(9),
            End::Closed,
            End::Superseded,
            End::Detached,
            End::Interrupted,
            End::InputOverflow,
        ] {
            assert_eq!(End::decode(&end.encode()), Some(end));
        }
        assert_eq!(End::decode(&[200, 0, 0, 0, 0, 0, 0, 0]), Some(End::Unknown));
        assert_eq!(End::decode(&[1]), None);
    }
}
