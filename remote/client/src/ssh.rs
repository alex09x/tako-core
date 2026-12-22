// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

//! The SSH process that carries a connection to another host.
use super::wire::Result;
use std::process::Command;

pub fn host_ok(host: &str) -> bool {
    !host.is_empty()
        && !host.starts_with('-')
        && host.len() <= 256
        && host
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"@_-.:".contains(&c))
}

pub fn ssh(host: &str) -> Result<Command> {
    if !host_ok(host) {
        return Err("expected an SSH host or user@host".into());
    }
    let mut ssh = Command::new("/usr/bin/ssh");
    if let Some(port) = std::env::var_os("TAKO_REMOTE_PORT") {
        let port = port
            .to_str()
            .and_then(|s| s.parse::<u16>().ok())
            .filter(|p| *p != 0)
            .ok_or("invalid SSH port")?;
        ssh.arg("-p").arg(port.to_string());
    }
    if std::env::var_os("TAKO_REMOTE_BATCH").is_some() {
        ssh.args(["-o", "BatchMode=yes"]);
    }
    if std::env::var_os("TAKO_REMOTE_SHARE").as_deref() == Some(std::ffi::OsStr::new("1")) {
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
    ssh.args([
        "-T",
        "-a",
        "-o",
        "ClearAllForwardings=yes",
        "-o",
        "ConnectTimeout=10",
        "-o",
        "ServerAliveInterval=15",
        "-o",
        "ServerAliveCountMax=3",
        "--",
        host,
    ]);
    Ok(ssh)
}
