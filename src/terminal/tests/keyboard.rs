/*
 * tako — Terminal emulator core library
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako
 * SPDX-License-Identifier: MIT
 */

//! The flags of the kitty keyboard protocol, as programs set and read them.

use crate::terminal::Terminal;

/// The answer to `CSI ? u`.
fn flags(t: &mut Terminal) -> String {
    t.feed(b"\x1b[?u");
    String::from_utf8(t.take_output()).unwrap()
}

/// What a full-screen program asks for ends with its screen, even if it does
/// not clean up, and it does not see what the shell has asked for.
#[test]
fn each_screen_has_its_own_flags() {
    for (enter, leave) in [
        ("\x1b[?1049h", "\x1b[?1049l"),
        ("\x1b[?1047h", "\x1b[?1047l"),
        ("\x1b[?47h", "\x1b[?47l"),
    ] {
        let mut t = Terminal::new(10, 3);
        t.feed(b"\x1b[>5u");
        t.feed(enter.as_bytes());
        assert_eq!(flags(&mut t), "\x1b[?0u", "{enter:?}");
        t.feed(b"\x1b[>1u");
        assert_eq!(flags(&mut t), "\x1b[?1u", "{enter:?}");
        // To enter again changes nothing.
        t.feed(enter.as_bytes());
        assert_eq!(flags(&mut t), "\x1b[?1u", "{enter:?}");
        t.feed(leave.as_bytes());
        assert_eq!(flags(&mut t), "\x1b[?5u", "{leave:?}");
        t.feed(leave.as_bytes());
        assert_eq!(flags(&mut t), "\x1b[?5u", "{leave:?}");
    }
}

/// `CSI = flags ; mode u`.
#[test]
fn flags_are_replaced_added_or_taken_away() {
    let mut t = Terminal::new(10, 3);
    for (sequence, now) in [
        ("\x1b[=1u", 1),
        ("\x1b[=4;2u", 5),
        ("\x1b[=1;3u", 4),
        ("\x1b[=8u", 8),
        ("\x1b[=3;1u", 3),
        ("\x1b[>8u", 8),
        ("\x1b[=2;2u", 10),
        ("\x1b[<u", 3),
    ] {
        t.feed(sequence.as_bytes());
        assert_eq!(flags(&mut t), format!("\x1b[?{now}u"), "{sequence:?}");
    }
}
