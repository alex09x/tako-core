// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

use super::{
    Callbacks, Client, FEATURES, Options, agent, bench,
    client::like_here,
    metadata,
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
  tako server stop --pid PID    only if the server has this pid
  tako server layout get|set BASE    tako remote layout HOST get|set BASE
  set reads the layout document from stdin
  tako server bench [SAMPLES]    tako remote bench HOST [SAMPLES]
  tako server metadata [--session NAME] list [PREFIX]|get KEY|watch [PREFIX]
  tako server metadata [--session NAME] set KEY VALUE [--type T] [--base REVISION|new]
  tako server metadata [--session NAME] delete KEY [--base REVISION]
  VALUE - reads stdin. The same with: tako remote metadata HOST ...
  tako session list|info-live NAME|snapshot NAME|close NAME
  tako session attach NAME [--only PID@CREATED] [--takeover] [--reconnect [--resend]] [--no-detach-key]
  tako session view NAME [--only PID@CREATED] [--no-detach-key]    watch without typing
  --only refuses a later session with the same name. The JSON list of sessions has both numbers.
  tako session create NAME [--cwd /path] [--retain SECONDS[,screen]] [-- PROGRAM ARG...]
  --retain keeps the exit status, and with ,screen the last screen, after the program ends
  tako session run NAME [--cwd /path] [--no-detach-key] -- PROGRAM ARG...
  tako agent event EVENT    inside managed sessions
  tako agent hooks codex|claude|gemini|antigravity
  tako remote list HOST
  tako remote create HOST NAME [--cwd /path] [--retain SECONDS[,screen]] [-- PROGRAM ARG...]
  tako remote run HOST [NAME] [--cwd /path] [--no-detach-key] -- PROGRAM ARG...
  tako remote attach HOST NAME [--only PID@CREATED] [--takeover] [--reconnect [--resend]] [--no-detach-key]
  tako remote view HOST NAME [--only PID@CREATED] [--no-detach-key]
  tako remote snapshot HOST NAME
  tako remote close HOST NAME
  tako remote close-all HOST --confirmed    reads confirmed session list from stdin
  tako connect HOST [NAME]
  tako --share-ssh remote list HOST    reuse SSH for 30s after the last channel closes

Prefix with --json for structured answers. Ctrl+\ detaches an interactive client.
With --no-detach-key, attach and run give that key to the session, and view ignores it.
Use SSH aliases from ~/.ssh/config. Create returns immediately. Run attaches.
"#;

pub fn dispatch(argv: &[String], callbacks: Callbacks) -> Option<ExitCode> {
    let raw: Vec<_> = argv.iter().map(String::as_str).collect();
    let (json, args) = match raw.as_slice() {
        ["--json", rest @ ..] => (true, rest),
        other => (false, other),
    };
    match args {
        ["server" | "remote" | "connect" | "agent", ..]
        | [
            "session",
            "list" | "create" | "run" | "attach" | "view" | "close" | "close-all" | "snapshot"
            | "info-live" | "remote",
            ..,
        ] => {}
        _ => return None,
    }
    if matches!(args, [_] | [_, "--help" | "-h" | "help"]) {
        print!("{HELP}");
        return Some(ExitCode::SUCCESS);
    }
    match dispatch_inner(args, callbacks) {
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

fn attach_options(mut flags: &[&str]) -> Result<Options> {
    let mut options = Options::default();
    while let [flag, rest @ ..] = flags {
        flags = rest;
        match *flag {
            "--only" => {
                let (identity, rest) = flags.split_first().ok_or(HELP)?;
                options.only = Some(identity.parse()?);
                flags = rest;
            }
            "--takeover" => options.takeover = true,
            "--reconnect" => options.reconnect = true,
            "--resend" => options.resend = true,
            "--no-detach-key" => options.no_detach_key = true,
            _ => return Err(HELP.into()),
        }
    }
    if options.resend && !options.reconnect {
        return Err("--resend needs --reconnect".into());
    }
    Ok(options)
}

/// `SECONDS` or `SECONDS,screen`.
fn retain(value: &str) -> Result<Value> {
    let (seconds, screen) = match value.strip_suffix(",screen") {
        Some(seconds) => (seconds, true),
        None => (value, false),
    };
    let seconds: u64 = seconds
        .parse()
        .map_err(|_| "expected --retain SECONDS[,screen]")?;
    Ok(json!({"seconds":seconds,"screen":screen}))
}

fn dispatch_inner(args: &[&str], callbacks: Callbacks) -> Result<Option<Value>> {
    let (host, action, params) = match args {
        ["agent", "hooks", provider] => return agent::hooks(provider).map(Some),
        ["agent", "event", _] => return Err("agent events require a managed session".into()),
        ["server", op @ ("start" | "status")] => {
            let c = Client::open(None, *op == "start")?;
            return Ok(Some(c.hello.clone()));
        }
        ["server", "stop", only @ ..] => {
            let pid = match only {
                [] => None,
                ["--pid", pid] => Some(pid.parse::<u64>().map_err(error)?),
                _ => return Err(HELP.into()),
            };
            let mut c = Client::open(None, false)?;
            // The answer to `hello` and the request go over one connection.
            if pid.is_some_and(|pid| c.hello["pid"] != pid) {
                return Err(format!("another server runs, with pid {}", c.hello["pid"]));
            }
            return c.call("server.stop", json!({})).map(Some);
        }
        ["server", "bench", args @ ..] => (None, "bench", args),
        ["server", "list"] => (None, "list", &[][..]),
        ["server", op @ ("layout" | "metadata"), rest @ ..] => (None, *op, rest),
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
    let mut cli = Client::open_with(host, true, &FEATURES)?.with_callbacks(callbacks);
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
        ("metadata", args) => metadata::command(&mut cli, args),
        ("attach", [name, flags @ ..]) => {
            cli.join(host, name, attach_options(flags)?).map(|_| None)
        }
        ("view", [name, flags @ ..]) => {
            let flags = attach_options(flags)?;
            if flags.takeover || flags.reconnect {
                return Err(HELP.into());
            }
            let view = Options {
                view: true,
                reconnect: true,
                ..flags
            };
            cli.join(host, name, view).map(|_| None)
        }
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
            let (retain, args) = match args {
                ["--retain", v, rest @ ..] if action == "create" => (retain(v)?, rest),
                _ => (Value::Null, args),
            };
            let mut options = Options::default();
            let args = match args {
                ["--no-detach-key", rest @ ..] if action == "run" => {
                    options.no_detach_key = true;
                    rest
                }
                _ => args,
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
            let mut p = like_here(json!({"name":name,"argv":argv,"cwd":cwd}));
            if !retain.is_null() {
                cli.need("session.retain")?;
                p["retain"] = retain;
            }
            if action == "run" {
                let code = cli.run_program_with(p, options)?;
                Ok(Some(json!({"run_exit":code})))
            } else {
                cli.call("session.create", p).map(Some)
            }
        }
        _ => Err(HELP.into()),
    }
}
