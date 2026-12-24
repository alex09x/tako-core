/*
 * tako — Terminal emulator
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako
 * SPDX-License-Identifier: MIT
 */

//! What is typed and what the remote prints do not wait for each other, and a
//! connection ends when the host wants it to.

use std::sync::atomic::{AtomicUsize, Ordering};

use russh::server::{Auth, ChannelOpenHandle, Config, Handler, Msg, Session, run_stream};
use russh::{Channel, ChannelId, ChannelMsg, ChannelReadHalf, Error};
use tokio::runtime::Runtime;

use super::fixture::*;

/// What the server takes before its program reads.
const WINDOW: usize = 32 * 1024;
/// Much more than that.
const PASTE: usize = 256 * 1024;
/// More than the 2 MiB that come to a client before it reads.
const OUTPUT: usize = 9 * 256 * 1024;

/// What runs at the far end.
#[derive(Clone, Copy)]
enum Program {
    Reads,
    /// Takes the first piece of a paste and prints `OUTPUT` before the next.
    PrintsFirst,
    NeverReads,
    Ends,
    /// Takes the whole connection with it.
    Crashes,
}

async fn run(program: Program, channel: Channel<Msg>) {
    let (mut input, output) = channel.split();
    let mut taken = 0;
    match program {
        Program::Reads => while next(&mut input).await > 0 {},
        Program::PrintsFirst => {
            taken += next(&mut input).await;
            let _ = output.data_bytes(vec![b'x'; OUTPUT]).await;
            while taken < PASTE {
                match next(&mut input).await {
                    0 => return,
                    size => taken += size,
                }
            }
            let _ = output.data_bytes(format!("took {taken}")).await;
        }
        _ => {}
    }
    // Without a reader the server would take everything.
    std::future::pending().await
}

/// The size of the next piece of input, 0 at its end.
async fn next(input: &mut ChannelReadHalf) -> usize {
    loop {
        match input.wait().await {
            Some(ChannelMsg::Data { data }) => return data.len(),
            Some(_) => {}
            None => return 0,
        }
    }
}

/// What came from the client.
#[derive(Default)]
struct Seen {
    /// The input and the sizes of the window, in their order.
    events: Mutex<Vec<String>>,
    bytes: AtomicUsize,
    /// Whether it said goodbye, once the connection has ended.
    goodbye: Mutex<Option<bool>>,
}

struct Remote {
    program: Program,
    channel: Option<Channel<Msg>>,
    seen: Arc<Seen>,
}

impl Handler for Remote {
    type Error = Error;

    async fn auth_password(&mut self, _: &str, _: &str) -> Result<Auth, Error> {
        Ok(Auth::Accept)
    }

    async fn channel_open_session(
        &mut self,
        channel: Channel<Msg>,
        reply: ChannelOpenHandle,
        _: &mut Session,
    ) -> Result<(), Error> {
        self.channel = Some(channel);
        reply.accept().await;
        Ok(())
    }

    async fn shell_request(&mut self, id: ChannelId, session: &mut Session) -> Result<(), Error> {
        match (self.program, self.channel.take()) {
            (Program::Crashes, _) => return Err(Error::Disconnect),
            (Program::Ends, _) => session.eof(id)?,
            (program, Some(channel)) => drop(tokio::spawn(run(program, channel))),
            (_, None) => {}
        }
        Ok(())
    }

    async fn data(&mut self, _: ChannelId, data: &[u8], _: &mut Session) -> Result<(), Error> {
        self.seen.bytes.fetch_add(data.len(), Ordering::SeqCst);
        let text = String::from_utf8_lossy(data).into_owned();
        self.seen.events.lock().unwrap().push(text);
        Ok(())
    }

    async fn window_change_request(
        &mut self,
        _: ChannelId,
        cols: u32,
        rows: u32,
        _: u32,
        _: u32,
        _: &mut Session,
    ) -> Result<(), Error> {
        let size = format!("{cols}x{rows}");
        self.seen.events.lock().unwrap().push(size);
        Ok(())
    }
}

/// A client with an open shell, and the server it has for itself.
struct Line {
    session: Arc<SshSession>,
    host: Arc<Recorder>,
    seen: Arc<Seen>,
    _server: Runtime,
}

impl Line {
    fn open(program: Program) -> Self {
        let server = Runtime::new().expect("runtime");
        let listener = server
            .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))
            .expect("bind");
        let port = listener.local_addr().expect("address").port();
        let mut config = Config::default();
        config.keys = vec![generate_key()];
        config.window_size = WINDOW as u32;

        let seen = Arc::new(Seen::default());
        let remote = Remote {
            program,
            channel: None,
            seen: seen.clone(),
        };
        let ended = seen.clone();
        server.spawn(async move {
            let (stream, _) = listener.accept().await.expect("accept");
            let running = run_stream(Arc::new(config), stream, remote).await;
            let end = running.expect("start").await;
            *ended.goodbye.lock().unwrap() = Some(end.is_ok());
        });

        let host = Arc::new(Recorder::default());
        let session = SshSession::connect(
            SshConfig {
                host: "127.0.0.1".to_string(),
                port,
                username: "somebody".to_string(),
                auth: password("anything"),
                term: "xterm-256color".to_string(),
                cols: 80,
                rows: 24,
            },
            Box::new(Events(host.clone())),
        );
        until("the shell opens", || {
            host.connected.load(Ordering::SeqCst).then_some(())
        });
        Self {
            session,
            host,
            seen,
            _server: server,
        }
    }

    /// The reason the host got for the end.
    fn closed(&self) -> String {
        until("the connection ends", || {
            self.host.closed.lock().unwrap().clone()
        })
    }

    fn said_goodbye(&self) -> bool {
        until("the server sees the end", || {
            *self.seen.goodbye.lock().unwrap()
        })
    }
}

/// Waits for what takes milliseconds if it happens at all.
fn until<T>(what: &str, look: impl Fn() -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(found) = look() {
            return found;
        }
        assert!(Instant::now() < deadline, "waited in vain until {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Each side sends more than the other one takes before it reads.
#[test]
fn a_paste_and_a_long_output_pass_each_other() {
    let line = Line::open(Program::PrintsFirst);
    line.session.send(vec![b'y'; PASTE]);

    let end = format!("took {PASTE}");
    until("the program has the paste", || {
        let printed = line.host.data.lock().unwrap();
        printed.ends_with(end.as_bytes()).then_some(())
    });
    assert_eq!(
        line.host.data.lock().unwrap().len(),
        OUTPUT + end.len(),
        "the output is not whole"
    );
}

#[test]
fn a_stuck_paste_does_not_hold_up_a_disconnect() {
    let line = Line::open(Program::NeverReads);
    line.session.send(vec![b'y'; PASTE]);
    until("the paste is stuck", || {
        (line.seen.bytes.load(Ordering::SeqCst) >= WINDOW).then_some(())
    });

    line.session.disconnect();
    assert_eq!(line.closed(), "");
    assert!(line.said_goodbye());
}

#[test]
fn what_was_typed_before_a_disconnect_still_arrives() {
    let line = Line::open(Program::Reads);
    line.session.send(b"one".to_vec());
    line.session.resize(100, 30);
    line.session.send(b"two".to_vec());
    line.session.disconnect();

    assert_eq!(line.closed(), "");
    assert!(line.said_goodbye());
    assert_eq!(*line.seen.events.lock().unwrap(), ["one", "100x30", "two"]);
}

/// The program prints before it takes the rest of the paste, and the host has
/// already gone.
#[test]
fn a_paste_goes_on_while_the_host_leaves() {
    let line = Line::open(Program::PrintsFirst);
    line.session.send(vec![b'y'; PASTE]);
    line.session.disconnect();

    assert_eq!(line.closed(), "");
    assert!(line.said_goodbye());
    assert_eq!(line.seen.bytes.load(Ordering::SeqCst), PASTE);
}

/// A host tells a lost connection from a shell that ended by the reason.
#[test]
fn only_a_lost_connection_has_a_reason() {
    let reason = Line::open(Program::Crashes).closed();
    assert!(reason.starts_with("the connection was lost"), "{reason:?}");
    assert_eq!(Line::open(Program::Ends).closed(), "");
}
