/*
 * tako — Terminal emulator
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako
 * SPDX-License-Identifier: MIT
 */

//! The life of an `SshSession`: one login and one shell.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tokio::sync::mpsc::UnboundedReceiver;
use tokio::sync::mpsc::error::TryRecvError;

use super::login::{Failure, Host, authenticate, connect};
use super::shell::{carry, leave};
use super::{SshConfig, SshEvents, SshPrompt};

/// How often a silent server is asked whether it is still there.
const KEEPALIVE: Duration = Duration::from_secs(30);

/// Commands the owning thread accepts once a session is running.
pub(crate) enum Command {
    Send(Vec<u8>),
    Resize {
        cols: u32,
        rows: u32,
    },
    /// An answer to `SshEvents::on_keyboard_interactive`, or `None` for a
    /// refusal. Carried on the same channel as everything else so the
    /// authenticating task can wait on one thing.
    Challenge {
        challenge_id: u64,
        responses: Option<Vec<String>>,
    },
    Disconnect,
}

struct Shell(Arc<dyn SshEvents>);

impl Host for Shell {
    fn on_host_key(&self, algorithm: String, fingerprint: String) -> bool {
        self.0.on_host_key(algorithm, fingerprint)
    }

    fn on_keyboard_interactive(
        &self,
        challenge_id: u64,
        name: String,
        instructions: String,
        prompts: Vec<SshPrompt>,
    ) {
        self.0
            .on_keyboard_interactive(challenge_id, name, instructions, prompts);
    }
}

/// Waits on the host for one round's answers, without holding the caller's
/// thread: the host replies whenever the user gets round to it.
async fn wait_for_answers(
    challenge_id: u64,
    commands: &mut UnboundedReceiver<Command>,
    pty_size: &mut (u32, u32),
) -> Result<Vec<String>, Failure> {
    loop {
        match commands.recv().await {
            Some(Command::Challenge {
                challenge_id: id,
                responses,
            }) if id == challenge_id => {
                return responses
                    .ok_or_else(|| Failure::canceled("keyboard-interactive was canceled"));
            }
            Some(Command::Resize { cols, rows }) => {
                // A phone can rotate while its MFA sheet is open. There is no
                // channel to resize yet, so carry the newest geometry into
                // the initial PTY request instead of silently reverting to
                // the dimensions captured before authentication began.
                *pty_size = (cols, rows);
            }
            // An answer to a round that is over, or a keystroke typed at a
            // shell that does not exist yet. Neither is an error and neither
            // is worth acting on.
            Some(Command::Challenge { .. } | Command::Send(_)) => {}
            // The user closed the sheet, or the host dropped the session.
            Some(Command::Disconnect) | None => return Err(Failure::left()),
        }
    }
}

/// The whole life of one connection. Returns the reason it ended.
pub(crate) async fn run(
    config: SshConfig,
    events: Arc<dyn SshEvents>,
    mut commands: UnboundedReceiver<Command>,
    connected: &AtomicBool,
) -> String {
    let mut pty_size = (config.cols, config.rows);
    let host: Arc<dyn Host> = Arc::new(Shell(events.clone()));
    let address = (config.host.as_str(), config.port);
    let mut line = match connect(address, Some(KEEPALIVE), None, host.clone()).await {
        Ok(line) => line,
        Err(failure) => return failure.reason,
    };

    let answers = async |id, _: usize| wait_for_answers(id, &mut commands, &mut pty_size).await;
    let authenticated = authenticate(
        &mut line,
        &config.username,
        &config.auth,
        host.as_ref(),
        answers,
    );
    let authenticated = authenticated.await;
    let handle = line.handle;
    if let Err(failure) = authenticated {
        leave(handle).await;
        return failure.reason;
    }

    // A resize or disconnect can arrive while russh is awaiting the server's
    // final authentication packet (including an automatic zero-prompt
    // round). Drain only commands that predate the channel so the very first
    // PTY has current geometry and a canceled connection never flashes a
    // shell. Input and stale challenge answers have no pre-shell recipient.
    loop {
        match commands.try_recv() {
            Ok(Command::Resize { cols, rows }) => pty_size = (cols, rows),
            Ok(Command::Disconnect) | Err(TryRecvError::Disconnected) => {
                leave(handle).await;
                return String::new();
            }
            Ok(Command::Send(_) | Command::Challenge { .. }) => {}
            Err(TryRecvError::Empty) => break,
        }
    }

    // One channel, one shell, with a pty so the remote knows it is talking to
    // a terminal rather than a pipe -- without it there is no job control, no
    // line editing, and no SIGINT on ctrl+c.
    let channel = match handle.channel_open_session().await {
        Ok(channel) => channel,
        Err(e) => return format!("could not open a channel: {e}"),
    };
    if let Err(e) = channel
        .request_pty(true, &config.term, pty_size.0, pty_size.1, 0, 0, &[])
        .await
    {
        return format!("the server refused a pty: {e}");
    }
    if let Err(e) = channel.request_shell(true).await {
        return format!("the server refused a shell: {e}");
    }

    connected.store(true, Ordering::SeqCst);
    events.on_connected();

    carry(handle, channel, events.as_ref(), &mut commands).await
}
