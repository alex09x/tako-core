/*
 * tako-core — remote terminal sessions
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako-core
 * SPDX-License-Identifier: MIT
 */

use super::*;
use serde_json::Value;
use std::sync::{Mutex, OnceLock};

/// The connection goes on after a session, and ssh can be heard again.
#[test]
fn ssh_is_quiet_while_a_session_is_shown() {
    static MESSAGES: OnceLock<Messages> = OnceLock::new();
    static SEEN: Mutex<Vec<bool>> = Mutex::new(Vec::new());
    let _own = crate::tests::TERMINAL.lock();
    // It has written its answers before it is asked.
    let answers = std::env::temp_dir().join(format!("tako-answers-{}", std::process::id()));
    let mut file = std::fs::File::create(&answers).unwrap();
    for stream in [1, 2] {
        let attached = Ok(json!({"attached":"one"}));
        let attached = Frame::reply(stream, &json!(stream), attached);
        attached.write(&mut file).unwrap();
        Frame::packet(stream, END, &[0]).write(&mut file).unwrap();
    }
    let mut ssh = Command::new("/bin/sh");
    ssh.args(["-c", "cat \"$0\"; cat > /dev/null"])
        .arg(&answers);
    let (stream, mut carrier) = Carrier::start(ssh, false).unwrap();
    carrier.one_terminal = true;
    let messages = carrier.messages.clone();
    assert!(MESSAGES.set(messages.clone()).is_ok());
    let look = |_: &Value| SEEN.lock().unwrap().push(MESSAGES.get().unwrap().quiet());
    let mut c = Client::over(stream, Some(carrier)).with_signals(look);
    c.run_program(json!({})).unwrap();
    assert!(!messages.quiet());
    c.attach("one").unwrap();
    assert!(!messages.quiet());
    assert_eq!(*SEEN.lock().unwrap(), [true, true]);
    std::fs::remove_file(answers).unwrap();
}
