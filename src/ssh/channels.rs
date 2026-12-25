/*
 * tako-core — Terminal engine
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako-core
 * SPDX-License-Identifier: MIT
 */

//! Several things over one login: shells on a terminal, and commands whose
//! input and output are plain bytes. A client of the Terminal Remote Protocol
//! needs such a command. `SshSession` has one shell and nothing else.

use std::sync::{Arc, Mutex};

use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};
use tokio::sync::{Notify, watch};

use super::carrier::{Close, Kind, Listener, Opening, Order, Request, run};
use super::{SshAuth, SshPrompt};

/// Where to connect, and as whom.
#[derive(Debug, Clone, uniffi::Record)]
pub struct SshHost {
    pub host: String,
    pub port: u16,
    pub username: String,
    pub auth: SshAuth,
    /// Seconds until the server has to have shown its key. 0 leaves this to
    /// the system, which can wait for more than a minute.
    pub timeout: u32,
    /// After so many seconds without a word from the server it is asked for a
    /// sign of life. The connection is lost when the third such request stays
    /// without an answer. 0 never asks.
    pub keepalive: u32,
}

/// Why no connection to the host came about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SshUnreachable {
    /// The name of the host has no address.
    UnknownHost,
    /// The host is there, but nothing listens on the port.
    Refused,
    TimedOut,
    Other,
}

/// How a connection ended.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum SshEnd {
    /// `disconnect` was called.
    Closed,
    Unreachable {
        why: SshUnreachable,
        detail: String,
    },
    /// `on_host_key` said no.
    HostKeyRefused,
    /// The server accepts neither the key nor the password. `methods` are the
    /// names of what it would still try, such as `password`.
    Rejected {
        methods: Vec<String>,
    },
    /// The private key cannot be read. If it is `encrypted`, it needs a
    /// passphrase, or another one.
    BadKey {
        encrypted: bool,
        detail: String,
    },
    /// A question of the server was refused, or got the wrong number of
    /// answers.
    Canceled,
    /// The connection broke, or the server ended it. `detail` can be empty.
    Lost {
        detail: String,
    },
}

/// How a channel ended.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum SshChannelEnd {
    /// The program ended with this status. 127 is what a shell reports for a
    /// command that does not exist.
    Exited { status: u32 },
    /// A signal ended the program, for example `KILL`.
    Signaled { name: String },
    /// The server gave no channel, no terminal, or did not run the command.
    Refused { detail: String },
    /// `close` was called, or the server ended the channel without a word
    /// about the program.
    Closed,
    /// The connection is gone, or there was none. The program may run on.
    Lost,
}

/// What the host is told about a connection. The calls come on the thread of
/// the connection, one after the other, and hold it up: return soon.
#[uniffi::export(callback_interface)]
pub trait SshConnectionEvents: Send + Sync {
    /// See `SshEvents::on_host_key`.
    fn on_host_key(&self, algorithm: String, fingerprint: String) -> bool;

    /// See `SshEvents::on_keyboard_interactive`. The answer goes to
    /// `SshConnection`.
    fn on_keyboard_interactive(
        &self,
        challenge_id: u64,
        name: String,
        instructions: String,
        prompts: Vec<SshPrompt>,
    );

    /// The server has accepted the login. The channels begin to open.
    fn on_ready(&self);

    /// Always the last call. Every channel has had its `on_closed` before.
    fn on_closed(&self, end: SshEnd);
}

/// What the host is told about a channel, on the thread of its connection. A
/// channel that is ordered after the end of the connection gets its
/// `on_closed` before `run` or `shell` returns, on the thread of the caller.
#[uniffi::export(callback_interface)]
pub trait SshChannelEvents: Send + Sync {
    /// The shell or the command runs.
    fn on_open(&self);

    /// Output, unchanged. The next piece waits until this returns.
    fn on_data(&self, data: Vec<u8>);

    /// What the command writes to its standard error. For a shell on a
    /// terminal this is rare.
    fn on_diagnostics(&self, data: Vec<u8>);

    /// Always the last call, also for a channel that never opened.
    fn on_closed(&self, end: SshChannelEnd);
}

/// One login to a host, and any number of channels.
///
/// It owns a thread with a runtime of its own, like `SshSession`. Dropping it
/// ends the connection.
#[derive(uniffi::Object)]
pub struct SshConnection {
    requests: UnboundedSender<Request>,
    stop: Arc<Notify>,
}

#[uniffi::export]
impl SshConnection {
    /// Begins to connect and returns at once.
    #[uniffi::constructor]
    pub fn open(host: SshHost, events: Box<dyn SshConnectionEvents>) -> Arc<Self> {
        let (requests, queue) = unbounded_channel();
        let stop = Arc::new(Notify::new());
        let stopped = stop.clone();
        std::thread::Builder::new()
            .name(format!("ssh-{}", host.host))
            .spawn(move || run(host, Arc::from(events), queue, &stopped))
            .expect("spawn ssh thread");
        Arc::new(Self { requests, stop })
    }

    /// Runs `command` in the user's shell on the server, without a terminal:
    /// its input and output are not changed on the way. A command that is
    /// opened before `on_ready` waits for it.
    pub fn run(&self, command: String, events: Box<dyn SshChannelEvents>) -> Arc<SshChannel> {
        self.start(Kind::Command(command), events)
    }

    /// Opens a login shell on a terminal of this size. `term` is the value of
    /// `TERM`.
    pub fn shell(
        &self,
        term: String,
        cols: u32,
        rows: u32,
        events: Box<dyn SshChannelEvents>,
    ) -> Arc<SshChannel> {
        self.start(Kind::Shell { term, cols, rows }, events)
    }

    /// See `SshSession::answer_keyboard_interactive`.
    pub fn answer_keyboard_interactive(&self, challenge_id: u64, responses: Vec<String>) {
        let _ = self.requests.send(Request::Challenge {
            challenge_id,
            responses: Some(responses),
        });
    }

    /// Refuses the challenge. The connection ends.
    pub fn cancel_keyboard_interactive(&self, challenge_id: u64) {
        let _ = self.requests.send(Request::Challenge {
            challenge_id,
            responses: None,
        });
    }

    /// Ends the connection and all of its channels, whatever they are doing.
    /// Close a channel first if its input has to arrive.
    pub fn disconnect(&self) {
        self.stop.notify_one();
    }
}

impl SshConnection {
    fn start(&self, kind: Kind, events: Box<dyn SshChannelEvents>) -> Arc<SshChannel> {
        let (orders, queue) = unbounded_channel();
        let (close, closed) = watch::channel(false);
        let opening = Opening {
            kind,
            listener: Listener::new(events),
            orders: queue,
            close: Close(closed),
        };
        // Nobody takes it after the end of the connection. It is dropped then,
        // which tells its listener.
        let _ = self.requests.send(Request::Open(opening));
        Arc::new(SshChannel {
            orders: Mutex::new(Some(orders)),
            close,
        })
    }
}

impl Drop for SshConnection {
    fn drop(&mut self) {
        self.stop.notify_one();
    }
}

/// A shell or a command on the server. Dropping it is the same as `close`.
#[derive(uniffi::Object)]
pub struct SshChannel {
    orders: Mutex<Option<UnboundedSender<Order>>>,
    close: watch::Sender<bool>,
}

#[uniffi::export]
impl SshChannel {
    /// Sends input. It waits for the channel to open, and is dropped once the
    /// channel has ended.
    pub fn send(&self, data: Vec<u8>) {
        self.order(Order::Send(data));
    }

    /// There is no more input: the command reads its end. Output still comes.
    pub fn finish(&self) {
        self.order(Order::Finish);
    }

    /// Tells a shell the size of its terminal, in order with the input.
    pub fn resize(&self, cols: u32, rows: u32) {
        self.order(Order::Resize { cols, rows });
    }

    /// Ends the channel, also while the login is still going on. As long as the
    /// server has not been told to start the command or the shell, it never
    /// will be. Shortly after that it can run without an `on_open`. From an
    /// open channel the server has up to a second to take the input that was
    /// sent before, and what still runs there loses its terminal or its pipes.
    pub fn close(&self) {
        *self.orders.lock().unwrap() = None;
        self.close.send_replace(true);
    }
}

impl SshChannel {
    fn order(&self, order: Order) {
        if let Some(orders) = self.orders.lock().unwrap().as_ref() {
            let _ = orders.send(order);
        }
    }
}
