/*
 * tako-core — Terminal engine
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako-core
 * SPDX-License-Identifier: MIT
 */

//! What the thread of an `SshConnection` does: the login, and then each
//! channel in a task of its own, so that none waits for another.

use std::pin::pin;
use std::sync::Arc;
use std::time::Duration;

use russh::client::{Handle, Msg};
use russh::{Channel, ChannelMsg, ChannelReadHalf, ChannelWriteHalf, Disconnect, Sig};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio::sync::{Notify, watch};
use tokio::task::JoinSet;
use tokio::time::timeout;

use super::login::{Failure, Handler, Host, Line, authenticate, connect};
use super::{SshChannelEnd, SshChannelEvents, SshConnectionEvents, SshEnd, SshHost, SshPrompt};

/// How long the server has to take the last input of a channel, and then to
/// confirm its end.
const LAST_WORDS: Duration = Duration::from_secs(1);

pub(super) enum Request {
    Open(Opening),
    Challenge {
        challenge_id: u64,
        responses: Option<Vec<String>>,
    },
}

/// A channel that was ordered. Dropping it anywhere tells the host its end.
pub(super) struct Opening {
    pub(super) kind: Kind,
    pub(super) listener: Listener,
    pub(super) orders: UnboundedReceiver<Order>,
    pub(super) close: Close,
}

/// Whether the host has closed a channel. That cannot be taken back.
#[derive(Clone)]
pub(super) struct Close(pub(super) watch::Receiver<bool>);

impl Close {
    fn is_closed(&self) -> bool {
        // The sender goes with the host's object, which closes it as well.
        *self.0.borrow() || self.0.has_changed().is_err()
    }

    async fn closed(&self) {
        let _ = self.0.clone().wait_for(|closed| *closed).await;
    }
}

/// The host's ear at a channel. It hears of the end once, whatever happens.
pub(super) struct Listener {
    events: Box<dyn SshChannelEvents>,
    end: Option<SshChannelEnd>,
}

impl Listener {
    pub(super) fn new(events: Box<dyn SshChannelEvents>) -> Self {
        Self { events, end: None }
    }

    /// Passes on what the server sends. False once it has closed the channel.
    fn hear(&mut self, message: ChannelMsg) -> bool {
        match message {
            ChannelMsg::Data { data } => self.events.on_data(data.to_vec()),
            ChannelMsg::ExtendedData { data, .. } => self.events.on_diagnostics(data.to_vec()),
            ChannelMsg::ExitStatus { exit_status } => {
                self.end = Some(SshChannelEnd::Exited {
                    status: exit_status,
                });
            }
            ChannelMsg::ExitSignal { signal_name, .. } => {
                let name = match signal_name {
                    Sig::Custom(name) => name,
                    known => format!("{known:?}"),
                };
                self.end = Some(SshChannelEnd::Signaled { name });
            }
            // The program can have ended before its last output has come.
            ChannelMsg::Close => {
                self.end.get_or_insert(SshChannelEnd::Closed);
                return false;
            }
            _ => {}
        }
        true
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        let end = self.end.take().unwrap_or(SshChannelEnd::Lost);
        self.events.on_closed(end);
    }
}

pub(super) enum Kind {
    Command(String),
    Shell { term: String, cols: u32, rows: u32 },
}

pub(super) enum Order {
    Send(Vec<u8>),
    Finish,
    Resize { cols: u32, rows: u32 },
}

struct Several(Arc<dyn SshConnectionEvents>);

impl Host for Several {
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

/// The whole life of the connection, on its own thread.
pub(super) fn run(
    host: SshHost,
    events: Arc<dyn SshConnectionEvents>,
    mut requests: UnboundedReceiver<Request>,
    stop: &Notify,
) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build();
    let end = match runtime {
        Ok(runtime) => runtime.block_on(live(host, &events, &mut requests, stop)),
        Err(e) => SshEnd::Lost {
            detail: e.to_string(),
        },
    };
    // This also drops the channels that were ordered too late to be opened.
    drop(requests);
    events.on_closed(end);
}

type Answer = (u64, Option<Vec<String>>);
type Ready = watch::Receiver<Option<Arc<Handle<Handler>>>>;

async fn live(
    host: SshHost,
    events: &Arc<dyn SshConnectionEvents>,
    requests: &mut UnboundedReceiver<Request>,
    stop: &Notify,
) -> SshEnd {
    let (answer, answers) = unbounded_channel();
    let mut login = pin!(log_in(&host, events, answers));
    let (open, ready) = watch::channel(None);
    let mut lost = None;
    let mut channels = JoinSet::new();
    let end = loop {
        tokio::select! {
            biased;
            () = stop.notified() => break SshEnd::Closed,
            line = &mut login, if lost.is_none() => match line {
                Ok(line) => {
                    lost = Some(line.lost);
                    events.on_ready();
                    open.send_replace(Some(Arc::new(line.handle)));
                }
                Err(failure) => break failure.end,
            },
            detail = said(lost.as_mut()) => break SshEnd::Lost { detail },
            request = requests.recv() => match request {
                Some(Request::Open(opening)) => {
                    channels.spawn(channel(ready.clone(), opening));
                }
                Some(Request::Challenge { challenge_id, responses }) => {
                    let _ = answer.send((challenge_id, responses));
                }
                None => break SshEnd::Closed,
            },
            // Only to forget it.
            Some(_) = channels.join_next() => {}
        }
    };
    let handle = open.send_replace(None);
    drop(open);
    let _ = timeout(LAST_WORDS, async {
        if let Some(handle) = handle {
            // Without the goodbye the server would log a broken pipe.
            let _ = handle.disconnect(Disconnect::ByApplication, "", "en").await;
        }
        while channels.join_next().await.is_some() {}
    })
    .await;
    // The tasks that still hang end here.
    channels.shutdown().await;
    end
}

/// What the end of an open connection was about. Waits for ever before the
/// login.
async fn said(lost: Option<&mut watch::Receiver<Option<String>>>) -> String {
    let Some(lost) = lost else {
        return std::future::pending().await;
    };
    // An error means that it has ended without a word.
    let said = lost.wait_for(Option::is_some).await;
    said.ok().and_then(|said| said.clone()).unwrap_or_default()
}

async fn log_in(
    host: &SshHost,
    events: &Arc<dyn SshConnectionEvents>,
    mut answers: UnboundedReceiver<Answer>,
) -> Result<Line, Failure> {
    let seconds = |n: u32| (n > 0).then(|| Duration::from_secs(n.into()));
    let asking: Arc<dyn Host> = Arc::new(Several(events.clone()));
    let mut line = connect(
        (&host.host, host.port),
        seconds(host.keepalive),
        seconds(host.timeout),
        asking.clone(),
    )
    .await?;
    let answers = async |id: u64, _: usize| {
        loop {
            match answers.recv().await {
                Some((round, responses)) if round == id => {
                    return responses.ok_or_else(|| Failure::canceled("canceled"));
                }
                // An answer to a round that is over.
                Some(_) => {}
                None => return Err(Failure::left()),
            }
        }
    };
    let (user, auth) = (&host.username, &host.auth);
    authenticate(&mut line, user, auth, asking.as_ref(), answers).await?;
    Ok(line)
}

/// The life of a channel, from the order on. It can be closed while the login
/// still takes its time.
async fn channel(mut ready: Ready, mut opening: Opening) {
    let (listener, close) = (&mut opening.listener, opening.close);
    let handle = tokio::select! {
        biased;
        () = close.closed() => {
            listener.end = Some(SshChannelEnd::Closed);
            return;
        }
        handle = ready.wait_for(Option::is_some) => handle.ok().and_then(|handle| handle.clone()),
    };
    let Some(handle) = handle else { return };
    let mut early = Vec::new();
    let channel = match open(&handle, opening.kind, &close, &mut early).await {
        Ok(channel) => channel,
        Err(end) => {
            listener.end = Some(end);
            return;
        }
    };
    listener.events.on_open();
    if early.into_iter().all(|message| listener.hear(message))
        && !carry(channel, listener, &mut opening.orders, &close).await
    {
        listener.end.get_or_insert(SshChannelEnd::Closed);
    }
}

fn refusal(e: russh::Error) -> SshChannelEnd {
    match e {
        russh::Error::ChannelOpenFailure(why) => SshChannelEnd::Refused {
            detail: format!("the server opened no channel: {why:?}"),
        },
        _ => SshChannelEnd::Lost,
    }
}

/// Opens a channel and starts what is to run there. Once the server has been
/// told what that is, it can run even if the host closes the channel before
/// the answer. `early` gets what the server sends before its yes.
async fn open(
    handle: &Handle<Handler>,
    kind: Kind,
    close: &Close,
    early: &mut Vec<ChannelMsg>,
) -> Result<Channel<Msg>, SshChannelEnd> {
    let mut channel = tokio::select! {
        biased;
        () = close.closed() => return Err(SshChannelEnd::Closed),
        opened = handle.channel_open_session() => opened.map_err(refusal)?,
    };
    let started = tokio::select! {
        biased;
        () = close.closed() => Err(SshChannelEnd::Closed),
        started = start(&mut channel, kind, close, early) => started,
    };
    if started.is_err() {
        let _ = timeout(LAST_WORDS, channel.close()).await;
    }
    started.map(|()| channel)
}

async fn start(
    channel: &mut Channel<Msg>,
    kind: Kind,
    close: &Close,
    early: &mut Vec<ChannelMsg>,
) -> Result<(), SshChannelEnd> {
    if let Kind::Shell { term, cols, rows } = &kind {
        // Without a pty there is no job control, no line editing, and no
        // SIGINT on ctrl+c.
        let asked = channel.request_pty(true, term, *cols, *rows, 0, 0, &[]);
        asked.await.map_err(refusal)?;
        accepted(channel, "a terminal", early).await?;
    }
    if close.is_closed() {
        return Err(SshChannelEnd::Closed);
    }
    let (asked, what) = match kind {
        Kind::Shell { .. } => (channel.request_shell(true).await, "a shell"),
        Kind::Command(command) => (channel.exec(true, command).await, "the command"),
    };
    asked.map_err(refusal)?;
    accepted(channel, what, early).await
}

/// Waits for the server's yes or no.
async fn accepted(
    channel: &mut Channel<Msg>,
    what: &str,
    early: &mut Vec<ChannelMsg>,
) -> Result<(), SshChannelEnd> {
    loop {
        match channel.wait().await {
            Some(ChannelMsg::Success) => return Ok(()),
            Some(ChannelMsg::Failure | ChannelMsg::Close) => {
                let detail = format!("the server refused {what}");
                return Err(SshChannelEnd::Refused { detail });
            }
            Some(message) => early.push(message),
            None => return Err(SshChannelEnd::Lost),
        }
    }
}

/// Carries an open channel until one side ends it. As in `shell`, neither
/// direction waits for the other. False if the host has closed it and the
/// server has not confirmed that.
async fn carry(
    channel: Channel<Msg>,
    listener: &mut Listener,
    orders: &mut UnboundedReceiver<Order>,
    close: &Close,
) -> bool {
    let (output, input) = channel.split();
    let mut reading = pin!(read(output, listener));
    let mut writing = pin!(write(&input, orders));
    let closing = tokio::select! {
        () = &mut reading => return true,
        () = &mut writing => None,
        () = close.closed() => Some(&mut writing),
    };
    if let Some(writing) = closing {
        // The output has to be read on, or the server may never take the rest.
        let ended = timeout(LAST_WORDS, async {
            tokio::select! {
                () = &mut reading => true,
                () = writing => false,
            }
        });
        if ended.await == Ok(true) {
            return true;
        }
    }
    let ended = async {
        let _ = input.close().await;
        reading.await;
    };
    timeout(LAST_WORDS, ended).await.is_ok()
}

async fn read(mut output: ChannelReadHalf, listener: &mut Listener) {
    while let Some(message) = output.wait().await {
        if !listener.hear(message) {
            return;
        }
    }
}

/// Passes on the orders, in their order, until there will be none any more or
/// the connection is gone.
async fn write(input: &ChannelWriteHalf<Msg>, orders: &mut UnboundedReceiver<Order>) {
    while let Some(order) = orders.recv().await {
        let sent = match order {
            Order::Send(data) => input.data_bytes(data).await,
            Order::Finish => input.eof().await,
            Order::Resize { cols, rows } => input.window_change(cols, rows, 0, 0).await,
        };
        if sent.is_err() {
            return;
        }
    }
}
