// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

//! Connections that break anywhere, and clients that send rubbish. A run
//! prints its seed; TAKO_CHAOS_SEED repeats it and TAKO_CHAOS_ROUNDS makes
//! it longer.
use super::peer::*;
use super::*;
use std::time::Instant;

struct Dice(u64);

impl Dice {
    fn new() -> Self {
        let own = || std::process::id().into();
        let seed = setting("TAKO_CHAOS_SEED").unwrap_or_else(own);
        println!("TAKO_CHAOS_SEED={seed}");
        Self(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1)
    }

    /// A number below `n` (xorshift).
    fn roll(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 16) as usize % n
    }
}

fn setting(name: &str) -> Option<u64> {
    std::env::var(name).ok()?.parse().ok()
}

fn rounds(default: u64) -> u64 {
    setting("TAKO_CHAOS_ROUNDS").unwrap_or(default)
}

/// Writes a frame in pieces, as a bad network delivers it.
fn dribble(s: &mut UnixStream, bytes: &[u8], dice: &mut Dice) -> std::io::Result<()> {
    let mut rest = bytes;
    while !rest.is_empty() {
        let (now, later) = rest.split_at(1 + dice.roll(rest.len()));
        s.write_all(now)?;
        rest = later;
    }
    Ok(())
}

/// The next frame, if it begins within a moment.
fn soon(s: &mut UnixStream) -> Option<(u32, u8, Vec<u8>)> {
    let mut head = [0; 12];
    s.set_read_timeout(Some(Duration::from_millis(20))).unwrap();
    let first = s.read_exact(&mut head[..1]);
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    first.ok()?;
    s.read_exact(&mut head[1..]).unwrap();
    let at = |i: usize| u32::from_be_bytes(head[i..i + 4].try_into().unwrap());
    let mut data = vec![0; at(8) as usize];
    s.read_exact(&mut data).unwrap();
    Some((at(4), head[3], data))
}

fn packet(stream: u32, kind: u8, data: &[u8]) -> Vec<u8> {
    let mut out = vec![b'T', b'R', b'1', kind];
    out.extend(stream.to_be_bytes());
    out.extend((data.len() as u32).to_be_bytes());
    out.extend(data);
    out
}

/// What the client keeps between its connections.
#[derive(Default)]
struct Memory {
    epoch: Option<Value>,
    /// The next output byte it needs, and the output it has.
    offset: u64,
    screen: Vec<u8>,
    /// Everything it ever wanted to type, from input offset 0.
    typed: Vec<u8>,
}

#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn connections_lost_anywhere_lose_and_repeat_nothing() {
    let f = Fixture::new();
    let id = echo(&f, "one");
    let mut dice = Dice::new();
    let mut me = Memory::default();
    let (mut lines, mut cuts) = (0, 0);
    let mut begin = 0;
    for round in 0..rounds(60) {
        let mut p = Peer::new(&f);
        let mut params = json!({"name":"one","sessionId":id,"accepted":true,
            "size":{"rows":24,"columns":80}});
        if let Some(epoch) = &me.epoch {
            params["resume"] = json!({"epoch":epoch,"outputOffset":me.offset.to_string()});
        }
        let request = json!({"jsonrpc":"2.0","id":9,"method":"session.attach","params":params});
        let request = packet(1, 0, request.to_string().as_bytes());
        // Sometimes the request itself does not get through whole. Later the
        // server may have taken it, and the reply with the new epoch is lost.
        if round > 0 && dice.roll(8) == 0 {
            let cut = dice.roll(request.len());
            let _ = p.s.write_all(&request[..cut]);
            continue;
        }
        dribble(&mut p.s, &request, &mut dice).unwrap();
        let reply = p.take(|(s, kind, _)| *s == 1 && *kind == 0);
        let reply: Value = serde_json::from_slice(&reply).unwrap();
        let reply = &reply["result"];
        assert!(reply["epoch"].is_string(), "round {round}: {reply}");
        if me.epoch.is_some() {
            assert_eq!(reply["sameWriter"], true, "round {round}");
            assert_eq!(reply["restore"], "delta", "round {round}");
        }
        let start = number(&p.event(1, "session.ready")["offset"]);
        let missed = p.pending(1);
        if me.epoch.is_none() {
            (me.offset, begin) = (start, start);
        } else {
            me.screen.extend(&missed);
            me.offset += missed.len() as u64;
            assert_eq!(me.offset, start, "round {round}");
        }
        me.epoch = Some(reply["epoch"].clone());
        // What did not arrive goes out again, then something new.
        let taken = number(&reply["inputOffset"]) as usize;
        assert!(taken <= me.typed.len(), "round {round}");
        for _ in 0..dice.roll(40) {
            me.typed.extend(format!("line {lines}\n").bytes());
            lines += 1;
        }
        let send = packet(1, 1, &me.typed[taken..]);
        let broken = dice.roll(3) == 0;
        let cut = if broken {
            dice.roll(send.len())
        } else {
            send.len()
        };
        dribble(&mut p.s, &send[..cut], &mut dice).unwrap();
        cuts += usize::from(broken);
        // Reads a part of the answers and is gone, in the middle of one or not.
        for _ in 0..dice.roll(6) {
            let Some((stream, kind, data)) = soon(&mut p.s) else {
                break;
            };
            if (stream, kind) == (1, 2) {
                me.offset += data.len() as u64;
                me.screen.extend(data);
            }
        }
    }
    // The last connection stays until everything has been answered.
    let mut p = Peer::new(&f);
    let resume = json!({"epoch":me.epoch,"outputOffset":me.offset.to_string()});
    let params = json!({"name":"one","sessionId":id,"accepted":true,"resume":resume,
        "size":{"rows":24,"columns":80}});
    let reply = p.ok(1, "session.attach", params);
    assert_eq!(reply["restore"], "delta");
    p.event(1, "session.ready");
    me.typed.extend(b"the end\n");
    let taken = number(&reply["inputOffset"]) as usize;
    p.input(1, &me.typed[taken..]);
    me.screen.extend(p.output(1, "<the end>\r\n"));
    let mut want: String = (0..lines).map(|n| format!("<line {n}>\r\n")).collect();
    want.push_str("<the end>\r\n");
    let got = String::from_utf8(me.screen).unwrap();
    let same = got.bytes().zip(want.bytes()).take_while(|(a, b)| a == b);
    let at = same.count();
    let near = |s: &str| s[at.min(s.len())..].chars().take(60).collect::<String>();
    assert!(
        got == want,
        "byte {at}: {:?} for {:?}",
        near(&got),
        near(&want)
    );
    println!("{lines} lines, {cuts} broken inputs, output from {begin}");
}

#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn rubbish_ends_its_own_connection_and_no_other() {
    let f = Fixture::new();
    let id = echo(&f, "one");
    let spare = echo(&f, "two");
    let mut dice = Dice::new();
    let mut good = Peer::new(&f);
    good.ok(1, "session.attach", json!({"name":"one","size":SIZE}));
    good.event(1, "session.ready");
    let hello = json!({"jsonrpc":"2.0","id":1,"method":"hello",
        "params":{"version":1,"features":ALL}});
    let hello = packet(0, 0, hello.to_string().as_bytes());
    let methods = [
        "session.attach",
        "session.view",
        "session.info",
        "session.terminal",
        "layout.set",
        "metadata.apply",
        "metadata.watch",
        "nothing",
    ];
    let odd = [
        json!(null),
        json!(-1),
        json!("\u{1b}[c"),
        json!([[[[]]]]),
        json!({"rows":1e99}),
        json!(u64::MAX),
        json!("one"),
        json!(id),
    ];
    for round in 0..rounds(150) {
        let mut s = UnixStream::connect(f.0.join("run/broker.sock")).unwrap();
        // macOS refuses this once the server has hung up.
        s.set_read_timeout(Some(Duration::from_millis(30))).unwrap();
        let mut bytes = Vec::new();
        if dice.roll(6) > 0 {
            bytes.extend(&hello);
        }
        // Half of them get as far as an open stream of a session to spoil.
        let method = ["session.attach", "session.view"][dice.roll(2)];
        let open = json!({"jsonrpc":"2.0","id":99,"method":method,"params":{
            "name":"two","sessionId":spare,"takeover":true,"size":SIZE}});
        let inside = dice.roll(2) == 0;
        if inside {
            bytes.extend(packet(1, 0, open.to_string().as_bytes()));
        }
        let begun = bytes.len();
        for n in 0..1 + dice.roll(5) as u32 {
            let mut params = json!({});
            for key in [
                "name",
                "sessionId",
                "size",
                "resume",
                "modes",
                "terminal",
                "lease",
                "scope",
                "changes",
                "keys",
                "since",
                "base",
                "layout",
            ] {
                if dice.roll(2) == 0 {
                    params[key] = odd[dice.roll(odd.len())].clone();
                }
            }
            let method = methods[dice.roll(methods.len())];
            let call = json!({"jsonrpc":"2.0","id":n + 2,"method":method,"params":params});
            let kind = [0, 0, 0, 1, 2, 3, 4, 77][dice.roll(8)];
            bytes.extend(packet(
                dice.roll(3) as u32,
                kind,
                call.to_string().as_bytes(),
            ));
        }
        for _ in 0..dice.roll(4) {
            let from = if inside { begun } else { 0 };
            let at = from + dice.roll(bytes.len() - from);
            bytes[at] = dice.roll(256) as u8;
        }
        // The server may hang up before it has read everything.
        let _ = dribble(&mut s, &bytes, &mut dice);
        // It gives up on a client that has gone, so most of them wait until
        // it has hung up or has nothing more to say.
        if dice.roll(4) > 0 {
            let mut answers = [0; 8192];
            while s.read(&mut answers).is_ok_and(|n| n > 0) {}
        }
        drop(s);
        if round % 10 == 0 {
            // A valid takeover or close cannot come out of this by chance:
            // the one real client has to be served as before.
            let line = format!("still {round}");
            good.input(1, format!("{line}\n").as_bytes());
            let asked = Instant::now();
            good.output(1, &format!("<{line}>"));
            assert!(asked.elapsed() < Duration::from_secs(5), "round {round}");
        }
    }
    let mut p = Peer::new(&f);
    let row = p.ok(0, "session.info", json!({"name":"one"}));
    assert_eq!(
        (&row["sessionId"], &row["writer"]),
        (&json!(id), &json!(true))
    );
    // The spoiled session still takes a client and answers it.
    let back = json!({"name":"two","sessionId":spare,"takeover":true,"size":SIZE});
    p.ok(1, "session.attach", back);
    p.event(1, "session.ready");
    p.input(1, b"\nstill here\n");
    p.output(1, "<still here>");
}
