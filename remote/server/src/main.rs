// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

//! Headless host executable. Install as tako alongside tako-session.
use std::process::ExitCode;
use tako_client::commands;
use tako_protocol as wire;
mod attach;
mod batch;
mod closing;
mod fail;
mod files;
mod launch;
mod layout;
mod metadata;
mod open;
mod protocol4;
mod runtime;
mod server;
mod session_io;
mod signals;
mod watch;

fn main() -> ExitCode {
    tako_client::local::register_embedded_server();
    let mut args: Vec<_> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|flag| flag == "--share-ssh") {
        args.remove(0);
        // SAFETY: no other thread runs yet.
        unsafe { std::env::set_var("TAKO_REMOTE_SHARE", "1") };
    }
    let words: Vec<_> = args.iter().map(String::as_str).collect();
    let result = match words.as_slice() {
        ["server", "serve"] => server::run().map(|_| 0),
        ["server", "connect"] => server::bridge().map(|_| 0),
        ["__remote_child", path, ..] => launch::child(path, &args[2..]),
        [] | ["--help" | "-h" | "help"] => {
            print!("{}", commands::HELP);
            return ExitCode::SUCCESS;
        }
        ["--version"] => {
            println!("tako {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        _ => {
            if let Some(event) = commands::from_session(&words) {
                event.map(|_| 0)
            } else {
                return commands::dispatch(&args, Default::default()).unwrap_or_else(|| {
                    eprintln!("tako: unknown command, see tako --help");
                    ExitCode::from(2)
                });
            }
        }
    };
    match result {
        Ok(code) => ExitCode::from(code),
        Err(e) => {
            eprintln!("tako-server: {e}");
            ExitCode::FAILURE
        }
    }
}
#[cfg(test)]
mod tests;
