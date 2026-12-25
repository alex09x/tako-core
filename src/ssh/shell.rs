/*
 * tako — Terminal emulator
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako
 * SPDX-License-Identifier: MIT
 */

//! An open shell: what the host types, what the remote prints, and the end.

use std::pin::pin;
use std::time::Duration;

use russh::client::{Handle, Msg};
use russh::{Channel, ChannelMsg, ChannelReadHalf, ChannelWriteHalf, Disconnect};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio::time::timeout;

use super::SshEvents;
use super::connection::Command;
use super::login::Handler;

/// How long a host that leaves waits for the server to take what it typed
/// before.
const LAST_INPUT: Duration = Duration::from_secs(1);

/// How long the connection's own task may take to end.
const GOODBYE: Duration = Duration::from_secs(1);

/// Carries the shell until one side ends it. Returns the reason.
///
/// Neither direction waits for the other. A program may print more than the
/// channel's window holds before it reads on, and a paste that has filled the
/// window the other way goes out only after that. A client that stopped
/// reading for the time of the paste would wait forever.
pub(super) async fn carry(
    handle: Handle<Handler>,
    channel: Channel<Msg>,
    events: &dyn SshEvents,
    commands: &mut UnboundedReceiver<Command>,
) -> String {
    let (output, input) = channel.split();
    let (typed, queue) = unbounded_channel();
    let mut reading = pin!(read(output, events));
    let mut writing = pin!(write(input, queue));
    loop {
        tokio::select! {
            ended = &mut reading => match ended {
                End::Shell => return String::new(),
                End::Connection => return lost(handle).await,
            },
            // The queue is open, so this ends only when the connection does.
            () = &mut writing => return lost(handle).await,
            command = commands.recv() => match command {
                Some(Command::Disconnect) | None => break,
                // Authentication is long over; a late answer to it has
                // nowhere to go and must not become keystrokes.
                Some(Command::Challenge { .. }) => {}
                Some(command) => {
                    let _ = typed.send(command);
                }
            },
        }
    }
    drop(typed);
    let _ = timeout(LAST_INPUT, async {
        tokio::select! {
            _ = &mut reading => {}
            () = &mut writing => {}
        }
    })
    .await;
    leave(handle).await;
    String::new()
}

/// What has ended when there is nothing more to read.
enum End {
    Shell,
    Connection,
}

/// Passes on what the remote prints.
async fn read(mut output: ChannelReadHalf, events: &dyn SshEvents) -> End {
    while let Some(message) = output.wait().await {
        match message {
            ChannelMsg::Data { data } => events.on_data(data.to_vec()),
            // stderr on a shell channel is rare but real; a terminal shows it
            // in the same stream a local one would.
            ChannelMsg::ExtendedData { data, .. } => events.on_data(data.to_vec()),
            ChannelMsg::Eof | ChannelMsg::Close => return End::Shell,
            _ => {}
        }
    }
    End::Connection
}

/// Sends what the host types and the new sizes of its window, in this order.
/// Ends when `queue` does, or when the connection is gone.
async fn write(input: ChannelWriteHalf<Msg>, mut queue: UnboundedReceiver<Command>) {
    while let Some(command) = queue.recv().await {
        let sent = match command {
            Command::Send(data) => input.data_bytes(data).await,
            Command::Resize { cols, rows } => input.window_change(cols, rows, 0, 0).await,
            Command::Challenge { .. } | Command::Disconnect => Ok(()),
        };
        if sent.is_err() {
            return;
        }
    }
}

/// Says goodbye rather than dropping the socket, so the far end logs a
/// disconnect instead of a broken pipe. The connection's own task sends it,
/// after all that was typed. A server that takes nothing is not waited for.
pub(super) async fn leave(handle: Handle<Handler>) {
    let _ = timeout(GOODBYE, async {
        let _ = handle.disconnect(Disconnect::ByApplication, "", "en").await;
        let _ = handle.await;
    })
    .await;
}

/// Why a connection ended without a word from the shell. Empty if the server
/// said goodbye.
async fn lost(handle: Handle<Handler>) -> String {
    match timeout(GOODBYE, handle).await {
        Ok(Ok(())) => String::new(),
        Ok(Err(e)) => format!("the connection was lost: {e}"),
        Err(_) => "the connection was lost".to_string(),
    }
}
