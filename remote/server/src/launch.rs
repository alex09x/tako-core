// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

//! A private rendezvous keeps the program behind the PTY Init handshake.
//! Only the wrapper waits here. The real command inherits the terminal,
//! receives its original argv directly and survives client disconnection.
use super::{
    runtime,
    wire::{Result, error},
};
use std::io::{Read, Write};
use std::os::unix::{
    net::{UnixListener, UnixStream},
    process::ExitStatusExt,
};
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

pub struct Gate {
    path: PathBuf,
    listener: UnixListener,
}

impl Drop for Gate {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

impl Gate {
    pub fn new() -> Result<Self> {
        static ID: AtomicU64 = AtomicU64::new(0);
        let id = ID.fetch_add(1, Ordering::Relaxed);
        let path = runtime::directory()?.join(format!("run-{}-{id}", std::process::id()));
        let listener = UnixListener::bind(&path).map_err(error)?;
        Ok(Self { path, listener })
    }

    pub fn wrap(&self, cmd: &mut Command) -> Result<()> {
        cmd.arg(std::env::current_exe().map_err(error)?)
            .arg("__remote_child")
            .arg(&self.path);
        Ok(())
    }

    pub fn accept(&self) -> Result<UnixStream> {
        self.listener.set_nonblocking(true).map_err(error)?;
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            match self.listener.accept() {
                Ok((s, _)) => {
                    s.set_nonblocking(false).map_err(error)?;
                    s.set_read_timeout(Some(Duration::from_secs(2)))
                        .map_err(error)?;
                    return Ok(s);
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < until => {
                    std::thread::sleep(Duration::from_millis(2))
                }
                Err(e) => return Err(format!("program did not reach its start gate: {e}")),
            }
        }
    }
}

pub fn child(path: &str, argv: &[String]) -> Result<u8> {
    let program = argv.first().ok_or("missing program")?;
    // A pipe has no terminal driver of its own. Disable PTY echo before
    // the start handshake so even the first byte and VEOF stay silent.
    if std::env::var_os("TAKO_PIPE_INPUT").is_some() {
        unsafe {
            let mut mode = std::mem::zeroed();
            if libc::tcgetattr(0, &mut mode) != 0 {
                return Err(error(std::io::Error::last_os_error()));
            }
            mode.c_lflag &= !(libc::ECHO | libc::ECHONL);
            if libc::tcsetattr(0, libc::TCSANOW, &mode) != 0 {
                return Err(error(std::io::Error::last_os_error()));
            }
        }
    }
    let mut gate = UnixStream::connect(path).map_err(error)?;
    gate.set_read_timeout(Some(Duration::from_secs(15)))
        .map_err(error)?;
    let mut start = [0];
    gate.read_exact(&mut start).map_err(error)?;
    if start != [1] {
        return Err("launch cancelled".into());
    }
    let code = match Command::new(program)
        .env_remove("TAKO_PIPE_INPUT")
        .args(&argv[1..])
        .status()
    {
        Ok(s) => s.code().unwrap_or_else(|| 128 + s.signal().unwrap_or(0)) as u8,
        Err(e) => {
            eprintln!("tako: {program}: {e}");
            if e.kind() == std::io::ErrorKind::NotFound {
                127
            } else {
                126
            }
        }
    };
    // The broker may already be gone after detach. Exit either way.
    let _ = gate.write_all(&[code]);
    Ok(code)
}
