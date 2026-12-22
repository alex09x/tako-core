/*
 * tako-session — session runtime for Tako
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako-core
 * SPDX-License-Identifier: MIT
 */

//! Protocol 4 requests against a private daemon.

use super::{Dir, Peer};
use tako_session::ipc::{Attach, Attached, End, Resize, Status, Tag, Verdict, decode_offset};

/// Starts a detached session that runs `script`.
pub fn start(dir: &Dir, name: &str, options: &[&str], script: &str) {
    let mut args = vec!["attach", "--create-only"];
    args.extend(options);
    args.extend([name, "/bin/sh", "-c", script]);
    let out = dir.run(&args);
    assert!(out.status.success(), "{out:?}");
}

pub fn request(rows: u16, cols: u16, flags: u8) -> Attach {
    Attach {
        size: Resize {
            rows,
            cols,
            xpixel: 0,
            ypixel: 0,
        },
        flags,
        id: [0; 16],
        epoch: 0,
        output: 0,
        modes: None,
        persona: Vec::new(),
    }
}

pub fn attach(p: &mut Peer, req: &Attach) -> Attached {
    p.send(Tag::ATTACH, &req.encode());
    let attached = Attached::decode(&p.expect(Tag::ATTACHED)).unwrap();
    // Every connection is shown the live output. What came before the answer
    // is not part of the stream: the restore has it.
    p.output.clear();
    attached
}

pub fn ready(p: &mut Peer) -> u64 {
    decode_offset(&p.expect(Tag::READY)).unwrap()
}

/// Attaches on a new connection; returns it with the offset after the restore.
pub fn join(dir: &Dir, name: &str, req: &Attach) -> (Peer, Attached, u64) {
    let mut p = Peer::connect(&dir.socket(name));
    let attached = attach(&mut p, req);
    assert_eq!(attached.verdict, Verdict::Accepted);
    let offset = ready(&mut p);
    (p, attached, offset)
}

pub fn status(dir: &Dir, name: &str) -> Status {
    let mut p = Peer::connect(&dir.socket(name));
    p.send(Tag::STATUS, b"");
    Status::decode(&p.expect(Tag::STATUS)).unwrap()
}

pub fn end(p: &mut Peer) -> End {
    End::decode(&p.expect(Tag::END)).unwrap()
}
