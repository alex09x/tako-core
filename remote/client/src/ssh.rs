// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

//! The SSH process that carries a connection to another host.
use super::wire::Result;
use std::ffi::{OsStr, OsString};
use std::process::Command;

pub fn host_ok(host: &str) -> bool {
    !host.is_empty()
        && !host.starts_with('-')
        && host.len() <= 256
        && host
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"@_-.:".contains(&c))
}

/// Never one that the user's PATH finds. The tests put a stand-in here, which
/// no release looks for.
fn program() -> OsString {
    #[cfg(debug_assertions)]
    if let Some(program) = std::env::var_os("TAKO_TEST_SSH") {
        return program;
    }
    "/usr/bin/ssh".into()
}

pub fn ssh(host: &str) -> Result<Command> {
    command(host, true)
}

/// One that never `asks` fails where it would need the user.
pub(crate) fn command(host: &str, asks: bool) -> Result<Command> {
    if !host_ok(host) {
        return Err("expected an SSH host or user@host".into());
    }
    let mut ssh = Command::new(program());
    if let Some(port) = std::env::var_os("TAKO_REMOTE_PORT") {
        let port = port
            .to_str()
            .and_then(|s| s.parse::<u16>().ok())
            .filter(|p| *p != 0)
            .ok_or("invalid SSH port")?;
        ssh.arg("-p").arg(port.to_string());
    }
    if !asks || std::env::var_os("TAKO_REMOTE_BATCH").is_some() {
        ssh.args(["-o", "BatchMode=yes"]);
    }
    let shared = std::env::var_os("TAKO_REMOTE_SHARE").as_deref() == Some(OsStr::new("1"));
    if shared {
        // %C covers resolved user, host and port. Keep distinct SSH aliases
        // separate even if they currently resolve to the same endpoint.
        use sha2::{Digest, Sha256};
        let alias = format!("{:x}", Sha256::digest(host.as_bytes()));
        let root = format!("/tmp/tako-ssh-{}", unsafe { libc::geteuid() });
        tako_protocol::local::private_dir(std::path::Path::new(&root))?;
        let path = format!("ControlPath={root}/{}-%C", &alias[..16]);
        ssh.args([
            "-o",
            "ControlMaster=auto",
            "-o",
            "ControlPersist=30",
            "-o",
            &path,
        ]);
    }
    // As long as a shared connection is not given up, all new clients end up in
    // it, also those that come back because it is dead.
    let alive = match shared {
        true => ["ServerAliveInterval=5", "ServerAliveCountMax=2"],
        false => ["ServerAliveInterval=15", "ServerAliveCountMax=3"],
    };
    ssh.args([
        "-T",
        "-a",
        "-o",
        "ClearAllForwardings=yes",
        "-o",
        "ConnectTimeout=10",
        "-o",
        alive[0],
        "-o",
        alive[1],
        "--",
        host,
    ]);
    Ok(ssh)
}
