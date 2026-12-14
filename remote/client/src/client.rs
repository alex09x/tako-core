// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

use super::terminal::{Raw, terminal_size};
use super::{local, wire::*};
use serde_json::{Value, json};
use std::io::{self, Read, Write};
use std::os::{
    fd::{AsRawFd, OwnedFd},
    unix::net::UnixStream,
};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

pub struct Client {
    stream: UnixStream,
    child: Option<Child>,
    id: u64,
    channel: u32,
    attached: bool,
    pub hello: Value,
    pub lost: bool,
    on_signal: fn(&Value),
}

#[cfg(test)]
#[path = "output_tests.rs"]
mod output_tests;

pub fn host_ok(host: &str) -> bool {
    !host.is_empty()
        && !host.starts_with('-')
        && host.len() <= 256
        && host
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"@_-.:".contains(&c))
}

pub fn ssh(host: &str) -> Result<Command> {
    if !host_ok(host) {
        return Err("expected an SSH host or user@host".into());
    }
    let mut ssh = Command::new("/usr/bin/ssh");
    if let Some(port) = std::env::var_os("TAKO_REMOTE_PORT") {
        let port = port
            .to_str()
            .and_then(|s| s.parse::<u16>().ok())
            .filter(|p| *p != 0)
            .ok_or("invalid SSH port")?;
        ssh.arg("-p").arg(port.to_string());
    }
    if std::env::var_os("TAKO_REMOTE_BATCH").is_some() {
        ssh.args(["-o", "BatchMode=yes"]);
    }
    if std::env::var_os("TAKO_REMOTE_SHARE").as_deref() == Some(std::ffi::OsStr::new("1")) {
        // %C covers resolved user, host and port. Keep distinct SSH aliases
        // separate even if they currently resolve to the same endpoint.
        use sha2::{Digest, Sha256};
        let alias = format!("{:x}", Sha256::digest(host.as_bytes()));
        let root = format!("/tmp/tako-ssh-{}", unsafe { libc::geteuid() });
        tako_protocol::local::private_dir(std::path::Path::new(&root))?;
        let path = format!("ControlPath={root}/{}-%C", &alias[..16]);
        ssh.args([
            "-o",
            "ControlMaster=auto",
            "-o",
            "ControlPersist=30",
            "-o",
            &path,
        ]);
    }
    ssh.args([
        "-T",
        "-a",
        "-o",
        "ClearAllForwardings=yes",
        "-o",
        "ConnectTimeout=10",
        "-o",
        "ServerAliveInterval=15",
        "-o",
        "ServerAliveCountMax=3",
        "--",
        host,
    ]);
    Ok(ssh)
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.stream.shutdown(std::net::Shutdown::Both);
        if let Some(child) = &mut self.child {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Client {
    pub fn with_signals(mut self, callback: fn(&Value)) -> Self {
        self.on_signal = callback;
        self
    }

    pub fn list(&mut self) -> Result<Value> {
        self.call("session.list", json!({}))
    }
    pub fn info(&mut self, name: &str) -> Result<Value> {
        self.call("session.info", json!({"name":name}))
    }
    pub fn snapshot(&mut self, name: &str) -> Result<Value> {
        self.call("session.snapshot", json!({"name":name}))
    }
    pub fn close(&mut self, name: &str) -> Result<Value> {
        self.call("session.close", json!({"name":name}))
    }
    pub fn create(&mut self, name: &str, argv: &[&str], cwd: Option<&str>) -> Result<Value> {
        self.call("session.create", json!({"name":name,"argv":argv,"cwd":cwd}))
    }

    pub fn open(host: Option<&str>, start: bool) -> Result<Self> {
        let (stream, child) = if let Some(host) = host {
            let (a, b) = UnixStream::pair().map_err(error)?;
            let input = OwnedFd::from(b.try_clone().map_err(error)?);
            let output = OwnedFd::from(b);
            let child = ssh(host)?
                .arg("exec \"$HOME/.local/bin/tako\" server connect")
                .stdin(Stdio::from(input))
                .stdout(Stdio::from(output))
                .spawn()
                .map_err(error)?;
            (a, Some(child))
        } else {
            (local::connect(start)?, None)
        };
        stream
            .set_read_timeout(Some(Duration::from_secs(60)))
            .map_err(error)?;
        stream
            .set_write_timeout(Some(Duration::from_secs(15)))
            .map_err(error)?;
        let mut c = Self {
            stream,
            child,
            id: 0,
            channel: 0,
            attached: false,
            hello: Value::Null,
            lost: false,
            on_signal: |_| {},
        };
        c.hello = c.call("hello", json!({"version":VERSION}))?;
        if c.hello["version"] != VERSION {
            return Err("unsupported TRP version".into());
        }
        Ok(c)
    }

    pub fn call(&mut self, method: &str, params: Value) -> Result<Value> {
        if self.attached {
            return Err("stream active: use another client or drain through END".into());
        }
        self.id += 1;
        let n = if matches!(method, "session.attach" | "session.run") {
            self.channel = self
                .channel
                .checked_add(1)
                .ok_or("reconnect: no stream IDs left")?;
            self.channel
        } else {
            0
        };
        let frame = Frame::json(
            n,
            json!({"jsonrpc":"2.0","id":self.id,"method":method,"params":params}),
        );
        frame.write(&mut self.stream).map_err(error)?;
        let reply = Frame::read(&mut self.stream)
            .map_err(|e| format!("no reply to {method}: {e}; not retried"))?;
        if reply.kind != JSON || reply.stream != n {
            return Err("unexpected response".into());
        }
        let value: Value = serde_json::from_slice(&reply.data).map_err(error)?;
        if value["id"] != self.id || value["jsonrpc"] != "2.0" {
            return Err("response id mismatch".into());
        }
        if let Some(msg) = value["error"]["message"].as_str() {
            return Err(msg.to_owned());
        }
        let result = value.get("result").cloned().ok_or("missing result")?;
        self.attached = n != 0;
        Ok(result)
    }

    pub fn input(&mut self, data: &[u8]) -> Result<()> {
        if !self.attached {
            return Err("no active terminal".into());
        }
        Frame::packet(self.channel, INPUT, data)
            .write(&mut self.stream)
            .map_err(error)
    }

    pub fn output(&mut self) -> Result<Vec<u8>> {
        if !self.attached {
            return Err("no active terminal".into());
        }
        loop {
            let frame = Frame::read(&mut self.stream).map_err(error)?;
            if frame.stream != self.channel {
                return Err("unexpected stream".into());
            }
            match frame.kind {
                OUTPUT => return Ok(frame.data),
                RESIZE => return Ok(Vec::new()),
                JSON => self.signal(&frame)?,
                END => {
                    self.attached = false;
                    return Err("session ended".into());
                }
                _ => return Err("unexpected stream response".into()),
            }
        }
    }

    fn signal(&self, frame: &Frame) -> Result<()> {
        let message: Value = serde_json::from_slice(&frame.data).map_err(error)?;
        if message["method"] == "session.signal" && message["jsonrpc"] == "2.0" {
            (self.on_signal)(&message["params"]);
        }
        Ok(())
    }

    pub fn attach(&mut self, name: &str) -> Result<()> {
        self.attach_checked(name, Value::Null)
    }

    pub fn reconnecting(mut self, host: Option<&str>, name: &str) -> Result<()> {
        let identity = self.call("session.info", json!({"name":name}))?;
        let mut failure = match self.attach_checked(name, identity.clone()) {
            Ok(()) => return Ok(()),
            Err(e) if !self.lost => return Err(e),
            Err(e) => e,
        };
        let callback = self.on_signal;
        drop(self);
        for seconds in [1, 2, 4, 8] {
            eprintln!("Connection interrupted. Reattaching to {name} in {seconds}s…");
            std::thread::sleep(Duration::from_secs(seconds));
            let mut next = match Self::open(host, true) {
                Ok(c) => c.with_signals(callback),
                Err(e) => {
                    failure = e;
                    continue;
                }
            };
            match next.attach_checked(name, identity.clone()) {
                Ok(()) => return Ok(()),
                Err(e) if !next.lost => return Err(e),
                Err(e) => failure = e,
            }
        }
        Err(failure)
    }

    fn attach_checked(&mut self, name: &str, identity: Value) -> Result<()> {
        self.interact("session.attach", json!({"name":name,"identity":identity}))
            .map(|_| ())
    }

    pub fn run_program(&mut self, params: Value) -> Result<u8> {
        if let Some(features) = self.hello["features"].as_array()
            && !features.iter().any(|f| f == "session.run")
        {
            return Err("server does not advertise session.run".into());
        }
        self.interact("session.run", params)
    }

    fn interact(&mut self, method: &str, mut params: Value) -> Result<u8> {
        let mut size = terminal_size();
        params["size"] = json!(size);
        let running = method == "session.run";
        if running {
            params["pipe_input"] = json!(unsafe { libc::isatty(0) } != 1);
        }
        let attached = self.call(method, params)?;
        if running && unsafe { libc::isatty(0) } == 1 {
            eprintln!(
                "Session {} (Ctrl+\\ to detach)",
                attached["attached"].as_str().unwrap_or("")
            );
        }
        (self.on_signal)(&attached["signal"]);
        self.stream.set_read_timeout(None).map_err(error)?;
        let _guard = Raw::enter()?;
        let mut stdin = io::stdin().lock();
        let mut stdout = io::stdout().lock();
        let mut input = [0; 8192];
        let mut partial_line = false;
        let mut poll = [
            libc::pollfd {
                fd: 0,
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: self.stream.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        loop {
            let rc = unsafe { libc::poll(poll.as_mut_ptr(), 2, 250) };
            if rc < 0 {
                let e = io::Error::last_os_error();
                if e.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(error(e));
            }
            let mut resize = false;
            if poll[1].revents != 0 {
                let frame = Frame::read(&mut self.stream).map_err(|e| {
                    self.lost = true;
                    error(e)
                })?;
                if frame.stream != self.channel {
                    return Err("unexpected stream".into());
                }
                if frame.kind == END {
                    self.attached = false;
                }
                match frame.kind {
                    JSON => self.signal(&frame)?,
                    OUTPUT => {
                        stdout
                            .write_all(&frame.data)
                            .and_then(|_| stdout.flush())
                            .map_err(error)?;
                    }
                    RESIZE => resize = true,
                    END if running => {
                        return frame
                            .data
                            .first()
                            .copied()
                            .ok_or("missing remote exit code".into());
                    }
                    END => return Ok(0),
                    _ => return Err("unexpected stream response".into()),
                }
            }
            if poll[0].revents != 0 {
                let count = stdin.read(&mut input).map_err(error)?;
                if count == 0 && running {
                    poll[0].fd = -1;
                    // In canonical mode VEOF first flushes pending bytes.
                    // A second VEOF on an empty line ends the reader.
                    let eof: &[u8] = if partial_line { &[4, 4] } else { &[4] };
                    Frame::packet(self.channel, INPUT, eof)
                        .write(&mut self.stream)
                        .map_err(error)?;
                    continue;
                }
                if count == 0
                    || (input[..count] == [0x1c] && (!running || unsafe { libc::isatty(0) } == 1))
                {
                    Frame::packet(self.channel, END, &[])
                        .write(&mut self.stream)
                        .map_err(error)?;
                    return Ok(0);
                }
                partial_line = !matches!(input[count - 1], b'\n' | b'\r' | 4);
                Frame::packet(self.channel, INPUT, &input[..count])
                    .write(&mut self.stream)
                    .map_err(error)?;
            }
            let next = terminal_size();
            if resize || next != size {
                size = next;
                Frame::packet(self.channel, RESIZE, &size)
                    .write(&mut self.stream)
                    .map_err(error)?;
            }
        }
    }
}
