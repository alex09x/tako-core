// tako-core — shared terminal layouts
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

use super::fail::{Failure, Result, error};
use super::wire::valid_name;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

const MAX: usize = 768 * 1024;
static WRITER: Mutex<()> = Mutex::new(());

/// Where the broker keeps what must survive a restart of the machine.
pub fn directory() -> Result<PathBuf> {
    if std::env::var_os("TAKO_SERVER_DIR").is_some() {
        return Ok(super::runtime::directory()?);
    }
    let root = PathBuf::from(std::env::var_os("HOME").ok_or("missing HOME")?).join(".tako-layout");
    tako_protocol::local::private_dir(&root)?;
    Ok(root)
}

fn read(root: &Path) -> Result<Value> {
    let data = match fs::read(root.join("layout.json")) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(json!({"revision":0,"layout":null}));
        }
        Err(e) => return Err(error(e)),
    };
    let record: Value = serde_json::from_slice(&data).map_err(error)?;
    record["revision"]
        .as_u64()
        .ok_or("invalid stored revision")?;
    validate(&record["layout"])?;
    Ok(record)
}

pub fn get() -> Result<Value> {
    read(&directory()?)
}

pub fn set(params: &Value) -> Result<Value> {
    let base = params["base"].as_u64().ok_or("missing layout revision")?;
    let layout = &params["layout"];
    validate(layout)?;
    let _guard = WRITER.lock().map_err(error)?;
    let root = directory()?;
    let _file_lock = super::runtime::lock(&root.join("layout.lock"))?;
    let current = read(&root)?;
    if current["revision"] != base {
        let message = format!("layout conflict at revision {}", current["revision"]);
        return Err(Failure::new("conflict", message));
    }
    let next = base.checked_add(1).ok_or("revision exhausted")?;
    let bytes = serde_json::to_vec(&json!({"revision":next,"layout":layout})).map_err(error)?;
    let pending = root.join("layout.tmp");
    let mut file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&pending)
        .map_err(error)?;
    file.write_all(&bytes).map_err(error)?;
    file.sync_all().map_err(error)?;
    fs::rename(pending, root.join("layout.json")).map_err(error)?;
    File::open(&root)
        .and_then(|dir| dir.sync_all())
        .map_err(error)?;
    Ok(json!({"revision":next}))
}

fn array<'a>(value: &'a Value, field: &str) -> Result<&'a Vec<Value>> {
    value[field]
        .as_array()
        .ok_or_else(|| format!("expected {field} array").into())
}

fn id<'a>(value: &'a Value, key: &str) -> Result<&'a str> {
    value[key]
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 128)
        .ok_or_else(|| format!("invalid {key}").into())
}

fn tree<'a>(
    node: &'a Value,
    depth: usize,
    panes: &mut HashSet<&'a str>,
    sessions: &mut HashSet<&'a str>,
) -> Result<()> {
    if depth > 64 || !node.is_object() || node.as_object().unwrap().len() != 1 {
        return Err("invalid split tree".into());
    }
    if let Some(view) = node.get("view") {
        let name = id(view, "session")?;
        if !valid_name(name) || !sessions.insert(name) || !panes.insert(id(view, "id")?) {
            return Err("duplicate or invalid pane".into());
        }
        return Ok(());
    }
    let split = &node["split"];
    let ratio = split["ratio"].as_f64().unwrap_or_default();
    if !(ratio > 0.0 && ratio < 1.0)
        || !matches!(split["direction"].as_str(), Some("horizontal" | "vertical"))
    {
        return Err("invalid split".into());
    }
    tree(&split["left"], depth + 1, panes, sessions)?;
    tree(&split["right"], depth + 1, panes, sessions)
}

fn rect(value: &Value) -> bool {
    value.as_array().is_some_and(|v| {
        v.len() == 4
            && v.iter().all(Value::is_number)
            && v[2].as_f64().is_some_and(|x| x >= 0.0)
            && v[3].as_f64().is_some_and(|x| x >= 0.0)
    })
}

pub fn validate(layout: &Value) -> Result<()> {
    if layout["version"] != 1 || serde_json::to_vec(layout).map_err(error)?.len() > MAX {
        return Err("unsupported or oversized layout".into());
    }
    let mut tabs = HashSet::new();
    let mut sessions = HashSet::new();
    let mut all = HashSet::new();
    let windows = array(layout, "windows")?;
    for window in windows {
        let group = array(window, "tabs")?;
        if !rect(&window["frame"])
            || window["selectedTab"].as_u64().unwrap_or(u64::MAX) >= group.len() as u64
        {
            return Err("invalid window".into());
        }
        for tab in group {
            if !tabs.insert(id(tab, "id")?) {
                return Err("duplicate tab".into());
            }
            let mut panes = HashSet::new();
            tree(&tab["root"], 0, &mut panes, &mut sessions)?;
            if !tab["focus"].is_null() && !panes.contains(id(tab, "focus")?) {
                return Err("unknown focus".into());
            }
            let mut tiled = HashSet::new();
            for tile in array(tab, "tiled")? {
                let key = tile.as_str().ok_or("invalid tile")?;
                if !panes.contains(key) || !tiled.insert(key) {
                    return Err("invalid tile".into());
                }
            }
            for pane in array(tab, "panes")? {
                let key = id(pane, "id")?;
                if !panes.remove(key)
                    || !all.insert(key)
                    || !rect(&pane["rect"])
                    || !pane["zOrder"].is_i64()
                    || !matches!(
                        pane["mode"].as_str(),
                        Some("normal" | "minimized" | "maximized")
                    )
                    || !matches!(pane["restoreMode"].as_str(), Some("normal" | "maximized"))
                {
                    return Err("invalid pane geometry or state".into());
                }
            }
            if !panes.is_empty() {
                return Err("missing pane geometry".into());
            }
        }
    }
    if windows.len() > 64 || tabs.len() > 256 || all.len() > 1024 {
        return Err("layout limit exceeded".into());
    }
    Ok(())
}
