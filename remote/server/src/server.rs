// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

use super::attach::{Stream, notification};
use super::fail::{Failure, Result as Answer, invalid};
use super::{metadata, protocol4 as p4, runtime as rt, wire::*};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    fs, io,
    net::Shutdown,
    os::unix::net::{UnixListener, UnixStream},
    path::Path,
    sync::mpsc::{self, SyncSender},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

pub const LIMIT_STREAMS: usize = 32;
/// What any TRP 1 client may use without asking.
const BASE_FEATURES: [&str; 6] = [
    "session.run",
    "session.signal",
    "agent.event",
    "attach.identity",
    "layout.v1",
    "session.closeAll",
];
/// What a client has to offer in its hello first. An older client never
/// sees a message it does not know.
const OFFERED_FEATURES: [&str; 10] = [
    "attach.ready",
    "attach.resume",
    "attach.takeover",
    "attach.lease",
    "terminal.replies",
    "terminal.modes",
    "session.id",
    "session.view",
    "session.retain",
    "metadata.v1",
];

/// The methods whose `name` is that of a session.
const OF_ONE_SESSION: [&str; 8] = [
    "session.signal",
    "session.create",
    "session.info",
    "session.snapshot",
    "session.close",
    "session.attach",
    "session.run",
    "session.view",
];

/// What a feature is useless or unsafe without: the exact start and end of
/// a stream, and the certainty that a name still means the same session.
fn needs(feature: &str) -> &'static [&'static str] {
    match feature {
        "attach.resume" | "attach.takeover" | "session.view" => &["attach.ready", "session.id"],
        "attach.lease" | "terminal.replies" | "terminal.modes" => &["attach.ready"],
        _ => &[],
    }
}

pub struct Connection {
    pub streams: HashMap<u32, Stream>,
    finished: mpsc::Receiver<u32>,
    pub finish: mpsc::Sender<u32>,
    pub tx: SyncSender<Frame>,
    hello: bool,
    /// The client offered features in its hello, if only an empty list.
    extended: bool,
    enabled: HashSet<&'static str>,
    watches: super::watch::Watches,
    /// When the client last sent anything.
    pub seen: Arc<Mutex<Instant>>,
}

impl Drop for Connection {
    fn drop(&mut self) {
        for stream in self.streams.values() {
            stream.end("detached");
        }
    }
}

impl Connection {
    /// Waits for room behind the output of a slow connection. The writing
    /// thread gives up on a client that reads nothing, which ends the wait.
    pub fn send(&self, frame: Frame) -> Answer<()> {
        self.tx.send(frame).map_err(|_| "the client is gone".into())
    }

    pub fn enabled(&self, feature: &str) -> bool {
        self.enabled.contains(feature)
    }

    pub fn need(&self, feature: &str) -> Answer<()> {
        if self.enabled(feature) {
            return Ok(());
        }
        let message = format!("{feature} was not enabled in hello");
        Err(Failure::new("not_enabled", message))
    }

    /// The reply names every feature, and what this connection may use of
    /// those the client offered. A client that offers nothing gets the
    /// original protocol.
    fn hello(&mut self, p: &Value) -> Value {
        self.hello = true;
        let features: Vec<_> = BASE_FEATURES.iter().chain(&OFFERED_FEATURES).collect();
        let mut reply = json!({"version":VERSION,"os":std::env::consts::OS,
            "arch":std::env::consts::ARCH,"pid":std::process::id(),
            "streams":LIMIT_STREAMS,"runtime":rt::executable().is_ok(),"features":features});
        if let Some(offered) = p["features"].as_array() {
            let offers = |f: &str| offered.iter().any(|o| o == f);
            self.enabled = OFFERED_FEATURES
                .into_iter()
                .filter(|f| offers(f) && needs(f).iter().all(|n| offers(n)))
                .collect();
            let enabled: Vec<_> = (OFFERED_FEATURES.iter())
                .filter(|f| self.enabled(f))
                .collect();
            reply["enabled"] = json!(enabled);
            reply["limits"] = json!({"frame":LIMIT,"input":65536,"inputWindow":262144,
                "value":metadata::MAX_VALUE,"keys":metadata::MAX_KEYS,
                "scope":metadata::MAX_SCOPE});
        }
        reply
    }

    /// Bytes for a stream's terminal; a stream that just ended ignores them.
    fn terminal_frame(&mut self, frame: Frame) -> Answer<()> {
        let Some(stream) = self.streams.get_mut(&frame.stream) else {
            return Ok(());
        };
        match frame.kind {
            END => stream.end("detached"),
            INPUT if frame.data.len() <= 65536 => {
                return stream.accept(0, &frame.data).map(drop);
            }
            RESIZE if valid_size(&frame.data) => {
                return stream.accept(2, &frame.data).map(drop);
            }
            _ => return Err(invalid("invalid terminal packet")),
        }
        Ok(())
    }

    fn describe_terminal(&mut self, n: u32, p: &Value) -> Answer<Value> {
        self.need("terminal.replies")?;
        let lines = p4::terminal(&p["terminal"])?;
        let stream = self.streams.get_mut(&n);
        let stream = stream.ok_or_else(|| invalid("no such stream"))?;
        if !stream.accept(p4::TERMINAL, lines.as_bytes())? {
            return Err(invalid("the stream takes no terminal description"));
        }
        Ok(json!({"updated":true}))
    }

    pub fn may_retain(&self, p: &Value) -> Answer<()> {
        if p["retain"].is_null() {
            return Ok(());
        }
        self.need("session.retain")
    }

    fn close(&mut self, name: &str, p: &Value) -> Answer<Value> {
        if p["sessionId"].is_null() {
            rt::guarded(name, true)?;
        } else {
            self.need("session.id")?;
            rt::close_verified(name, &p4::parse_id(&p["sessionId"])?)?;
        }
        Ok(json!({"closed":name}))
    }

    fn metadata(&mut self, method: &str, id: &Value, p: &Value) -> Answer<Option<Value>> {
        self.need("metadata.v1")?;
        match method {
            "metadata.get" => metadata::get(p),
            "metadata.list" => metadata::list(p),
            "metadata.apply" => metadata::apply(p),
            "metadata.watch" => {
                let (reply, follow) = self.watches.start(p, &self.tx)?;
                self.send(Frame::reply(0, id, Ok(reply)))?;
                follow();
                return Ok(None);
            }
            "metadata.unwatch" => self.watches.stop(p),
            _ => Err(Failure::new("unknown_method", "unknown method")),
        }
        .map(Some)
    }

    fn process(&mut self, frame: Frame) -> Answer<()> {
        *self.seen.lock().unwrap() = Instant::now();
        while let Ok(id) = self.finished.try_recv() {
            self.streams.remove(&id);
        }
        let n = frame.stream;
        if frame.kind != JSON {
            return self.terminal_frame(frame);
        }
        let v = serde_json::from_slice::<Value>(&frame.data);
        let v = v.map_err(|e| invalid(e.to_string()))?;
        let id = &v["id"];
        if v["jsonrpc"] != "2.0" || !id.is_u64() {
            return Err(invalid("invalid request"));
        }
        let p = &v["params"];
        let name = p["name"].as_str().unwrap_or("");
        let method = v["method"].as_str().unwrap_or("");
        if method == "hello" {
            self.extended = p["features"].is_array();
        }
        let result = match method {
            "hello" if p["version"] == VERSION => Ok(self.hello(p)),
            "hello" => {
                let detail = json!({"versions":[VERSION]});
                let message = "expected TRP v1 hello";
                Err(Failure::new("unsupported_version", message).with(detail))
            }
            _ if !self.hello => Err(Failure::new("not_enabled", "expected TRP v1 hello")),
            _ if OF_ONE_SESSION.contains(&method) && !valid_name(name) => {
                Err(invalid("invalid session name"))
            }
            "connection.ping" if n == 0 => Ok(json!({})),
            "layout.get" if n == 0 => super::layout::get(),
            "layout.set" if n == 0 => super::layout::set(p),
            _ if n == 0 && method.starts_with("metadata.") => match self.metadata(method, id, p) {
                Ok(None) => return Ok(()),
                Ok(Some(result)) => Ok(result),
                Err(e) => Err(e),
            },
            "session.list" => rt::list(),
            "session.closeAll" if n == 0 => rt::close_all(&p["sessions"]),
            "session.signal" => super::signals::update(name, p),
            "session.create" => self.may_retain(p).and_then(|_| rt::create(name, p)),
            "session.info" => rt::info(name),
            "session.snapshot" => rt::snapshot(name),
            "session.close" => self.close(name, p),
            "session.terminal" => self.describe_terminal(n, p),
            "session.attach" | "session.run" | "session.view" => {
                match self.attach(n, id, name, p, method) {
                    Ok(()) => return Ok(()),
                    Err(e) => Err(e),
                }
            }
            _ => Err(Failure::new("unknown_method", "unknown method")),
        };
        self.send(match result {
            Ok(v) => Frame::reply(n, id, Ok(v)),
            Err(e) => {
                let error = e.to_json(self.extended);
                Frame::json(n, json!({"jsonrpc":"2.0","id":id,"error":error}))
            }
        })
    }
}

fn serve(mut socket: UnixStream) -> Result<()> {
    let mut out = socket.try_clone().map_err(error)?;
    out.set_write_timeout(Some(Duration::from_secs(15)))
        .map_err(error)?;
    let (tx, rx) = mpsc::sync_channel::<Frame>(128);
    let (finish, finished) = mpsc::channel();
    let writer = thread::spawn(move || {
        for frame in rx {
            if frame.write(&mut out).is_err() {
                break;
            }
        }
        let _ = out.shutdown(Shutdown::Both);
    });
    let mut connection = Connection {
        streams: HashMap::new(),
        finished,
        finish,
        tx,
        hello: false,
        extended: false,
        enabled: HashSet::new(),
        watches: Default::default(),
        seen: Arc::new(Mutex::new(Instant::now())),
    };
    while let Ok(frame) = Frame::read(&mut socket) {
        if frame.kind == JSON
            && connection.hello
            && frame.stream == 0
            && connection.streams.is_empty()
            && let Ok(v) = serde_json::from_slice::<Value>(&frame.data)
            && v["jsonrpc"] == "2.0"
            && v["id"].is_u64()
            && v["method"] == "server.stop"
        {
            // Another broker may be started as soon as this is answered, so the
            // socket goes first. If it cannot, this broker ends all the same.
            // The lock goes with the process: until then other connections can
            // still write.
            if let Ok(dir) = rt::directory() {
                let _ = fs::remove_file(dir.join("broker.sock"));
            }
            let _ = connection.send(Frame::reply(0, &v["id"], Ok(json!({"stopping":true}))));
            // This client gets all its answers before the process ends.
            drop(connection);
            let _ = writer.join();
            std::process::exit(0);
        }
        if let Err(failure) = connection.process(frame) {
            // Whoever offered features hears why the connection closes.
            if connection.extended {
                let data = failure.to_json(true);
                let _ = connection.send(notification(0, "connection.error", data));
            }
            return Err(failure.into());
        }
    }
    Ok(())
}

/// Whether a broker listens there. While that one has no free file, it can take
/// for ever on Linux to connect.
fn is_served(path: &Path) -> bool {
    let (tx, rx) = mpsc::channel();
    let path = path.to_owned();
    thread::spawn(move || tx.send(UnixStream::connect(path).is_ok()));
    rx.recv_timeout(Duration::from_secs(1)).unwrap_or(true)
}

pub fn run() -> Result<()> {
    let dir = rt::directory()?;
    let path = dir.join("broker.sock");
    // A broker that has been stopped removes its socket and ends a little later.
    let until = Instant::now() + Duration::from_secs(5);
    let is_used = || is_served(&path) || Instant::now() >= until;
    let _guard = rt::lock_unless(&dir.join("broker.lock"), is_used)?;
    if path.exists() {
        fs::remove_file(&path).map_err(error)?;
    }
    super::files::take_more();
    let listener = UnixListener::bind(&path).map_err(error)?;
    thread::spawn(|| {
        loop {
            // A failed sweep deleted nothing; the next one starts over.
            let _ = metadata::sweep();
            thread::sleep(Duration::from_secs(3600));
        }
    });
    for s in listener.incoming() {
        let Ok(s) = s else {
            // No more files can be opened. The client waits for the end of
            // another connection. macOS has closed this one instead.
            thread::sleep(Duration::from_millis(50));
            continue;
        };
        // Without a thread for it, only this connection closes.
        let _ = thread::Builder::new().spawn(move || {
            let _ = serve(s);
        });
    }
    Ok(())
}

pub fn bridge() -> Result<()> {
    let mut s = tako_client::local::connect(true)?;
    let mut writer = s.try_clone().map_err(error)?;
    thread::spawn(move || {
        let mut stdin = io::stdin().lock();
        while let Ok(frame) = Frame::read(&mut stdin) {
            if frame.write(&mut writer).is_err() {
                break;
            }
        }
        let _ = writer.shutdown(Shutdown::Write);
    });
    let mut stdout = io::stdout().lock();
    loop {
        let frame = match Frame::read(&mut s) {
            Ok(frame) => frame,
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(()),
            Err(e) => return Err(error(e)),
        };
        frame.write(&mut stdout).map_err(error)?;
    }
}
