// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

use super::wire::{Result, error, local as rt};
use std::{
    io,
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

static HOST: std::sync::OnceLock<()> = std::sync::OnceLock::new();

/// For the standalone broker binary only, including when installed as "tako".
pub fn register_embedded_server() {
    let _ = HOST.set(());
}

pub fn executable() -> Result<PathBuf> {
    let exe = std::env::current_exe().map_err(error)?;
    if HOST.get().is_some() {
        return Ok(exe);
    }
    beside(&exe).ok_or("install tako-server beside the client".into())
}

/// The server that came with this client. macOS gives the path by which the
/// client was started, which can be a link in a directory of its own.
fn beside(client: &Path) -> Option<PathBuf> {
    let real = client.canonicalize().ok();
    [real.as_deref(), Some(client)]
        .into_iter()
        .flatten()
        .filter_map(Path::parent)
        .flat_map(|dir| [dir.join("tako-server"), dir.join("../Helpers/tako-server")])
        .find(|server| server.is_file())
}

pub fn connect(start: bool) -> Result<UnixStream> {
    let path = rt::directory()?.join("broker.sock");
    if let Ok(s) = UnixStream::connect(&path) {
        return Ok(s);
    }
    if !start {
        return Err("broker not running".into());
    }
    let mut cmd = Command::new(executable()?);
    cmd.current_dir(std::env::var_os("HOME").ok_or("HOME is required")?);
    for (key, _) in std::env::vars_os() {
        let name = key.to_string_lossy();
        if name.starts_with("TAKO_") && name != "TAKO_SERVER_DIR" || name.starts_with("ZMX_") {
            cmd.env_remove(key);
        }
    }
    cmd.args(["server", "serve"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    use std::os::unix::process::CommandExt;
    unsafe {
        cmd.pre_exec(|| {
            if libc::setsid() == -1 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut broker = cmd.spawn().map_err(error)?;
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        thread::sleep(Duration::from_millis(20));
        // It also ends if there is another broker, which answers then.
        let has_ended = broker.try_wait().map_err(error)?.is_some();
        if let Ok(s) = UnixStream::connect(&path) {
            return Ok(s);
        }
        if has_ended || Instant::now() >= until {
            return Err("broker startup failed".into());
        }
    }
}

#[cfg(test)]
#[path = "local_tests.rs"]
mod tests;
