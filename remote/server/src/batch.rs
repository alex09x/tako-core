// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

//! Coalesce adjacent PTY output before it acquires the 12-byte TRP header.
//! Each stream owns its buffer. A partial runtime frame must never block
//! delivery of an earlier complete frame.
use super::{
    attach::{Negotiated, notification},
    protocol4 as p4, runtime,
    wire::{Frame, OUTPUT, RESIZE},
};
use std::{
    io::{self, BufReader, Read},
    os::{fd::AsRawFd, unix::net::UnixStream},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::SyncSender,
    },
    time::{Duration, Instant},
};

const MAX: usize = 32 * 1024;
const WINDOW: Duration = Duration::from_micros(500);
const IDLE: Duration = Duration::from_millis(2);

struct Batch<'a> {
    stream: u32,
    tx: &'a SyncSender<Frame>,
    data: Vec<u8>,
    since: Instant,
    last: Option<Instant>,
}

impl Batch<'_> {
    fn send(&self, kind: u8, data: Vec<u8>) -> io::Result<()> {
        self.tx
            .send(Frame {
                stream: self.stream,
                kind,
                data,
            })
            .map_err(|_| io::ErrorKind::BrokenPipe.into())
    }

    /// A notification at its exact place in the output.
    fn notify(&mut self, method: &str, params: serde_json::Value) -> io::Result<()> {
        self.flush()?;
        self.tx
            .send(notification(self.stream, method, params))
            .map_err(|_| io::ErrorKind::BrokenPipe.into())
    }

    fn flush(&mut self) -> io::Result<()> {
        if self.data.is_empty() {
            return Ok(());
        }
        let data = std::mem::take(&mut self.data);
        self.send(OUTPUT, data)
    }

    fn push(&mut self, data: Vec<u8>, interactive: bool, now: Instant) -> io::Result<()> {
        if data.is_empty() {
            return Ok(());
        }
        let idle = self
            .last
            .replace(now)
            .is_none_or(|last| now.duration_since(last) >= IDLE);
        if now.duration_since(self.since) >= WINDOW {
            self.flush()?;
        }
        if self.data.is_empty() && data.len() <= MAX && (idle || interactive || data.len() == MAX) {
            return self.send(OUTPUT, data);
        }
        let mut bytes = data.as_slice();
        while !bytes.is_empty() {
            if self.data.is_empty() {
                self.since = now;
            }
            let take = bytes.len().min(MAX - self.data.len());
            self.data.extend_from_slice(&bytes[..take]);
            bytes = &bytes[take..];
            if self.data.len() == MAX {
                self.flush()?;
            }
        }
        if interactive || idle {
            self.flush()?;
        }
        Ok(())
    }
}

struct TimedRead<'a, 'b> {
    socket: UnixStream,
    batch: &'a mut Batch<'b>,
}

impl Read for TimedRead<'_, '_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        while !self.batch.data.is_empty() {
            let left = WINDOW.saturating_sub(self.batch.since.elapsed());
            if left.is_zero() {
                self.batch.flush()?;
                break;
            }
            let fd = self.socket.as_raw_fd();
            if fd < 0 || fd as usize >= libc::FD_SETSIZE {
                self.batch.flush()?;
                break;
            }
            let mut tv = libc::timeval {
                tv_sec: 0,
                tv_usec: left.as_micros() as _,
            };
            // SAFETY: the owned socket remains open and fd fits fd_set.
            let ready = unsafe {
                let mut set = std::mem::zeroed();
                libc::FD_ZERO(&mut set);
                libc::FD_SET(fd, &mut set);
                libc::select(
                    fd + 1,
                    &mut set,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    &mut tv,
                )
            };
            if ready > 0 {
                break;
            }
            if ready < 0 {
                let err = io::Error::last_os_error();
                if err.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(err);
            }
            self.batch.flush()?;
        }
        self.socket.read(buf)
    }
}

/// Forwards until the session ends the stream or somebody closes it. The
/// result is the session's own reason, which only protocol 4 gives.
pub fn forward(
    socket: UnixStream,
    stream: u32,
    interactive: &AtomicBool,
    tx: &SyncSender<Frame>,
    negotiated: Option<&Negotiated>,
) -> Option<serde_json::Value> {
    let mut end = None;
    let mut batch = Batch {
        stream,
        tx,
        data: Vec::new(),
        last: None,
        since: Instant::now(),
    };
    let mut input = BufReader::with_capacity(
        MAX,
        TimedRead {
            socket,
            batch: &mut batch,
        },
    );
    while let Ok((kind, data)) = runtime::read(&mut input) {
        let b = &mut input.get_mut().batch;
        let result = match kind {
            1 => b.push(
                data,
                interactive.swap(false, Ordering::AcqRel),
                Instant::now(),
            ),
            2 => b.flush().and_then(|_| b.send(RESIZE, Vec::new())),
            // Only a viewer gets this again: its screen starts over.
            p4::ATTACHED => match p4::verdict(&data, true) {
                Ok(p4::Verdict::Accepted(details)) => b.notify("session.restore", details),
                _ => b.flush(),
            },
            p4::READY => {
                if let Some(n) = negotiated {
                    n.ready.store(true, Ordering::Release);
                }
                b.notify("session.ready", p4::offset(&data))
            }
            p4::INPUT_ACK => b.notify("session.accepted", p4::offset(&data)),
            p4::END => {
                end = Some(p4::end(&data));
                b.flush()
            }
            _ => b.flush(),
        };
        if result.is_err() {
            return end;
        }
    }
    let _ = batch.flush();
    end
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::Write, sync::mpsc::sync_channel};

    #[test]
    fn bounded_burst_and_immediate_echo() {
        let (tx, rx) = sync_channel(16);
        let t = Instant::now();
        let mut b = Batch {
            stream: 7,
            tx: &tx,
            data: vec![],
            since: t,
            last: None,
        };
        b.push(vec![1], false, t).unwrap();
        assert_eq!(rx.try_recv().unwrap().data, [1]);
        for _ in 0..128 {
            b.push(vec![2], false, t).unwrap();
        }
        assert!(rx.try_recv().is_err());
        b.push(vec![3], true, t).unwrap();
        let f = rx.try_recv().unwrap();
        assert_eq!(f.stream, 7);
        assert_eq!(&f.data[..128], &[2; 128]);
        assert_eq!(f.data[128], 3);
        b.push(vec![4; MAX + 5], false, t).unwrap();
        assert_eq!(rx.try_recv().unwrap().data.len(), MAX);
        b.push(vec![5], false, t + WINDOW).unwrap();
        assert_eq!(rx.try_recv().unwrap().data, [4; 5]);
        b.push(vec![6], false, t + IDLE * 2).unwrap();
        assert_eq!(rx.try_recv().unwrap().data, [5]);
        assert_eq!(rx.try_recv().unwrap().data, [6]);
    }

    #[test]
    fn partial_header_does_not_strand_prior_output() {
        let (tx, rx) = sync_channel(16);
        let (a, mut b) = UnixStream::pair().unwrap();
        let task = std::thread::spawn(move || forward(a, 1, &AtomicBool::new(false), &tx, None));
        runtime::write(&mut b, 1, b"a").unwrap();
        runtime::write(&mut b, 1, b"b").unwrap();
        b.write_all(&[1, 1]).unwrap();
        for expected in *b"ab" {
            assert_eq!(
                rx.recv_timeout(Duration::from_secs(1)).unwrap().data,
                [expected]
            );
        }
        drop(b);
        task.join().unwrap();
    }
}
