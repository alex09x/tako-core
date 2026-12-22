// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

//! Small named values clients keep with a session or with the server: a
//! title, a colour, where a pane belongs. One JSON file per scope, replaced
//! atomically. Every change names the revision it replaces, and a revision
//! is never used twice, so two clients cannot overwrite each other unseen.
use super::fail::{Failure, Result, error, invalid};
use super::{protocol4 as p4, runtime as rt};
pub use entries::{MAX_KEYS, MAX_SCOPE, MAX_VALUE};
use entries::{Store, parse_change, shown};
use serde_json::{Value, json};
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

mod entries;

/// Encoded values one reply may carry; the rest is another page.
const MAX_PAGE: usize = 512 * 1024;
/// How long the values of an ended session stay readable.
const GRACE_SECONDS: u64 = 7 * 24 * 3600;

static WRITER: Mutex<()> = Mutex::new(());
static CHANGES: (Mutex<u64>, Condvar) = (Mutex::new(0), Condvar::new());

#[derive(Clone, Debug, PartialEq)]
pub enum Scope {
    Server,
    Session { name: String, id: p4::SessionId },
}

pub fn parse_scope(v: &Value) -> Result<Scope> {
    if v == "server" {
        return Ok(Scope::Server);
    }
    let name = v["name"].as_str().filter(|n| super::wire::valid_name(n));
    let name = name.ok_or_else(|| invalid("scope is \"server\" or {name, sessionId}"))?;
    Ok(Scope::Session {
        name: name.to_owned(),
        id: p4::parse_id(&v["sessionId"])?,
    })
}

fn directory() -> Result<PathBuf> {
    let root = super::layout::directory()?.join("metadata");
    tako_protocol::local::private_dir(&root)?;
    Ok(root)
}

fn path(scope: &Scope) -> Result<PathBuf> {
    Ok(directory()?.join(match scope {
        Scope::Server => "server.json".to_owned(),
        Scope::Session { id, .. } => format!("s-{}.json", p4::hex(id)),
    }))
}

fn load(path: &PathBuf) -> Result<Store> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .ok()
            .and_then(|v| Store::from_json(&v))
            .ok_or_else(|| "the stored metadata is damaged".into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Store::default()),
        Err(e) => Err(error(e)),
    }
}

/// On disk before the caller hears about it.
fn save(path: &PathBuf, store: &Store) -> Result<()> {
    let pending = path.with_extension("tmp");
    let mut file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&pending)
        .map_err(error)?;
    file.write_all(store.to_json().to_string().as_bytes())
        .map_err(error)?;
    file.sync_all().map_err(error)?;
    fs::rename(&pending, path).map_err(error)?;
    File::open(directory()?)
        .and_then(|dir| dir.sync_all())
        .map_err(|e| error(e).effects_unknown())
}

fn strings<'a>(v: &'a Value, what: &str) -> Result<Vec<&'a str>> {
    let list = v.as_array().filter(|a| a.len() <= MAX_KEYS);
    list.and_then(|a| a.iter().map(Value::as_str).collect())
        .ok_or_else(|| {
            invalid(format!(
                "expected {what} as an array of at most 256 strings"
            ))
        })
}

pub fn get(p: &Value) -> Result<Value> {
    let store = load(&path(&parse_scope(&p["scope"])?)?)?;
    let mut entries = Vec::new();
    let mut size = 0;
    for key in strings(&p["keys"], "keys")? {
        if let Some(entry) = store.entries.get(key) {
            size += entry.value.len();
            entries.push(shown(key, entry, true));
        }
    }
    if size > MAX_PAGE {
        return Err(Failure::new("limit_exceeded", "ask for fewer keys at once"));
    }
    Ok(json!({"revision":store.revision.to_string(),"entries":entries}))
}

pub fn list(p: &Value) -> Result<Value> {
    let store = load(&path(&parse_scope(&p["scope"])?)?)?;
    let prefix = p["prefix"].as_str().unwrap_or("");
    let after = p["after"].as_str().unwrap_or("");
    let limit = p["limit"].as_u64().unwrap_or(MAX_KEYS as u64).max(1) as usize;
    let values = p["values"] == true;
    let mut entries = Vec::new();
    let mut size = 0;
    let mut next = Value::Null;
    for (key, entry) in &store.entries {
        if !key.starts_with(prefix) || key.as_str() <= after {
            continue;
        }
        size += if values { entry.value.len() } else { 0 };
        if entries.len() == limit || (size > MAX_PAGE && !entries.is_empty()) {
            next = entries
                .last()
                .map_or(Value::Null, |e: &Value| e["key"].clone());
            break;
        }
        entries.push(shown(key, entry, values));
    }
    Ok(json!({"revision":store.revision.to_string(),"entries":entries,"next":next}))
}

fn locked() -> MutexGuard<'static, ()> {
    WRITER.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn apply(p: &Value) -> Result<Value> {
    let scope = parse_scope(&p["scope"])?;
    let changes = p["changes"]
        .as_array()
        .filter(|c| !c.is_empty() && c.len() <= MAX_KEYS)
        .ok_or_else(|| invalid("expected 1 to 256 changes"))?;
    let changes = changes
        .iter()
        .map(parse_change)
        .collect::<Result<Vec<_>>>()?;
    // The open connection keeps meaning this PTY until the change is saved.
    let _session = match &scope {
        Scope::Server => None,
        Scope::Session { name, id } => Some(rt::verified(name, id)?),
    };
    let _guard = locked();
    let path = path(&scope)?;
    let mut store = load(&path)?;
    store.apply(changes)?;
    store.missing_since = None;
    let done = save(&path, &store);
    // Even a failed save may have put the new file in place.
    wake();
    done?;
    Ok(json!({"revision":store.revision.to_string()}))
}

/// Changes after `revision` and the revision they lead to.
pub fn changes(scope: &Scope, prefix: &str, revision: u64) -> Result<(u64, Vec<Value>)> {
    let store = load(&path(scope)?)?;
    Ok((store.revision, store.since(prefix, revision)?))
}

/// Waits until something was saved after `seen`, at most `limit`; returns
/// the new count.
pub fn wait(seen: u64, limit: Duration) -> u64 {
    let count = CHANGES.0.lock().unwrap();
    *CHANGES
        .1
        .wait_timeout_while(count, limit, |c| *c == seen)
        .unwrap()
        .0
}

pub fn saved() -> u64 {
    *CHANGES.0.lock().unwrap()
}

/// Makes every watch look again.
pub fn wake() {
    *CHANGES.0.lock().unwrap() += 1;
    CHANGES.1.notify_all();
}

fn grace() -> u64 {
    let test = std::env::var("TAKO_TEST_METADATA_GRACE").ok();
    test.and_then(|v| v.parse().ok()).unwrap_or(GRACE_SECONDS)
}

/// Purges the values of sessions gone for longer than the grace period. A
/// session that is there but does not answer stops the sweep: absence has
/// to be certain, and to last.
pub fn sweep() -> Result<()> {
    let live = rt::live_ids()?;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(error)?;
    let _guard = locked();
    for file in fs::read_dir(directory()?).map_err(error)?.flatten() {
        let name = file.file_name().to_string_lossy().into_owned();
        let Some(id) = name
            .strip_prefix("s-")
            .and_then(|n| n.strip_suffix(".json"))
        else {
            continue;
        };
        let path = file.path();
        let Ok(mut store) = load(&path) else { continue };
        match (live.contains(id), store.missing_since) {
            (true, None) => {}
            (true, Some(_)) => {
                store.missing_since = None;
                save(&path, &store)?;
            }
            (false, None) => {
                store.missing_since = Some(now.as_secs());
                save(&path, &store)?;
            }
            (false, Some(since)) if now.as_secs().saturating_sub(since) >= grace() => {
                fs::remove_file(&path).map_err(error)?;
                // Whoever watches it has to hear that the values are gone.
                wake();
            }
            (false, Some(_)) => {}
        }
    }
    Ok(())
}
