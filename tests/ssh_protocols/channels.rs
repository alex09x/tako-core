/*
 * tako-core — Terminal engine
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako-core
 * SPDX-License-Identifier: MIT
 */

//! Several channels over one login, against the sshd of this machine.

use super::server::*;
use std::net::TcpListener;
use tako_core::ssh::{
    SshChannel, SshChannelEnd, SshChannelEvents, SshConnection, SshConnectionEvents, SshEnd,
    SshHost, SshUnreachable,
};

#[derive(Default)]
struct Login {
    refuse: bool,
    host_keys: AtomicUsize,
    ready: AtomicBool,
    end: Mutex<Option<SshEnd>>,
}

struct LoginEvents(Arc<Login>);

impl SshConnectionEvents for LoginEvents {
    fn on_host_key(&self, _algorithm: String, _fingerprint: String) -> bool {
        self.0.host_keys.fetch_add(1, Ordering::SeqCst);
        !self.0.refuse
    }
    fn on_keyboard_interactive(&self, _: u64, _: String, _: String, _: Vec<SshPrompt>) {
        unreachable!("a key is enough here");
    }
    fn on_ready(&self) {
        self.0.ready.store(true, Ordering::SeqCst);
    }
    fn on_closed(&self, end: SshEnd) {
        *self.0.end.lock().unwrap() = Some(end);
    }
}

/// What came out of a channel.
#[derive(Default)]
struct Output {
    open: AtomicBool,
    data: Mutex<Vec<u8>>,
    diagnostics: Mutex<Vec<u8>>,
    end: Mutex<Option<SshChannelEnd>>,
}

impl Output {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.data.lock().unwrap()).into_owned()
    }
    fn end(&self) -> SshChannelEnd {
        until("the channel ends", || self.end.lock().unwrap().clone())
    }
}

struct OutputEvents(Arc<Output>);

impl SshChannelEvents for OutputEvents {
    fn on_open(&self) {
        self.0.open.store(true, Ordering::SeqCst);
    }
    fn on_data(&self, data: Vec<u8>) {
        self.0.data.lock().unwrap().extend(data);
    }
    fn on_diagnostics(&self, data: Vec<u8>) {
        self.0.diagnostics.lock().unwrap().extend(data);
    }
    fn on_closed(&self, end: SshChannelEnd) {
        let before = self.0.end.lock().unwrap().replace(end);
        assert_eq!(before, None, "a channel ended twice");
    }
}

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

fn host(port: u16, pem: &str) -> SshHost {
    SshHost {
        host: "127.0.0.1".to_string(),
        port,
        username: whoami(),
        auth: SshAuth::PrivateKey {
            pem: pem.to_string(),
            passphrase: None,
        },
        timeout: 10,
        keepalive: 15,
    }
}

fn open(host: SshHost, refuse: bool) -> (Arc<SshConnection>, Arc<Login>) {
    let login = Arc::new(Login {
        refuse,
        ..Login::default()
    });
    let events = Box::new(LoginEvents(login.clone()));
    (SshConnection::open(host, events), login)
}

fn run(connection: &SshConnection, command: &str) -> (Arc<SshChannel>, Arc<Output>) {
    let output = Arc::new(Output::default());
    let events = Box::new(OutputEvents(output.clone()));
    (connection.run(command.to_string(), events), output)
}

fn end_of(login: &Login) -> SshEnd {
    until("the connection ends", || login.end.lock().unwrap().clone())
}

/// A connection to a server that lets its own key in.
fn with_connection(body: impl FnOnce(&SshConnection, &Login)) {
    with_server("ed25519", "ed25519", "", |server| {
        let (connection, login) = open(host(server.port, &server.client_key), false);
        body(&connection, &login);
    });
}

#[test]
fn a_command_gets_and_gives_bytes_unchanged() {
    with_connection(|connection, _| {
        // Every byte there is, and more than the windows of both sides hold.
        let bytes: Vec<u8> = (0..=255).cycle().take(5 << 20).collect();
        let (channel, output) = run(connection, "cat");
        for piece in bytes.chunks(100_000) {
            channel.send(piece.to_vec());
        }
        channel.finish();
        assert_eq!(output.end(), SshChannelEnd::Exited { status: 0 });
        assert!(*output.data.lock().unwrap() == bytes, "the bytes differ");
        assert!(output.diagnostics.lock().unwrap().is_empty());
    });
}

#[test]
fn channels_share_a_login_and_do_not_wait_for_each_other() {
    with_connection(|connection, login| {
        let (busy, sleeping) = run(connection, "echo begun; exec sleep 600");
        until("the first command runs", || {
            sleeping.text().contains("begun").then_some(())
        });
        let (_quick, printed) = run(connection, "echo done");
        assert_eq!(printed.end(), SshChannelEnd::Exited { status: 0 });
        assert_eq!(printed.text(), "done\n");
        assert_eq!(*sleeping.end.lock().unwrap(), None);

        busy.close();
        let end = sleeping.end();
        let closed = matches!(end, SshChannelEnd::Closed | SshChannelEnd::Signaled { .. });
        assert!(closed, "{end:?}");
        let (_last, printed) = run(connection, "echo still here");
        assert_eq!(printed.end(), SshChannelEnd::Exited { status: 0 });
        assert_eq!(login.host_keys.load(Ordering::SeqCst), 1);
    });
}

#[test]
fn the_end_of_a_program_is_told() {
    with_connection(|connection, _| {
        let exited = |status| SshChannelEnd::Exited { status };
        let signaled = SshChannelEnd::Signaled {
            name: "KILL".to_string(),
        };
        for (command, end) in [
            ("exit 3", exited(3)),
            ("exec no-such-program-anywhere", exited(127)),
            ("kill -KILL $$", signaled),
        ] {
            let (_channel, output) = run(connection, &format!("exec /bin/sh -c '{command}'"));
            assert_eq!(output.end(), end, "{command}");
        }
        let (_channel, output) = run(connection, "exec /bin/sh -c 'echo no >&2; echo yes'");
        output.end();
        let diagnostics = output.diagnostics.lock().unwrap().clone();
        assert_eq!(
            (output.text().as_str(), &*diagnostics),
            ("yes\n", &b"no\n"[..])
        );
    });
}

#[test]
fn a_shell_has_a_terminal_that_follows_the_size() {
    with_connection(|connection, _| {
        let output = Arc::new(Output::default());
        let events = Box::new(OutputEvents(output.clone()));
        let shell = connection.shell("xterm-256color".to_string(), 91, 27, events);
        shell.send(b"exec /bin/sh\nstty size; echo $TERM\n".to_vec());
        until("the first size", || {
            let text = output.text();
            (text.contains("27 91") && text.contains("xterm-256color")).then_some(())
        });
        shell.resize(133, 44);
        shell.send(b"stty size; exit 5\n".to_vec());
        assert_eq!(output.end(), SshChannelEnd::Exited { status: 5 });
        assert!(output.text().contains("44 133"), "{}", output.text());
        assert!(output.open.load(Ordering::SeqCst));
    });
}

/// `$PPID` is the sshd that serves this connection.
#[test]
fn a_lost_connection_ends_every_channel() {
    with_connection(|connection, login| {
        let (_one, waiting) = run(connection, "exec sleep 600");
        until("it runs", || {
            waiting.open.load(Ordering::SeqCst).then_some(())
        });
        let (_two, _) = run(connection, "exec /bin/sh -c 'kill -KILL $PPID; sleep 5'");
        assert_eq!(waiting.end(), SshChannelEnd::Lost);
        assert!(matches!(end_of(login), SshEnd::Lost { .. }));

        let (late, output) = run(connection, "echo");
        late.send(b"nobody".to_vec());
        assert_eq!(output.end(), SshChannelEnd::Lost);
    });
}

#[test]
fn a_host_that_leaves_ends_the_connection_and_its_channels() {
    with_connection(|connection, login| {
        let (_channel, output) = run(connection, "exec sleep 600");
        until("it runs", || {
            output.open.load(Ordering::SeqCst).then_some(())
        });
        let begun = Instant::now();
        connection.disconnect();
        connection.disconnect();
        assert_eq!(end_of(login), SshEnd::Closed);
        assert_eq!(*output.end.lock().unwrap(), Some(SshChannelEnd::Lost));
        assert!(begun.elapsed() < Duration::from_secs(5));
    });
}

#[test]
fn what_a_channel_was_given_before_its_end_arrives() {
    with_connection(|connection, _| {
        let file = std::env::temp_dir().join(format!("tako-last-words-{}", std::process::id()));
        let (channel, output) = run(connection, &format!("exec cat > {}", file.display()));
        until("it runs", || {
            output.open.load(Ordering::SeqCst).then_some(())
        });
        channel.send(b"last ".to_vec());
        channel.send(b"words".to_vec());
        channel.close();
        until("the words arrive", || {
            let text = std::fs::read(&file).unwrap_or_default();
            (text == b"last words").then_some(())
        });
        std::fs::remove_file(file).unwrap();
    });
}

#[test]
fn a_refused_login_says_what_the_server_would_take() {
    let only_keys = "KbdInteractiveAuthentication no";
    with_server("ed25519", "ed25519", only_keys, |server| {
        let key = |pem: String| host(server.port, &pem);
        let other = tako_core::ssh::ssh_new_key("other".to_string()).unwrap();
        let (connection, login) = open(key(other.pem), false);
        let (_channel, output) = run(&connection, "echo in");
        let methods = vec!["publickey".to_string()];
        assert_eq!(end_of(&login), SshEnd::Rejected { methods });
        assert_eq!(*output.end.lock().unwrap(), Some(SshChannelEnd::Lost));
        assert!(!login.ready.load(Ordering::SeqCst));

        let (_connection, login) = open(key("no key".to_string()), false);
        let end = end_of(&login);
        let unlocked = matches!(
            end,
            SshEnd::BadKey {
                encrypted: false,
                ..
            }
        );
        assert!(unlocked, "{end:?}");

        let (_connection, login) = open(key(server.client_key.clone()), true);
        assert_eq!(end_of(&login), SshEnd::HostKeyRefused);
    });
    let locked = TestServer::start_with_encrypted_client_key("secret");
    if let Some(server) = require_server(locked, "an encrypted key") {
        let (_connection, login) = open(host(server.port, &server.client_key), false);
        let end = end_of(&login);
        let locked = matches!(
            end,
            SshEnd::BadKey {
                encrypted: true,
                ..
            }
        );
        assert!(locked, "{end:?}");
    }
}

/// The user gets a different advice for each of these.
#[test]
fn an_unreachable_host_says_why() {
    let why = |host: SshHost| {
        let (_connection, login) = open(host, false);
        match end_of(&login) {
            SshEnd::Unreachable { why, detail } => {
                assert!(!detail.is_empty());
                why
            }
            other => panic!("{other:?}"),
        }
    };
    let nobody = free_port().unwrap();
    assert_eq!(why(host(nobody, "")), SshUnreachable::Refused);
    let nameless = SshHost {
        host: "no-such-host.invalid".to_string(),
        ..host(22, "")
    };
    assert_eq!(why(nameless), SshUnreachable::UnknownHost);

    // Takes the connection and never says a word.
    let silent = TcpListener::bind("127.0.0.1:0").unwrap();
    let mute = SshHost {
        timeout: 1,
        ..host(silent.local_addr().unwrap().port(), "")
    };
    assert_eq!(why(mute.clone()), SshUnreachable::TimedOut);

    let (connection, login) = open(SshHost { timeout: 0, ..mute }, false);
    std::thread::sleep(Duration::from_millis(100));
    connection.disconnect();
    assert_eq!(end_of(&login), SshEnd::Closed);
}

/// The user has changed their mind while the login still took its time.
#[test]
fn a_channel_closed_before_it_opens_starts_nothing() {
    with_connection(|connection, login| {
        let receipt = std::env::temp_dir().join(format!("tako-receipt-{}", std::process::id()));
        let touch = format!("exec touch {}", receipt.display());
        let (first, never) = run(connection, &touch);
        first.close();
        drop(run(connection, &touch));
        let (_second, printed) = run(connection, "echo done");
        assert_eq!(printed.end(), SshChannelEnd::Exited { status: 0 });
        assert_eq!(never.end(), SshChannelEnd::Closed);
        assert!(!never.open.load(Ordering::SeqCst));
        assert!(!receipt.exists(), "the server has run it");
        assert_eq!(*login.end.lock().unwrap(), None);

        // The same command does leave its receipt.
        let (_third, touched) = run(connection, &touch);
        assert_eq!(touched.end(), SshChannelEnd::Exited { status: 0 });
        std::fs::remove_file(receipt).unwrap();
    });
}
