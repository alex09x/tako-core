/*
 * tako — Terminal emulator
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako
 * SPDX-License-Identifier: MIT
 */

// `CSI 3 J` erases the lines above the screen, as in xterm. `clear` sends it
// after `CSI 2 J`.

use tako_core::ffi::TakoCore;
use tako_core::terminal::Terminal;

/// Ten columns and three rows, with twelve lines and the prompt printed.
fn terminal() -> Terminal {
    let mut t = Terminal::new(10, 3);
    for n in 0..12 {
        t.feed(format!("line {n}\r\n").as_bytes());
    }
    t.feed(b"$ ");
    t
}

#[test]
fn the_history_goes_and_the_screen_stays() {
    for erase in ["\x1b[3J", "\x1b[?3J"] {
        let mut t = terminal();
        t.feed(b"\x1b[31m");
        assert_eq!(t.active_grid().scrollback_len(), 10);
        let (screen, cursor) = (t.plain_string(), t.cursor());
        let line = t.active_grid().first_retained_line() + 10;
        t.feed(erase.as_bytes());
        assert_eq!(t.active_grid().scrollback_len(), 0, "{erase:?}");
        assert_eq!((t.plain_string(), t.cursor()), (screen, cursor));
        // The lines keep their numbers.
        assert_eq!(t.active_grid().first_retained_line(), line);
        // The history goes on.
        t.feed(b"ls\r\nx\r\ny");
        assert_eq!(t.active_grid().scrollback_len(), 2);
        assert_eq!(t.buffer_text(), "line 10\nline 11\n$ ls\nx\ny\n");
    }
}

#[test]
fn a_line_that_began_there_begins_on_the_screen() {
    let mut t = Terminal::new(5, 2);
    t.feed(b"abcdefghijklm");
    assert!(t.active_grid().is_line_wrapped(0));
    t.feed(b"\x1b[3J");
    assert!(!t.active_grid().is_line_wrapped(0));
    assert_eq!(t.buffer_text(), "fghijklm\n");
}

#[test]
fn clear_leaves_nothing() {
    let mut t = terminal();
    t.feed(b"\x1b[H\x1b[2J\x1b[3J");
    assert_eq!(t.buffer_text().trim_end(), "");
    assert_eq!(t.cursor(), (0, 0));
}

/// Someone who reads back is at the screen again, and sees what comes next.
#[test]
fn nobody_reads_what_is_gone() {
    let mut t = terminal();
    t.scroll_viewport_up(6);
    t.feed(b"\x1b[3J");
    assert_eq!((t.viewport_offset(), t.scroll_position()), (0, 1.0));
    t.feed(b"\r\nnext\r\nnext");
    assert_eq!(t.viewport_offset(), 0);
}

/// A view asks how long the history is when rows have changed.
#[test]
fn the_host_draws_again() {
    let core = TakoCore::new(10, 3);
    core.feed(b"1\r\n2\r\n3\r\n4\r\n5".to_vec());
    let frame = core.render_frame_delta(0);
    core.feed(b"\x1b[3J".to_vec());
    let next = core.render_frame_delta(frame.frame_version);
    assert_eq!(next.row_indices, [0, 1, 2]);
    assert_eq!(core.scrollback_len(), 0);
}

/// It has no history of its own.
#[test]
fn a_program_on_the_alternate_screen_leaves_that_of_the_shell() {
    let mut t = terminal();
    t.feed(b"\x1b[?1049h\x1b[Hprogram\x1b[3J");
    assert_eq!(t.plain_string(), "program");
    t.feed(b"\x1b[?1049l");
    assert_eq!(t.active_grid().scrollback_len(), 10);
}
