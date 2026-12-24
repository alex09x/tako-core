// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

//! Ending sessions, never by name alone.
use super::fail::{Failure, Result, error};
use super::protocol4 as p4;
use super::runtime::{LABEL, answer, directory, not_ours, read_info, socket, verified, write};
use serde_json::{Value, json};
use std::fs;
use std::io::Read;
use std::os::unix::fs::FileTypeExt;
use std::os::unix::net::UnixStream;

/// Ends the session with this id, whatever its name leads to by now.
pub fn close_verified(name: &str, id: &p4::SessionId) -> Result<()> {
    let mut s = verified(name, id)?;
    write(&mut s, 22, LABEL).map_err(Failure::effects_unknown)?;
    match answer(&mut s).map_err(Failure::effects_unknown)? {
        (24, status) if status == [0] => Ok(()),
        _ => Err(not_ours()),
    }
}

/// Hold each verified connection through close, even if a name is reused.
pub fn close_all(sessions: &Value) -> Result<Value> {
    let rows = sessions.as_array().ok_or("expected session identities")?;
    let changed = "Session list changed. Review the current sessions and try again.";
    let mut remaining = std::collections::HashSet::new();
    // Discovery can omit unresponsive runtimes. For a destructive request
    // require every listening socket, including ones that fail to answer.
    for file in fs::read_dir(directory()?.join("s")).map_err(error)? {
        let file = file.map_err(error)?;
        if !file.file_type().map_err(error)?.is_socket() {
            continue;
        }
        let name = file.file_name().into_string().map_err(|_| changed)?;
        match UnixStream::connect(file.path()) {
            Ok(_) => remaining.insert(name),
            Err(e) if e.kind() == std::io::ErrorKind::ConnectionRefused => continue,
            Err(e) => return Err(error(e)),
        };
    }
    if rows.is_empty() || rows.len() != remaining.len() {
        return Err(changed.into());
    }
    let mut handles = Vec::new();
    for row in rows {
        let name = row["name"].as_str().ok_or(changed)?;
        if !remaining.remove(name) {
            return Err(changed.into());
        }
        let mut stream = socket(name)?;
        let actual = read_info(&mut stream, name)?;
        if row["pid"] != actual["pid"] || row["created"] != actual["created"] {
            return Err(changed.into());
        }
        handles.push(stream);
    }
    for (count, stream) in handles.iter_mut().enumerate() {
        if !matches!(write(stream, 22, LABEL).and_then(|_| answer(stream)),
            Ok((24, status)) if status == [0])
        {
            let message =
                format!("Close interrupted after {count} acknowledgements. Refresh sessions.");
            return Err(Failure::from(message).effects_unknown());
        }
    }
    // A matching acknowledgement precedes runtime shutdown. Wait for EOF
    // on the verified connections, never reopen a possibly reused name.
    for stream in &mut handles {
        confirm_exit(stream).map_err(Failure::effects_unknown)?;
    }
    Ok(json!({"closed":rows.len()}))
}

pub fn confirm_exit(stream: &mut UnixStream) -> Result<()> {
    // socket() set the read deadline before the runtime disconnected.
    match stream.read(&mut [0]) {
        Ok(0) => Ok(()),
        _ => Err("Could not confirm session exit. Refresh sessions.".into()),
    }
}
