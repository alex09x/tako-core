// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

use super::fail::{Failure, Result, error, invalid};
use super::protocol4 as p4;
use super::wire::valid_name;
use serde_json::{Value, json};
use std::fs::{self, File, OpenOptions};
use std::io::Read;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

const LABEL: &[u8] = b"tako=remote";
pub use super::session_io::{answer, expect, put, read, socket, write};
pub use tako_protocol::local::directory;
pub fn lock(path: &Path) -> Result<File> {
    lock_unless(path, || true)
}

/// Waits while another process has the lock, until `gives_up` says so.
pub fn lock_unless(path: &Path, gives_up: impl Fn() -> bool) -> Result<File> {
    let f = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
        .map_err(error)?;
    while unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        if gives_up() {
            return Err("already in use".into());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    Ok(f)
}

pub fn info(name: &str) -> Result<Value> {
    let mut s = socket(name)?;
    write(&mut s, 14, &[])?;
    let (tag, labels) = answer(&mut s)?;
    if tag != 17 || !labels.split(|b| *b == b' ').any(|v| v == LABEL) {
        return Err(Failure::new(
            "session_not_found",
            "session is not managed by Tako Remote",
        ));
    }
    let mut value = read_info(&mut s, name)?;
    value["signal"] = super::signals::labels(&labels);
    Ok(value)
}

pub fn read_info(s: &mut UnixStream, name: &str) -> Result<Value> {
    let (status, info) = p4::status(s)?;
    let mut value = record(name, &info);
    if let Some(status) = status {
        value["sessionId"] = json!(p4::hex(&status.id));
        value["writer"] = json!(status.writer);
        value["viewers"] = json!(status.viewers);
        value["exit"] = status.exit;
    }
    Ok(value)
}

/// The session's 552-byte Info record as JSON.
pub fn record(name: &str, b: &[u8]) -> Value {
    let n = usize::from(u16::from_le_bytes([b[14], b[15]])).min(256);
    let pid = i32::from_le_bytes(b[8..12].try_into().unwrap());
    let created = u64::from_le_bytes(b[528..536].try_into().unwrap());
    let clients = u64::from_le_bytes(b[0..8].try_into().unwrap());
    json!({"name":name,"pid":pid,"created":created,"clients":clients,
           "cwd":String::from_utf8_lossy(&b[272..272+n])})
}

pub fn list() -> Result<Value> {
    let mut names = Vec::new();
    for file in fs::read_dir(directory()?.join("s"))
        .map_err(error)?
        .flatten()
    {
        if file.file_type().is_ok_and(|t| t.is_socket()) {
            names.push(file.file_name().to_string_lossy().into_owned());
        }
    }
    names.sort();
    Ok(Value::Array(
        names.iter().filter_map(|n| info(n).ok()).collect(),
    ))
}

/// The ids of every session whose daemon listens. Any answer other than a
/// refused connection or an id is an error: the caller acts on absence.
pub fn live_ids() -> Result<std::collections::HashSet<String>> {
    let mut ids = std::collections::HashSet::new();
    for file in fs::read_dir(directory()?.join("s")).map_err(error)? {
        let file = file.map_err(error)?;
        if !file.file_type().map_err(error)?.is_socket() {
            continue;
        }
        let name = file.file_name().to_string_lossy().into_owned();
        match socket(&name) {
            Ok(mut s) => {
                if let Some(status) = p4::status(&mut s)?.0 {
                    ids.insert(p4::hex(&status.id));
                }
            }
            Err(e) if e.code == "session_not_found" => {}
            Err(e) => return Err(e),
        }
    }
    Ok(ids)
}

pub fn executable() -> Result<PathBuf> {
    let exe = std::env::current_exe().map_err(error)?;
    let dir = exe.parent().ok_or("missing executable directory")?;
    [dir.join("tako-session"), dir.join("../Helpers/zmx")]
        .into_iter()
        .find(|p| p.is_file())
        .ok_or("install tako-session beside the CLI".into())
}

/// `{"seconds":N,"screen":BOOL}` as the runtime's `--retain` value.
fn retain(v: &Value) -> Result<Option<String>> {
    if v.is_null() {
        return Ok(None);
    }
    let seconds = v["seconds"]
        .as_u64()
        .filter(|s| (1..=604_800).contains(s))
        .ok_or_else(|| invalid("retain.seconds is 1 to 604800"))?;
    let screen = if v["screen"] == true { ",screen" } else { "" };
    Ok(Some(format!("{seconds}{screen}")))
}

pub fn create(name: &str, params: &Value) -> Result<Value> {
    create_inner(name, params, None)
}

// Protocol 3 deliberately leaves the socket pathname on exit. Only the
// broker creates sessions in this private directory, under the name lock.
fn reclaim_refused_socket(name: &str) -> Result<()> {
    let path = directory()?.join("s").join(name);
    let before = match path.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(error(e)),
        Ok(meta) => meta,
    };
    if !before.file_type().is_socket() || before.uid() != unsafe { libc::geteuid() } {
        return Err("session path is occupied".into());
    }
    match UnixStream::connect(&path) {
        Ok(_) => return Err(Failure::new("session_exists", "session already exists")),
        Err(e) if e.kind() == std::io::ErrorKind::ConnectionRefused => (),
        Err(e) => return Err(error(e)),
    }
    let after = path.symlink_metadata().map_err(error)?;
    if (before.dev(), before.ino()) != (after.dev(), after.ino()) {
        return Err("session changed during creation".into());
    }
    fs::remove_file(path).map_err(error)
}

pub fn create_inner(
    name: &str,
    params: &Value,
    gate: Option<&super::launch::Gate>,
) -> Result<Value> {
    if !valid_name(name) {
        return Err(invalid("invalid session name"));
    }
    let argv = params["argv"]
        .as_array()
        .ok_or_else(|| invalid("expected argv"))?
        .iter()
        .map(|a| {
            a.as_str()
                .ok_or_else(|| invalid("expected string argument"))
        })
        .collect::<Result<Vec<_>>>()?;
    if argv.first() == Some(&"") {
        return Err(invalid("empty executable"));
    }
    let retain = retain(&params["retain"])?;
    let clusters = match &params["graphemeClusters"] {
        Value::Null => true,
        v => v
            .as_bool()
            .ok_or_else(|| invalid("expected graphemeClusters as a boolean"))?,
    };
    let mut cmd = Command::new(executable()?);
    let _creation = lock(&directory()?.join(format!("create-{name}")))?;
    reclaim_refused_socket(name)?;
    if let Some(path) = params["cwd"].as_str() {
        if !Path::new(path).is_absolute() {
            return Err("working directory must be absolute".into());
        }
        cmd.current_dir(path);
    }
    for (k, _) in std::env::vars_os() {
        let key = k.to_string_lossy();
        if key.starts_with("TAKO_") || key.starts_with("ZMX_") || key == "SSH_AUTH_SOCK" {
            cmd.env_remove(k);
        }
    }
    let home = std::env::var("HOME").map_err(error)?;
    let path = std::env::var("PATH").unwrap_or_default();
    let cli = std::env::current_exe().map_err(error)?;
    let bin = cli.parent().ok_or("no CLI dir")?;
    cmd.env(
        "PATH",
        format!(
            "{}:{path}:{home}/.local/bin:/opt/homebrew/bin:/usr/local/bin",
            bin.display()
        ),
    )
    .env("TAKO_REMOTE_SESSION", name)
    .env("TAKO_SERVER_DIR", directory()?)
    .env("TAKO_REMOTE_CLI", cli)
    .env("TAKO_SOCKET", "")
    .env("ZMX_DIR", directory()?.join("s"))
    .env("ZMX_DIR_MODE", "0700")
    .env("ZMX_LOG_MODE", "0600")
    .env("TERM", "xterm-256color")
    .args(["attach", "--create-only", "--labels", "tako=remote"]);
    if let Some(retain) = retain {
        cmd.args(["--retain", &retain]);
    }
    if !clusters {
        cmd.env("TAKO_GRAPHEME_WIDTH", "legacy");
    }
    cmd.arg(name);
    if let Some(gate) = gate {
        if argv.is_empty() {
            return Err("missing program".into());
        }
        if params["pipe_input"] == true {
            cmd.env("TAKO_PIPE_INPUT", "1");
        }
        gate.wrap(&mut cmd)?;
    }
    cmd.args(argv)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    super::files::give_back(&mut cmd);
    let status = cmd.status().map_err(error)?;
    if !status.success() {
        return Err("creation failed (duplicate name or runtime unavailable)".into());
    }
    let created = info(name)?;
    if gate.is_none() {
        // Protocol 3 only serializes the screen on a subsequent Init. Give
        // detached sessions a first terminal before returning their name.
        // An Info reply on the same stream fences Init even on a quiet PTY.
        let mut terminal = guarded(name, false)?;
        write(&mut terminal, 7, &[24, 0, 80, 0, 0, 0, 0, 0])?;
        write(&mut terminal, 6, &[])?;
        loop {
            match read(&mut terminal)?.0 {
                1 | 2 => continue,
                6 => break,
                _ => return Err("unexpected initial terminal response".into()),
            }
        }
        write(&mut terminal, 3, &[])?;
    }
    Ok(created)
}

pub fn guarded(name: &str, close: bool) -> Result<UnixStream> {
    let mut s = socket(name)?;
    if close {
        write(&mut s, 22, LABEL)?;
    } else {
        write(&mut s, 23, b"tako=remote\n")?;
    }
    let answer = answer(&mut s);
    let (tag, status) = answer.map_err(|e| if close { e.effects_unknown() } else { e })?;
    if tag != 24 || status != [0] {
        return Err("session identity mismatch".into());
    }
    Ok(s)
}

/// A connection to the session with this id, or a refusal. The daemon is
/// one process per PTY, so what follows on the connection reaches it too.
pub fn verified(name: &str, id: &p4::SessionId) -> Result<UnixStream> {
    let mut s = guarded(name, false)?;
    match p4::status(&mut s)?.0 {
        Some(status) if status.id == *id => Ok(s),
        Some(_) => Err(p4::replaced()),
        None => Err(Failure::new(
            "unsupported_by_session",
            "the session runs an older runtime without a sessionId",
        )),
    }
}

/// Ends the session with this id, whatever its name leads to by now.
pub fn close_verified(name: &str, id: &p4::SessionId) -> Result<()> {
    let mut s = verified(name, id)?;
    write(&mut s, 22, LABEL).map_err(Failure::effects_unknown)?;
    match answer(&mut s).map_err(Failure::effects_unknown)? {
        (24, status) if status == [0] => Ok(()),
        _ => Err("session identity mismatch".into()),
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
        confirm_exit(stream)?;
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

pub fn snapshot(name: &str) -> Result<Value> {
    let mut s = guarded(name, false)?;
    write(&mut s, 8, &[0])?;
    let (tag, data) = answer(&mut s)?;
    if tag != 8 {
        return Err("unexpected history response".into());
    }
    let text = String::from_utf8_lossy(&data);
    if text.len() > super::wire::LIMIT / 6 {
        return Err(Failure::new(
            "limit_exceeded",
            "history too large for JSON; use attach",
        ));
    }
    Ok(json!({"text":text}))
}
