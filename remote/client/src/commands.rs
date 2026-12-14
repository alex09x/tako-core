// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

use super::{
    Client, agent, bench,
    wire::{self, Result, error},
};
use serde_json::{Value, json};
use std::process::ExitCode;

pub fn from_session(args: &[&str]) -> Option<Result<Value>> {
    let name = std::env::var("TAKO_REMOTE_SESSION").ok()?;
    let mut p = match args {
        ["agent", "event", event] => json!({"event":event}),
        ["status", "set", v] => json!({"status":v}),
        ["status", "set", v, "--text", text] => json!({"status":v,"text":text}),
        ["status", "clear"] => json!({"status":"idle"}),
        ["progress", v] | ["progress", "set", v] => json!({"progress":v}),
        ["notify", text] => json!({"notify":true,"text":text}),
        _ => return None,
    };
    p["name"] = json!(name);
    Some(super::client::Client::open(None, true).and_then(|mut c| c.call("session.signal", p)))
}
pub const HELP: &str = r#"Tako Remote · TRP 1

  tako server start|status|stop|serve|connect
  tako server layout get|set BASE    tako remote layout HOST get|set BASE
  set reads the layout document from stdin
  tako server bench [SAMPLES]    tako remote bench HOST [SAMPLES]
  tako session list|info-live NAME|snapshot NAME|attach NAME|close NAME
  tako session create NAME [--cwd /path] [-- PROGRAM ARG...]
  tako session run NAME [--cwd /path] -- PROGRAM ARG...
  tako agent event EVENT    inside managed sessions
  tako agent hooks codex|claude|gemini|antigravity
  tako remote list HOST
  tako remote create HOST NAME [--cwd /path] [-- PROGRAM ARG...]
  tako remote run HOST [NAME] [--cwd /path] -- PROGRAM ARG...
  tako remote attach HOST NAME [--reconnect]
  tako remote snapshot HOST NAME
  tako remote close HOST NAME
  tako remote close-all HOST --confirmed    reads confirmed session list from stdin
  tako connect HOST [NAME]
  tako --share-ssh remote list HOST    reuse SSH for 30s after the last channel closes

Prefix with --json for structured answers. Ctrl+\ detaches an interactive client.
Use SSH aliases from ~/.ssh/config. Create returns immediately. Run attaches.
"#;

pub fn dispatch(argv: &[String], callback: fn(&Value)) -> Option<ExitCode> {
    let raw: Vec<_> = argv.iter().map(String::as_str).collect();
    let (json, args) = match raw.as_slice() {
        ["--json", rest @ ..] => (true, rest),
        other => (false, other),
    };
    match args {
        ["server" | "remote" | "connect" | "agent", ..]
        | [
            "session",
            "list" | "create" | "run" | "attach" | "close" | "close-all" | "snapshot" | "info-live"
            | "remote",
            ..,
        ] => {}
        _ => return None,
    }
    if matches!(args, [_] | [_, "--help" | "-h" | "help"]) {
        print!("{HELP}");
        return Some(ExitCode::SUCCESS);
    }
    match dispatch_inner(args, callback) {
        Ok(Some(value)) => {
            if let Some(code) = value["run_exit"].as_u64() {
                return Some(ExitCode::from(code as u8));
            }
            if json {
                println!("{}", json!({"ok":true,"result":value}));
            } else if let Some(rows) = value.as_array() {
                for row in rows {
                    println!(
                        "{}\tpid={}\tclients={}\t{}",
                        row["name"].as_str().unwrap_or("?"),
                        row["pid"],
                        row["clients"],
                        row["cwd"].as_str().unwrap_or("").escape_default()
                    );
                }
            } else if let Some(text) = value["text"].as_str() {
                print!("{text}")
            } else {
                println!("{value}")
            }
        }
        Ok(None) => {}
        Err(msg) => {
            if json {
                println!("{}", json!({"ok":false,"error":{"message":msg}}))
            } else {
                eprintln!("tako: {msg}")
            }
            return Some(ExitCode::FAILURE);
        }
    }
    Some(ExitCode::SUCCESS)
}

fn dispatch_inner(args: &[&str], callback: fn(&Value)) -> Result<Option<Value>> {
    let (host, action, params) = match args {
        ["agent", "hooks", provider] => return agent::hooks(provider).map(Some),
        ["agent", "event", _] => return Err("agent events require a managed session".into()),
        ["server", op @ ("start" | "status" | "stop")] => {
            let mut c = Client::open(None, *op == "start")?;
            if *op == "stop" {
                return c.call("server.stop", json!({})).map(Some);
            }
            return Ok(Some(c.hello.clone()));
        }
        ["server", "bench", args @ ..] => (None, "bench", args),
        ["server", "list"] => (None, "list", &[][..]),
        ["server", "layout", rest @ ..] => (None, "layout", rest),
        ["connect", host] => (Some(*host), "list", &[][..]),
        ["connect", host, rest @ ..] => (Some(*host), "attach", rest),
        ["remote", op, host, rest @ ..] | ["session", "remote", op, host, rest @ ..] => {
            (Some(*host), *op, rest)
        }
        ["session", op, rest @ ..] => (None, *op, rest),
        _ => return Err(HELP.into()),
    };
    if action == "bench" {
        let count = match params {
            [] => 100,
            [n] => n.parse().map_err(error)?,
            _ => return Err(HELP.into()),
        };
        return bench::run(host, count).map(Some);
    }
    let mut cli = Client::open(host, true)?.with_signals(callback);
    match (action, params) {
        ("close-all", ["--confirmed"]) => {
            use std::io::Read;
            let mut bytes = Vec::new();
            std::io::stdin()
                .take((wire::LIMIT + 1) as u64)
                .read_to_end(&mut bytes)
                .map_err(error)?;
            if bytes.len() > wire::LIMIT {
                return Err("confirmation exceeds the TRP message limit".into());
            }
            let mut sessions: Value = serde_json::from_slice(&bytes).map_err(error)?;
            if sessions["ok"] == true && sessions["result"].is_array() {
                sessions = sessions["result"].take();
            }
            cli.close_all(sessions).map(Some)
        }
        ("layout", ["get"]) => cli.layout().map(Some),
        ("layout", ["set", base]) => {
            use std::io::Read;
            let mut bytes = Vec::new();
            std::io::stdin()
                .take(786433)
                .read_to_end(&mut bytes)
                .map_err(error)?;
            if bytes.len() > 786432 {
                return Err("layout exceeds 768 KiB".into());
            }
            let value = serde_json::from_slice(&bytes).map_err(error)?;
            cli.set_layout(base.parse().map_err(error)?, value)
                .map(Some)
        }
        ("list", []) => cli.call("session.list", json!({})).map(Some),
        ("status", []) => Ok(Some(cli.hello.clone())),
        ("attach", [name]) => cli.attach(name).map(|_| None),
        ("attach", [name, "--reconnect"]) => cli.reconnecting(host, name).map(|_| None),
        ("close" | "snapshot" | "info-live", [name]) => {
            let method = if action == "info-live" {
                "info"
            } else {
                action
            };
            cli.call(&format!("session.{method}"), json!({"name":name}))
                .map(Some)
        }
        ("create" | "run", args) => {
            let generated = format!(
                "run-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_err(error)?
                    .as_millis()
            );
            let (name, args) = match args {
                [name, rest @ ..] if wire::valid_name(name) => (*name, rest),
                _ if action == "run" => (generated.as_str(), args),
                _ => return Err("expected a session name".into()),
            };
            let (cwd, args) = match args {
                ["--cwd", path, rest @ ..] => (Some(*path), rest),
                _ => (None, args),
            };
            let local = std::env::current_dir().ok();
            let cwd = cwd.or_else(|| {
                if host.is_none() {
                    local.as_ref()?.to_str()
                } else {
                    None
                }
            });
            let argv = match args {
                [] if action == "create" => &[][..],
                ["--", rest @ ..] if !rest.is_empty() => rest,
                _ => return Err("expected -- PROGRAM [ARG...]".into()),
            };
            let p = json!({"name":name,"argv":argv,"cwd":cwd});
            if action == "run" {
                let code = cli.run_program(p)?;
                Ok(Some(json!({"run_exit":code})))
            } else {
                cli.call("session.create", p).map(Some)
            }
        }
        _ => Err(HELP.into()),
    }
}
