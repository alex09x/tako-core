// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

//! Named values kept with a session or with the server.
use super::client::Client;
use super::wire::{Result, base64, error};
use serde_json::{Value, json};
use std::io::Read;

const USAGE: &str = "expected [--session NAME] list [PREFIX] | get KEY | \
    set KEY VALUE [--type T] [--base REVISION|new] | delete KEY [--base REVISION] | \
    watch [PREFIX]";

impl Client {
    /// The scope of the server's own values, or of the session that has
    /// this name now.
    pub fn metadata_scope(&mut self, session: Option<&str>) -> Result<Value> {
        self.need("metadata.v1")?;
        let Some(name) = session else {
            return Ok(json!("server"));
        };
        let info = self.info(name)?;
        if info["sessionId"].is_null() {
            return Err("the session runs an older version without metadata".into());
        }
        Ok(json!({"name":name,"sessionId":info["sessionId"]}))
    }

    /// The entry with its value still in base64, or null.
    pub fn metadata(&mut self, scope: &Value, key: &str) -> Result<Value> {
        let mut found = self.call("metadata.get", json!({"scope":scope,"keys":[key]}))?;
        let entry = found["entries"].get_mut(0);
        Ok(entry.map_or(Value::Null, Value::take))
    }

    /// Every entry under a prefix without its value, and the revision to
    /// watch from.
    pub fn metadata_list(&mut self, scope: &Value, prefix: &str) -> Result<Value> {
        let mut params = json!({"scope":scope,"prefix":prefix});
        let mut all = self.call("metadata.list", params.clone())?;
        while !all["next"].is_null() {
            params["after"] = all["next"].take();
            let mut page = self.call("metadata.list", params.clone())?;
            if let (Some(all), Some(more)) = (
                all["entries"].as_array_mut(),
                page["entries"].as_array_mut(),
            ) {
                all.append(more);
            }
            all["next"] = page["next"].take();
        }
        Ok(json!({"revision":all["revision"],"entries":all["entries"]}))
    }

    /// Writes one value over the revision `base`; null creates it. The
    /// refusal code is `conflict` if somebody else was faster.
    pub fn set_metadata(
        &mut self,
        scope: &Value,
        key: &str,
        value: &[u8],
        kind: &str,
        base: &Value,
    ) -> Result<Value> {
        let change = json!({"key":key,"base":base,"value":base64::encode(value),"type":kind});
        self.call("metadata.apply", json!({"scope":scope,"changes":[change]}))
    }

    fn current(&mut self, scope: &Value, key: &str) -> Result<Value> {
        Ok(self.metadata(scope, key)?["revision"].clone())
    }
}

/// `--type T` and `--base R` in any order.
fn flags<'a>(mut args: &[&'a str]) -> Result<(Option<&'a str>, Option<Value>)> {
    let (mut kind, mut base) = (None, None);
    loop {
        args = match args {
            [] => return Ok((kind, base)),
            ["--type", v, rest @ ..] => {
                kind = Some(*v);
                rest
            }
            ["--base", v, rest @ ..] => {
                base = Some(if *v == "new" { Value::Null } else { json!(v) });
                rest
            }
            _ => return Err(USAGE.into()),
        };
    }
}

fn argument(value: &str) -> Result<Vec<u8>> {
    if value != "-" {
        return Ok(value.as_bytes().to_vec());
    }
    let mut bytes = Vec::new();
    // One byte more than fits: the server then refuses it as too large.
    std::io::stdin()
        .take(64 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(error)?;
    Ok(bytes)
}

pub(crate) fn command(cli: &mut Client, args: &[&str]) -> Result<Option<Value>> {
    let (session, args) = match args {
        ["--session", name, rest @ ..] => (Some(*name), rest),
        _ => (None, args),
    };
    let scope = cli.metadata_scope(session)?;
    match args {
        ["list"] => cli.metadata_list(&scope, "").map(Some),
        ["list", prefix] => cli.metadata_list(&scope, prefix).map(Some),
        ["watch"] => watch(cli, &scope, ""),
        ["watch", prefix] => watch(cli, &scope, prefix),
        ["get", key] => {
            let mut entry = cli.metadata(&scope, key)?;
            let value = entry["value"].as_str().and_then(base64::decode);
            let value = value.ok_or_else(|| format!("no {key} here"))?;
            if let Ok(text) = String::from_utf8(value) {
                entry["text"] = json!(text);
            }
            Ok(Some(entry))
        }
        ["set", key, value, rest @ ..] => {
            let (kind, base) = flags(rest)?;
            let value = argument(value)?;
            let base = match base {
                Some(base) => base,
                None => cli.current(&scope, key)?,
            };
            let kind = kind.unwrap_or("text/plain");
            cli.set_metadata(&scope, key, &value, kind, &base).map(Some)
        }
        ["delete", key, rest @ ..] => {
            let base = match flags(rest)? {
                (None, Some(base)) => base,
                (None, None) => cli.current(&scope, key)?,
                _ => return Err(USAGE.into()),
            };
            if base.is_null() {
                return Err(format!("no {key} here"));
            }
            let change = json!({"key":key,"base":base,"delete":true});
            let params = json!({"scope":scope,"changes":[change]});
            cli.call("metadata.apply", params).map(Some)
        }
        _ => Err(USAGE.into()),
    }
}

/// One JSON line with what is there, then one for every change after it.
fn watch(cli: &mut Client, scope: &Value, prefix: &str) -> Result<Option<Value>> {
    let now = cli.metadata_list(scope, prefix)?;
    println!("{now}");
    let params = json!({"scope":scope,"prefix":prefix,"since":now["revision"]});
    let mut event = cli.call("metadata.watch", params)?;
    loop {
        if let Some(code) = event["error"]["code"].as_str() {
            return Err(format!("the watch ended: {code}"));
        }
        if event["changes"].as_array().is_some_and(|c| !c.is_empty()) {
            println!(
                "{}",
                json!({"revision":event["revision"],"changes":event["changes"]})
            );
        }
        event = loop {
            let mut notice = cli.notice()?;
            if notice["method"] == "metadata.changed" {
                break notice["params"].take();
            }
        };
    }
}
