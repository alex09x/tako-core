// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

use super::*;
use std::{
    sync::{Arc, Barrier},
    thread,
};

#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn status_is_in_the_snapshot_or_follows_it() {
    let f = Fixture::new();
    f.ok(&["session", "create", "one", "--", "/bin/cat"]);
    let connect = || {
        let mut s = UnixStream::connect(f.0.join("run/broker.sock")).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        rpc(&mut s, 0, "hello", json!({"version":1}));
        s
    };
    let mut client = connect();
    let mut sender = connect();
    for stream in 1..=50 {
        rpc(
            &mut sender,
            0,
            "session.signal",
            json!({"name":"one","status":"idle"}),
        );
        let start = Arc::new(Barrier::new(2));
        let release = start.clone();
        let update = thread::spawn(move || {
            release.wait();
            let result = rpc(
                &mut sender,
                0,
                "session.signal",
                json!({"name":"one","status":"working"}),
            );
            assert!(result["result"].is_object());
            sender
        });
        start.wait();
        let request = json!({"jsonrpc":"2.0","id":stream,"method":"session.attach",
            "params":{"name":"one","size":[24,0,80,0,0,0,0,0]}});
        frame(&mut client, stream, 0, request.to_string().as_bytes());
        let (n, kind, bytes) = receive(&mut client);
        assert_eq!((n, kind), (stream, 0));
        let reply: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(reply["id"], stream, "{reply}");
        assert_eq!(reply["result"]["attached"], "one", "{reply}");
        sender = update.join().unwrap();
        let mut seen = reply["result"]["signal"]["status"] == "working";
        frame(&mut client, stream, 4, &[]);
        loop {
            let (n, kind, data) = receive(&mut client);
            assert_eq!(n, stream);
            if kind == 4 {
                break;
            }
            if kind == 0 {
                let event: Value = serde_json::from_slice(&data).unwrap();
                seen |= event["params"]["status"] == "working";
            }
        }
        assert!(seen, "missing update on stream {stream}");
    }
}
