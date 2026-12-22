/*
 * tako-session — session runtime for Tako
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako-core
 * SPDX-License-Identifier: MIT
 */

//! A client that returns and keeps to the rules has the session's own
//! screen, whatever happened to its terminal, to the connection and to the
//! session. A run prints its seed; TAKO_CHAOS_SEED repeats it and
//! TAKO_CHAOS_ROUNDS makes it longer.

mod common;

use common::p4::{join, request, start, status};
use common::{Dir, Peer, wait_until};
use std::time::Duration;
use tako_core::terminal::Terminal;
use tako_session::ipc::{Attach, Attached, Tag, attach_flags as flag};

/// Prints what it is told to. After a `!` it starts the screen anew first, as
/// full-screen programs do when they hear of another size.
const DRAW: &str = r#"stty -echo; while read -r l; do
    [ "${l#!}" = "$l" ] || printf '\033[r\033[m\033[2J\033[H'
    printf '%b' "${l#!}"; done"#;
const SIZES: [(u16, u16); 4] = [(24, 80), (24, 40), (10, 80), (30, 100)];

struct Dice(u64);

impl Dice {
    /// A number below `n` (xorshift).
    fn roll(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 16) as usize % n
    }

    fn drawing(&mut self) -> String {
        let (row, column) = (1 + self.roll(30), 1 + self.roll(100));
        let color = 31 + self.roll(7);
        match self.roll(7) {
            0 => format!("\\0033[{row};{column}Hplace"),
            1 => format!("\\nline\\n\\0033[{color}mcolor\\0033[m"),
            2 => "wide ".repeat(8 + self.roll(40)),
            3 => format!("\\0033[{row};1H\\0033[K"),
            4 => format!("\\0033[1;{color}m"),
            // The next character goes to the next row.
            5 => format!("\\0033[{row};200H|"),
            _ => format!("\\0033[2;{}r\\0033[3;1Hregion", 4 + self.roll(6)),
        }
    }
}

fn setting(name: &str) -> Option<u64> {
    std::env::var(name).ok()?.parse().ok()
}

fn terminal((rows, cols): (u16, u16)) -> Terminal {
    Terminal::new(cols.into(), rows.into())
}

/// What the user sees: the cursor, then the rows with their colors.
fn picture(screen: &Terminal) -> Vec<String> {
    let cursor = (screen.cursor(), screen.pending_wrap());
    let mut rows = vec![format!("{cursor:?}")];
    for row in 0..screen.active_grid().rows() {
        let (mut text, mut style) = (String::new(), String::new());
        for cell in screen.viewport_row(row) {
            if matches!(cell.char, '\0' | ' ') {
                text.push(' ');
                continue;
            }
            let own = format!("{:?}{:?}", cell.fg, cell.attrs);
            if own != style {
                text.push_str(&own);
                style = own;
            }
            text.push(cell.char);
        }
        rows.push(text.trim_end().into());
    }
    rows
}

/// The user's terminal with the client that runs in it.
struct Client {
    screen: Terminal,
    size: (u16, u16),
    epoch: u64,
    /// The next byte of the output.
    offset: u64,
    /// The session knows every size this terminal has had.
    exact: bool,
}

impl Client {
    fn resize(&mut self, size: (u16, u16)) {
        self.screen.resize(size.1.into(), size.0.into());
        (self.size, self.exact) = (size, false);
    }

    fn show(&mut self, p: &mut Peer, count: usize) {
        self.screen.feed(&p.output[..count]);
        p.output.drain(..count);
        self.offset += count as u64;
    }

    fn show_up_to(&mut self, p: &mut Peer, offset: u64) {
        while self.offset < offset {
            p.next(Duration::from_millis(1));
            let missing = (offset - self.offset) as usize;
            self.show(p, missing.min(p.output.len()));
        }
    }
}

/// Attaches for a client that does not wait long for more than it has.
fn attach(dir: &Dir, req: &Attach) -> (Peer, Attached, u64) {
    let joined = join(dir, "s", req);
    let soon = Some(Duration::from_millis(2));
    joined.0.stream.set_read_timeout(soon).unwrap();
    joined
}

/// Has the program print something, and waits until it is there: a new
/// title comes last, which changes nothing on the screen.
fn draw(p: &mut Peer, anew: &str, what: &str, number: &mut u32) {
    *number += 1;
    let text = format!("{anew}{number}{what}\\0033]2;<{number}>\\0007\n");
    p.send(Tag::INPUT, text.as_bytes());
    let mark = format!("<{number}>\x07");
    while !String::from_utf8_lossy(&p.output).contains(&mark) {
        p.next(Duration::from_millis(1));
    }
}

fn check(name: &str, prologue: &str) {
    let seed = setting("TAKO_CHAOS_SEED").unwrap_or_else(|| std::process::id().into());
    println!("TAKO_CHAOS_SEED={seed}");
    let mut dice = Dice(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    let dir = Dir::new(name);
    start(&dir, "s", &[], &format!("printf '{prologue}'; {DRAW}"));
    let mut me = Client {
        screen: terminal(SIZES[0]),
        size: SIZES[0],
        epoch: 0,
        offset: 0,
        exact: false,
    };
    let (mut drawings, mut alone) = (0, false);
    let (mut deltas, mut full) = (0, 0);
    for round in 0..setting("TAKO_CHAOS_ROUNDS").unwrap_or(150) {
        let mut back = request(me.size.0, me.size.1, flag::RESUME);
        back.epoch = me.epoch;
        back.output = if me.exact { me.offset } else { u64::MAX };
        let (mut p, reply, offset) = attach(&dir, &back);
        assert_eq!(reply.same_writer, alone, "round {round}");
        if reply.delta {
            assert!(me.exact, "round {round}");
            deltas += 1;
            let missed = p.output.len();
            me.show(&mut p, missed);
            assert_eq!(me.offset, offset, "round {round}");
        } else {
            full += 1;
            me.screen = terminal(me.size);
            me.screen.feed(&std::mem::take(&mut p.output));
            me.offset = offset;
        }
        (me.epoch, me.exact, alone) = (reply.epoch, true, true);

        // Somebody who only watches is given the session's screen.
        let (viewer, _, now) = join(&dir, "s", &request(1, 1, flag::VIEW));
        let mut own = terminal(me.size);
        own.feed(&viewer.output);
        me.show_up_to(&mut p, now);
        let (mine, own) = (picture(&me.screen), picture(&own));
        let other = mine.iter().zip(&own).position(|(a, b)| a != b);
        assert!(
            other.is_none(),
            "round {round}, delta {}, line {other:?}:\n{mine:#?}\n{own:#?}",
            reply.delta
        );

        for _ in 0..dice.roll(4) {
            let mut anew = "";
            if dice.roll(3) == 0 {
                me.resize(SIZES[dice.roll(4)]);
                let size = request(me.size.0, me.size.1, 0).size;
                p.send(Tag::RESIZE, &size.encode());
                if dice.roll(3) == 0 {
                    break;
                }
                anew = "!";
            }
            // The session has the size when it takes what is typed after it.
            draw(&mut p, anew, &dice.drawing(), &mut drawings);
            let count = p.output.len();
            me.show(&mut p, count);
            me.exact = true;
        }
        if dice.roll(2) == 0 {
            // The answer to this comes when nobody is there, or never.
            let line = format!("{}\n", dice.drawing());
            p.send(Tag::INPUT, line.as_bytes());
        }
        drop(p);
        if dice.roll(5) == 0 {
            let size = SIZES[dice.roll(4)];
            let (mut other, _, _) = attach(&dir, &request(size.0, size.1, flag::TAKEOVER));
            if dice.roll(2) == 0 {
                draw(&mut other, "", &dice.drawing(), &mut drawings);
            }
            if dice.roll(2) == 0 {
                // The size this client will find is the one it knows.
                let size = request(me.size.0, me.size.1, 0).size;
                other.send(Tag::RESIZE, &size.encode());
            }
            drop(other);
            wait_until(Duration::from_secs(5), || !status(&dir, "s").writer);
            alone = false;
        }
        // Without a connection, or with one that is dead already.
        for _ in 0..dice.roll(6).saturating_sub(3) {
            me.resize(SIZES[dice.roll(4)]);
        }
    }
    println!("{deltas} deltas, {full} full restores, {drawings} drawings");
    assert!(deltas > 10 && full > 10, "{deltas} deltas, {full} full");
}

#[test]
fn a_returning_terminal_has_the_sessions_screen() {
    check("p4same", "");
}

#[test]
fn a_returning_terminal_has_the_sessions_alternate_screen() {
    check("p4alt", "\\033[?1049h");
}
