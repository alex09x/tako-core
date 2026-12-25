/*
 * tako-core — Terminal engine
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako-core
 * SPDX-License-Identifier: MIT
 */

//! The questions of a server, with an `SshConnection`.

use std::sync::atomic::{AtomicBool, Ordering};

use tako_core::ssh::{
    SshChannel, SshChannelEnd, SshChannelEvents, SshConnection, SshConnectionEvents, SshEnd,
    SshHost,
};

use super::fixture::*;
use super::server::*;

/// What the host has heard, in one place for the connection and a channel.
#[derive(Default)]
struct Heard {
    asked: Mutex<Vec<Challenge>>,
    ready: AtomicBool,
    printed: Mutex<Vec<u8>>,
    channel: Mutex<Option<SshChannelEnd>>,
    end: Mutex<Option<SshEnd>>,
}

struct Ears(Arc<Heard>);

impl SshConnectionEvents for Ears {
    fn on_host_key(&self, _algorithm: String, _fingerprint: String) -> bool {
        true
    }
    fn on_keyboard_interactive(
        &self,
        id: u64,
        name: String,
        instructions: String,
        prompts: Vec<SshPrompt>,
    ) {
        self.0.asked.lock().unwrap().push(Challenge {
            id,
            name,
            instructions,
            prompts,
        });
    }
    fn on_ready(&self) {
        self.0.ready.store(true, Ordering::SeqCst);
    }
    fn on_closed(&self, end: SshEnd) {
        *self.0.end.lock().unwrap() = Some(end);
    }
}

impl SshChannelEvents for Ears {
    fn on_open(&self) {}
    fn on_data(&self, data: Vec<u8>) {
        self.0.printed.lock().unwrap().extend(data);
    }
    fn on_diagnostics(&self, _data: Vec<u8>) {}
    fn on_closed(&self, end: SshChannelEnd) {
        *self.0.channel.lock().unwrap() = Some(end);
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

/// Logs in with the password. A shell is ordered at once, long before anybody
/// has answered the questions.
fn log_in(server: &Fixture) -> (Arc<SshConnection>, Arc<SshChannel>, Arc<Heard>) {
    let heard = Arc::new(Heard::default());
    let host = SshHost {
        host: "127.0.0.1".to_string(),
        port: server.port,
        username: GOOD_USER.to_string(),
        auth: password(GOOD_PASSWORD),
        timeout: 10,
        keepalive: 0,
    };
    let connection = SshConnection::open(host, Box::new(Ears(heard.clone())));
    let ears = Box::new(Ears(heard.clone()));
    let shell = connection.shell("xterm".to_string(), 80, 24, ears);
    (connection, shell, heard)
}

fn asked(heard: &Heard, round: usize) -> Challenge {
    until("the server asks", || {
        heard.asked.lock().unwrap().get(round).cloned()
    })
}

#[test]
fn a_channel_waits_for_the_answers() {
    let server = Fixture::start(Policy::PasswordThenKeyboardInteractive(TWO_ROUNDS));
    let (connection, _shell, heard) = log_in(&server);
    let first = asked(&heard, 0);
    assert_eq!(first.prompts[0].prompt, "Verification code: ");
    connection.answer_keyboard_interactive(first.id, vec![CODE.to_string()]);
    let second = asked(&heard, 1);
    // An answer to the round before must not become one to this.
    connection.answer_keyboard_interactive(first.id, vec!["late".to_string()]);
    assert!(!heard.ready.load(Ordering::SeqCst));
    connection.answer_keyboard_interactive(second.id, vec![NEXT_CODE.to_string()]);
    until("the shell greets", || {
        let printed = heard.printed.lock().unwrap();
        String::from_utf8_lossy(&printed)
            .contains(GREETING)
            .then_some(())
    });
    assert!(heard.ready.load(Ordering::SeqCst));
}

#[test]
fn without_answers_there_is_no_login() {
    let server = Fixture::start(Policy::PasswordThenKeyboardInteractive(ONE_PROMPT));
    let ends = |act: &dyn Fn(&SshConnection, u64)| {
        let (connection, _shell, heard) = log_in(&server);
        act(&connection, asked(&heard, 0).id);
        let end = until("the connection ends", || heard.end.lock().unwrap().clone());
        let channel = heard.channel.lock().unwrap().clone();
        assert_eq!(channel, Some(SshChannelEnd::Lost));
        end
    };
    let canceled = ends(&|connection, id| connection.cancel_keyboard_interactive(id));
    assert_eq!(canceled, SshEnd::Canceled);
    let short = ends(&|connection, id| connection.answer_keyboard_interactive(id, Vec::new()));
    assert_eq!(short, SshEnd::Canceled);
    let left = ends(&|connection, _| connection.disconnect());
    assert_eq!(left, SshEnd::Closed);
    let wrong = ends(&|connection, id| {
        connection.answer_keyboard_interactive(id, vec!["000000".to_string()]);
    });
    assert!(matches!(wrong, SshEnd::Rejected { .. }), "{wrong:?}");
    assert!(!server.served.load(Ordering::SeqCst));
}

/// A question can stay open for minutes. Until then a channel is only an order.
#[test]
fn a_channel_can_be_closed_during_a_question() {
    let server = Fixture::start(Policy::PasswordThenKeyboardInteractive(ONE_PROMPT));
    let (connection, first, heard) = log_in(&server);
    let other = Arc::new(Heard::default());
    let ears = Box::new(Ears(other.clone()));
    let _second = connection.shell("xterm".to_string(), 80, 24, ears);
    let question = asked(&heard, 0);
    first.close();
    let end = until("the first one ends", || {
        heard.channel.lock().unwrap().clone()
    });
    assert_eq!(end, SshChannelEnd::Closed);
    assert_eq!(*other.channel.lock().unwrap(), None);
    connection.answer_keyboard_interactive(question.id, vec![CODE.to_string()]);
    until("the second one greets", || {
        let printed = other.printed.lock().unwrap();
        String::from_utf8_lossy(&printed)
            .contains(GREETING)
            .then_some(())
    });
    assert!(heard.printed.lock().unwrap().is_empty());
}

/// The user is still looking for the phone with the codes.
#[test]
fn a_server_that_leaves_during_a_question_ends_the_connection() {
    let server = Fixture::start(Policy::PasswordThenKeyboardInteractive(ONE_PROMPT));
    let (_connection, _shell, heard) = log_in(&server);
    asked(&heard, 0);
    drop(server);
    let end = until("the connection ends", || heard.end.lock().unwrap().clone());
    assert!(matches!(end, SshEnd::Lost { .. }), "{end:?}");
}
