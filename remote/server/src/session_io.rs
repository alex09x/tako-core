// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

//! Frames to and from a session's daemon.
use super::fail::{Failure, Result, error, invalid};
use super::runtime::directory;
use super::wire::valid_name;
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::time::Duration;

pub fn socket(name: &str) -> Result<UnixStream> {
    if !valid_name(name) {
        return Err(invalid("invalid session name"));
    }
    let p = directory()?.join("s").join(name);
    let stream = UnixStream::connect(p).map_err(|e| {
        use std::io::ErrorKind::{ConnectionRefused, NotFound};
        let code = match e.kind() {
            NotFound | ConnectionRefused => "session_not_found",
            _ => "unavailable",
        };
        Failure::new(code, format!("session {name}: {e}"))
    })?;
    let timeout = Some(Duration::from_secs(5));
    stream.set_read_timeout(timeout).map_err(error)?;
    stream.set_write_timeout(timeout).map_err(error)?;
    cap_send_buffer(&stream);
    Ok(stream)
}

/// A session that stopped reading has to be noticed before much of the
/// input is on its way: some systems default to over 100 MiB.
fn cap_send_buffer(stream: &UnixStream) {
    const MOST: libc::c_int = 1024 * 1024;
    let fd = stream.as_raw_fd();
    let mut size: libc::c_int = 0;
    let mut len = size_of::<libc::c_int>() as libc::socklen_t;
    let (level, name) = (libc::SOL_SOCKET, libc::SO_SNDBUF);
    // SAFETY: size and len are valid for the call.
    let got = unsafe { libc::getsockopt(fd, level, name, (&raw mut size).cast(), &mut len) };
    if got == 0 && size > MOST {
        // Linux doubles the value it is given.
        let size = MOST / 2;
        let len = size_of::<libc::c_int>() as libc::socklen_t;
        // SAFETY: size is valid for its length. A refusal keeps the default.
        unsafe { libc::setsockopt(fd, level, name, (&raw const size).cast(), len) };
    }
}

pub fn put(s: &mut UnixStream, tag: u8, data: &[u8]) -> std::io::Result<()> {
    let mut h = [0; 8];
    h[0] = tag;
    h[1..5].copy_from_slice(&(data.len() as u32).to_le_bytes());
    s.write_all(&h)?;
    s.write_all(data)
}

/// The session is there and says nothing: it is stuck, or just ending.
fn silent(e: std::io::Error) -> Failure {
    Failure::new("unavailable", format!("the session does not answer: {e}"))
}

pub fn write(s: &mut UnixStream, tag: u8, data: &[u8]) -> Result<()> {
    put(s, tag, data).map_err(silent)
}

pub fn read(s: &mut impl Read) -> Result<(u8, Vec<u8>)> {
    let mut h = [0; 8];
    s.read_exact(&mut h).map_err(silent)?;
    let len = u32::from_le_bytes(h[1..5].try_into().unwrap()) as usize;
    if len > 32 * 1024 * 1024 {
        return Err("session frame exceeds 32 MiB".into());
    }
    let mut data = vec![0; len];
    s.read_exact(&mut data).map_err(silent)?;
    Ok((h[0], data))
}

/// The next frame that answers a request. The session shows its output to
/// every connection, so some of it can come before the answer.
pub fn answer(s: &mut UnixStream) -> Result<(u8, Vec<u8>)> {
    loop {
        match read(s)? {
            (1 | 13, _) => continue,
            frame => return Ok(frame),
        }
    }
}

pub fn expect(s: &mut UnixStream, tag: u8) -> Result<Vec<u8>> {
    match answer(s)? {
        (got, payload) if got == tag => Ok(payload),
        (got, _) => Err(error(format!("session answered {got} instead of {tag}"))),
    }
}
