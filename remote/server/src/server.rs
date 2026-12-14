// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

use super::{runtime as rt, wire::*};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs, io,
    net::Shutdown,
    os::unix::net::{UnixListener, UnixStream},
    sync::mpsc::{self, SyncSender},
    thread,
    time::Duration,
};

const LIMIT_STREAMS: usize = 32;
static STOP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
struct Stream {
    terminal: UnixStream,
    interactive: std::sync::Arc<std::sync::atomic::AtomicBool>,
    exit_reader: Option<UnixStream>,
}

impl Stream {
    fn detach(&self) {
        // END means the client is leaving. Never wait for a live child to exit.
        if let Some(gate) = &self.exit_reader {
            let _ = gate.shutdown(Shutdown::Read);
        }
        let _ = self.terminal.shutdown(Shutdown::Both);
    }
}

struct Connection {
    streams: HashMap<u32, Stream>,
    finished: mpsc::Receiver<u32>,
    finish: mpsc::Sender<u32>,
    tx: SyncSender<Frame>,
    hello: bool,
}

impl Drop for Connection {
    fn drop(&mut self) {
        for stream in self.streams.values() {
            stream.detach();
        }
    }
}

impl Connection {
    fn send(&self, frame: Frame) -> Result<()> {
        self.tx
            .try_send(frame)
            .map_err(|_| "client queue full".into())
    }

    fn attach(&mut self, n: u32, id: &Value, name: &str, params: &Value, run: bool) -> Result<()> {
        use std::io::{Read, Write};
        if n == 0 || self.streams.len() >= LIMIT_STREAMS || self.streams.contains_key(&n) {
            return Err("invalid, occupied or exhausted stream".into());
        }
        let size: Vec<u8> = serde_json::from_value(params["size"].clone()).map_err(error)?;
        if !valid_size(&size) {
            return Err("invalid PTY size".into());
        }
        let writer = rt::lock(&rt::directory()?.join(format!("writer-{name}")))
            .map_err(|_| "session already has an interactive client")?;
        let mut launch = if run {
            let gate = super::launch::Gate::new()?;
            rt::create_inner(name, params, Some(&gate))?;
            Some(gate.accept()?)
        } else {
            None
        };
        let mut s = rt::guarded(name, false)?;
        if let Some(identity) = params.get("identity").filter(|v| !v.is_null()) {
            let actual = rt::read_info(&mut s, name)?;
            if identity["pid"] != actual["pid"] || identity["created"] != actual["created"] {
                return Err("session replaced; reconnect refused".into());
            }
        }
        let lock = super::signals::gate(name);
        let publishing = lock.lock().unwrap();
        let initial = super::signals::initial(&mut s)?;
        s.set_read_timeout(None).map_err(error)?;
        rt::write(&mut s, 7, &size)?;
        let reader = s.try_clone().map_err(error)?;
        let interactive = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
        let exit_reader = launch
            .as_ref()
            .map(UnixStream::try_clone)
            .transpose()
            .map_err(error)?;
        self.streams.insert(
            n,
            Stream {
                terminal: s,
                interactive: interactive.clone(),
                exit_reader,
            },
        );
        self.send(Frame::reply(
            n,
            id,
            Ok(json!({"attached":name,"signal":initial})),
        ))?;
        let subscription = super::signals::subscribe(name, n, self.tx.clone());
        drop(publishing);
        if let Some(gate) = launch.as_mut()
            && gate.write_all(&[1]).is_err()
        {
            self.streams.remove(&n);
            return self.send(Frame::packet(n, END, &[]));
        }
        let done = self.finish.clone();
        let tx = self.tx.clone();
        thread::spawn(move || {
            let writer_guard = writer;
            super::batch::forward(reader, n, &interactive, &tx);
            drop(subscription);
            drop(writer_guard);
            let mut code = [0];
            let exit = if launch
                .as_mut()
                .is_some_and(|gate| gate.read_exact(&mut code).is_ok())
            {
                &code[..]
            } else {
                &[]
            };
            let _ = tx.send(Frame::packet(n, END, exit));
            let _ = done.send(n);
        });
        Ok(())
    }

    fn process(&mut self, frame: Frame) -> Result<()> {
        while let Ok(id) = self.finished.try_recv() {
            self.streams.remove(&id);
        }
        let n = frame.stream;
        if frame.kind != JSON {
            if frame.kind == END {
                if let Some(stream) = self.streams.get(&n) {
                    stream.detach();
                }
                return Ok(());
            }
            let Some(stream) = self.streams.get_mut(&n) else {
                return Ok(());
            };
            stream
                .interactive
                .store(true, std::sync::atomic::Ordering::Release);
            let s = &mut stream.terminal;
            return match frame.kind {
                INPUT if frame.data.len() <= 65536 => rt::write(s, 0, &frame.data),
                RESIZE if valid_size(&frame.data) => rt::write(s, 2, &frame.data),
                _ => Err("invalid terminal packet".into()),
            };
        }
        let v: Value = serde_json::from_slice(&frame.data).map_err(error)?;
        let id = &v["id"];
        if v["jsonrpc"] != "2.0" || !id.is_u64() {
            return Err("invalid request".into());
        }
        let p = &v["params"];
        let name = p["name"].as_str().unwrap_or("");
        let method = v["method"].as_str().unwrap_or("");
        let result = match method {
            "hello" if p["version"] == VERSION => {
                self.hello = true;
                Ok(
                    json!({"version":VERSION,"os":std::env::consts::OS,"arch":std::env::consts::ARCH,
                    "pid":std::process::id(),"streams":LIMIT_STREAMS,"runtime":rt::executable().is_ok(),
                    "features":["session.run","session.signal","agent.event","attach.identity","layout.v1","session.closeAll"]}),
                )
            }
            _ if !self.hello => Err("expected TRP v1 hello".into()),
            "layout.get" if n == 0 => super::layout::get(),
            "layout.set" if n == 0 => super::layout::set(p),
            "session.list" => rt::list(),
            "session.closeAll" if n == 0 => rt::close_all(&p["sessions"]),
            "session.signal" if valid_name(name) => super::signals::update(name, p),
            "session.create" => rt::create(name, p),
            "session.info" if valid_name(name) => rt::info(name),
            "session.snapshot" if valid_name(name) => rt::snapshot(name),
            "session.close" if valid_name(name) => {
                rt::guarded(name, true).map(|_| json!({"closed":name}))
            }
            "session.attach" | "session.run" if valid_name(name) => {
                match self.attach(n, id, name, p, method == "session.run") {
                    Ok(()) => return Ok(()),
                    Err(e) => Err(e),
                }
            }
            _ => Err("unknown method or invalid session".into()),
        };
        self.send(Frame::reply(n, id, result))
    }
}

fn serve(mut socket: UnixStream) -> Result<()> {
    let mut out = socket.try_clone().map_err(error)?;
    out.set_write_timeout(Some(Duration::from_secs(15)))
        .map_err(error)?;
    let (tx, rx) = mpsc::sync_channel::<Frame>(128);
    let (finish, finished) = mpsc::channel();
    thread::spawn(move || {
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
            Frame::reply(0, &v["id"], Ok(json!({"stopping":true})))
                .write(&mut socket)
                .map_err(error)?;
            STOP.store(true, std::sync::atomic::Ordering::Release);
            let _ = tako_client::local::connect(false);
            return Ok(());
        }
        connection.process(frame)?;
    }
    Ok(())
}

pub fn run() -> Result<()> {
    let dir = rt::directory()?;
    let _guard = rt::lock(&dir.join("broker.lock"))?;
    let path = dir.join("broker.sock");
    if path.exists() {
        fs::remove_file(&path).map_err(error)?;
    }
    let listener = UnixListener::bind(&path).map_err(error)?;
    for s in listener.incoming() {
        let s = s.map_err(error)?;
        if STOP.load(std::sync::atomic::Ordering::Acquire) {
            break;
        }
        thread::spawn(move || {
            let _ = serve(s);
        });
    }
    fs::remove_file(path).map_err(error)?;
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
