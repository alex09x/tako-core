// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

//! The entries of one scope: what a change may be, applying a batch whole,
//! and the changes since a revision.

use super::p4;
use crate::fail::{Failure, Result, invalid};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};
use tako_protocol::base64;

pub const MAX_VALUE: usize = 64 * 1024;
pub const MAX_KEYS: usize = 256;
pub const MAX_SCOPE: usize = 1024 * 1024;
const MAX_KEY: usize = 128;
const MAX_TYPE: usize = 127;
/// Deletions a watcher can still be told about.
const MAX_MARKERS: usize = 256;

pub struct Entry {
    pub revision: u64,
    pub kind: String,
    /// Base64, as it travels.
    pub value: String,
}

#[derive(Default)]
pub struct Store {
    pub revision: u64,
    /// Deletions up to this revision are forgotten.
    pub floor: u64,
    /// When the session was first found gone, Unix seconds.
    pub missing_since: Option<u64>,
    pub entries: BTreeMap<String, Entry>,
    pub deleted: BTreeMap<String, u64>,
}

impl Store {
    pub fn to_json(&self) -> Value {
        let entries: serde_json::Map<_, _> = (self.entries.iter())
            .map(|(k, e)| (k.clone(), json!([e.revision, e.kind, e.value])))
            .collect();
        json!({"revision":self.revision,"floor":self.floor,
               "missingSince":self.missing_since,"entries":entries,"deleted":self.deleted})
    }

    pub fn from_json(v: &Value) -> Option<Store> {
        let mut store = Store {
            revision: v["revision"].as_u64()?,
            floor: v["floor"].as_u64()?,
            missing_since: v["missingSince"].as_u64(),
            ..Store::default()
        };
        for (key, e) in v["entries"].as_object()? {
            let entry = Entry {
                revision: e[0].as_u64()?,
                kind: e[1].as_str()?.to_owned(),
                value: e[2].as_str()?.to_owned(),
            };
            store.entries.insert(key.clone(), entry);
        }
        for (key, revision) in v["deleted"].as_object()? {
            store.deleted.insert(key.clone(), revision.as_u64()?);
        }
        Some(store)
    }
}

/// `domain/name`: the domain keeps two programs from sharing a key.
fn valid_key(key: &str) -> bool {
    let plain = |s: &str| {
        !s.is_empty()
            && s.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._-/".contains(&b))
    };
    key.len() <= MAX_KEY
        && key.split_once('/').is_some_and(|(domain, name)| {
            plain(name)
                && plain(domain)
                && domain.contains('.')
                && domain.split('.').all(|label| !label.is_empty())
        })
}

pub fn shown(key: &str, entry: &Entry, value: bool) -> Value {
    let mut out = json!({"key":key,"revision":entry.revision.to_string(),"type":entry.kind});
    if value {
        out["value"] = json!(entry.value);
    }
    out
}

/// One requested change: the revision it expects and the entry it leaves.
pub struct Change<'a> {
    key: &'a str,
    base: Option<u64>,
    entry: Option<Entry>,
}

pub fn parse_change(v: &Value) -> Result<Change<'_>> {
    let key = v["key"].as_str().filter(|k| valid_key(k));
    let key = key.ok_or_else(|| invalid("a key is domain/name, lowercase, up to 128 bytes"))?;
    let Some(base) = v.get("base") else {
        return Err(invalid(
            "base is the revision to replace, or null to create",
        ));
    };
    let base = match base {
        Value::Null => None,
        base => Some(p4::parse_u64(base, "base")?),
    };
    if v["delete"] == true {
        if base.is_none() || !v["value"].is_null() {
            return Err(invalid("a deletion names a revision and no value"));
        }
        return Ok(Change {
            key,
            base,
            entry: None,
        });
    }
    let value = v["value"].as_str().and_then(base64::decode);
    let value = value.ok_or_else(|| invalid("expected value in padded base64"))?;
    if value.len() > MAX_VALUE {
        return Err(Failure::new("limit_exceeded", "a value has at most 64 KiB"));
    }
    let kind = v["type"].as_str().unwrap_or("application/octet-stream");
    if kind.is_empty() || kind.len() > MAX_TYPE || !kind.bytes().all(|b| (b' '..=b'~').contains(&b))
    {
        return Err(invalid("invalid content type"));
    }
    Ok(Change {
        key,
        base,
        entry: Some(Entry {
            revision: 0,
            kind: kind.to_owned(),
            value: base64::encode(&value),
        }),
    })
}

impl Store {
    /// All of the changes or none of them.
    pub fn apply(&mut self, changes: Vec<Change>) -> Result<()> {
        let mut keys = HashSet::new();
        let mut conflicts = Vec::new();
        for change in &changes {
            if !keys.insert(change.key) {
                return Err(invalid(format!("{} appears twice", change.key)));
            }
            let current = self.entries.get(change.key).map(|e| e.revision);
            if current != change.base {
                let current = current.map(|r| r.to_string());
                conflicts.push(json!({"key":change.key,"revision":current}));
            }
        }
        if !conflicts.is_empty() {
            return Err(
                Failure::new("conflict", "the values changed; read them again")
                    .with(json!({"current":conflicts})),
            );
        }
        self.revision += 1;
        for change in changes {
            match change.entry {
                Some(mut entry) => {
                    entry.revision = self.revision;
                    self.deleted.remove(change.key);
                    self.entries.insert(change.key.to_owned(), entry);
                }
                None => {
                    self.entries.remove(change.key);
                    self.deleted.insert(change.key.to_owned(), self.revision);
                }
            }
        }
        let bytes = |base64: &str| {
            let padding = base64.bytes().rev().take_while(|b| *b == b'=').count();
            (base64.len() / 4 * 3).saturating_sub(padding)
        };
        let size: usize = (self.entries.iter())
            .map(|(k, e)| k.len() + e.kind.len() + bytes(&e.value))
            .sum();
        if self.entries.len() > MAX_KEYS || size > MAX_SCOPE {
            return Err(Failure::new(
                "limit_exceeded",
                "a scope holds 256 keys and 1 MiB",
            ));
        }
        while self.deleted.len() > MAX_MARKERS {
            let oldest = self.deleted.iter().min_by_key(|(_, r)| **r);
            let (key, revision) = oldest.map(|(k, r)| (k.clone(), *r)).unwrap();
            self.floor = self.floor.max(revision);
            self.deleted.remove(&key);
        }
        Ok(())
    }

    pub fn since(&self, prefix: &str, revision: u64) -> Result<Vec<Value>> {
        if revision < self.floor || revision > self.revision {
            return Err(Failure::new(
                "cursor_expired",
                "deletions since that revision are forgotten; list again",
            ));
        }
        let mut changes: Vec<(u64, Value)> = Vec::new();
        for (key, entry) in &self.entries {
            if entry.revision > revision && key.starts_with(prefix) {
                changes.push((entry.revision, shown(key, entry, false)));
            }
        }
        for (key, at) in &self.deleted {
            if *at > revision && key.starts_with(prefix) {
                let marker = json!({"key":key,"revision":at.to_string(),"deleted":true});
                changes.push((*at, marker));
            }
        }
        changes.sort_by_key(|(at, _)| *at);
        Ok(changes.into_iter().map(|(_, change)| change).collect())
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
