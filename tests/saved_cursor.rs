/*
 * tako — Terminal emulator
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako
 * SPDX-License-Identifier: MIT
 */

//! DECSC and DECRC (`ESC 7`, `ESC 8`), `CSI s` and `CSI u`, mode 1048, and
//! what entering and leaving the alternate screen (1049) saves and restores.

use tako_core::grid::Color;
use tako_core::terminal::Terminal;

fn terminal(cols: usize, rows: usize, input: &str) -> Terminal {
    let mut t = Terminal::new(cols, rows);
    t.feed(input.as_bytes());
    t
}

fn restored(t: &Terminal) -> Terminal {
    let grid = t.active_grid();
    let mut next = Terminal::new(grid.cols(), grid.rows());
    next.feed(&t.replay_state());
    next
}

fn imported(t: &Terminal, version: u32) -> Terminal {
    let mut next = Terminal::new(1, 1);
    let blob = t.export_checkpoint_version(version, 0).unwrap();
    next.import_checkpoint(&blob).unwrap();
    next
}

/// A full-screen program that saves the cursor for itself, or resets the
/// terminal, leaves the one the shell's screen gets back alone.
#[test]
fn each_screen_has_its_own() {
    for inside in ["\x1b[3;3H\x1b7", "\x1b[3;3H\x1b[s", "\x1b[!p"] {
        let t = terminal(10, 5, &format!("$ vim\x1b[?1049h{inside}"));
        for mut t in [restored(&t), imported(&t, 8), imported(&t, 7), t] {
            t.feed(b"\x1b[?1049l");
            assert_eq!(t.cursor(), (0, 5), "{inside:?}");
        }
    }
    // Nor does the shell's screen change the other one.
    let t = terminal(10, 5, "\x1b[?47h\x1b[3;3H\x1b7\x1b[?47l\x1b[2;2H\x1b7");
    for mut t in [restored(&t), imported(&t, 8), t] {
        t.feed(b"\x1b[H\x1b8");
        assert_eq!(t.cursor(), (1, 1));
    }
    let mut t = terminal(
        10,
        5,
        "\x1b[?47h\x1b[3;3H\x1b7\x1b[?47l\x1b[2;2H\x1b7\x1b[?47h",
    );
    t.feed(b"\x1b8");
    assert_eq!(t.cursor(), (2, 2));
}

/// Older checkpoints have one for both screens. It is the one that puts the
/// shell's prompt back in its place.
#[test]
fn an_older_checkpoint_keeps_the_one_the_shell_gets_back() {
    let t = terminal(10, 5, "$ vim\x1b[?1049h\x1b[3;3H\x1b7\x1b[H");
    let mut t = imported(&t, 7);
    t.feed(b"\x1b8");
    assert_eq!(t.cursor(), (0, 5));
    // Entered without saving one, there is only the program's.
    let t = terminal(10, 5, "$ less\x1b[?47h\x1b[3;3H\x1b7\x1b[H");
    let mut t = imported(&t, 7);
    t.feed(b"\x1b8");
    assert_eq!(t.cursor(), (2, 2));
}

#[test]
fn mode_1048_saves_and_restores() {
    let mut t = terminal(
        10,
        5,
        "\x1b[?1048$p\x1b[3;4H\x1b[31m\x1b[?1048h\x1b[H\x1b[m",
    );
    t.feed(b"\x1b[?1048$p\x1b[?1048lX");
    assert_eq!(t.take_output(), b"\x1b[?1048;2$y\x1b[?1048;1$y");
    assert_eq!(t.cursor(), (2, 4));
    assert_eq!(t.active_grid().get(2, 3).unwrap().fg, Color::Indexed(1));
}

/// Without a saved cursor it goes home with the defaults, and so it does
/// after a soft reset.
#[test]
fn nothing_saved_is_home() {
    let state = "\x1b[2;5r\x1b[?6h\x1b[3;4H\x1b[1;31m\x1b(0";
    for (saved, back) in [
        ("", "\x1b8"),
        ("", "\x1b[u"),
        ("", "\x1b[?1048l"),
        ("\x1b7\x1b[!p\x1b[3;4H\x1b[1;31m\x1b(0", "\x1b8"),
        ("\x1b[?1047h", "\x1b[?1049l"),
        // A full reset forgets the one of the other screen as well.
        ("\x1b[?47h\x1b[3;4H\x1b7\x1bc\x1b[?47h", "\x1b8"),
    ] {
        let mut t = terminal(10, 5, &format!("{state}{saved}{back}q"));
        let cell = *t.active_grid().get(0, 0).unwrap();
        assert_eq!(
            (cell.char, cell.fg),
            ('q', Color::Default),
            "{saved:?} {back:?}"
        );
        assert!(cell.attrs.is_empty(), "{saved:?} {back:?}");
        t.feed(b"\x1b[?6$p");
        assert_eq!(t.take_output(), b"\x1b[?6;2$y", "{saved:?} {back:?}");
    }
}

/// The underline is a part of the pen. A soft reset ends it as well.
#[test]
fn the_underline_is_saved_too() {
    let curly = "\x1b[4:3;58:5:1m";
    let look = |t: &Terminal| {
        let cell = t.active_grid().get(0, 0).unwrap();
        (cell.underline_style, cell.underline_color)
    };
    let t = terminal(10, 5, &format!("{curly}\x1b7\x1b[m"));
    for mut t in [restored(&t), imported(&t, 8), t] {
        t.feed(b"\x1b8X");
        assert_eq!(look(&t), (3, Color::Indexed(1)));
    }
    let t = terminal(10, 5, &format!("{curly}\x1b[!pX"));
    assert_eq!(look(&t), (0, Color::Default));
}

/// Upstream test: "Terminal: softReset saved cursor"
#[test]
fn a_soft_reset_forgets_it() {
    let mut t = terminal(10, 10, "\x1b[6;5H\x1b[1m\x1b7\x1b[!p\x1b8");
    assert_eq!(t.cursor(), (0, 0));
    t.feed(b"X");
    assert!(t.active_grid().get(0, 0).unwrap().attrs.is_empty());
}

/// Upstream test: "Terminal: mode 1049 enter resets pending wrap"
#[test]
fn a_full_screen_program_starts_without_a_due_wrap() {
    let mut t = terminal(5, 5, "ABCDE");
    assert!(t.pending_wrap());
    t.feed(b"\x1b[?1049h");
    assert!(!t.pending_wrap());
    t.feed(b"\x1b[?1049l");
    assert!(t.pending_wrap());
}

/// A client that attaches between a save and its restore gets the saved
/// cursor, with all that belongs to it. Its own screen stays as it is.
#[test]
fn a_restore_brings_it_back() {
    for (name, input) in [
        ("a position", "abc\r\ndef\x1b7\x1b[H"),
        ("a due wrap", "abc\r\n0123456789\x1b7\x1b[H"),
        (
            "a due wrap after a wide one",
            "01234567\u{4e16}\x1b7\x1b[4;1H",
        ),
        ("a due wrap on a blank", "0123456789\x1b7\x1b[2J\x1b[H"),
        (
            "a due wrap before a wide one",
            "0123456789\x1b7\x1b[H012345678\u{4e16}",
        ),
        ("the blank before a wide one", "012345678\u{4e16}\x1b[1;10H"),
        (
            "the live cursor before a wide one",
            "0123456789\x1b7\x1b[H012345678\u{4e16}\x1b8",
        ),
        (
            "pen and charsets",
            "\x1b[1;4:3;31;44m\x1b(0\x1b)A\x0e\x1b7\x1b[m\x1b(B\x0f",
        ),
        (
            "a pen of three colours",
            "\x1b[4;38;2;1;2;3m\x1b[48;2;4;5;6m\x1b[58;2;7;8;9m\x1b7\x1b[m",
        ),
        (
            "the origin mode",
            "\x1b[2;4r\x1b[?6h\x1b[2;3H\x1b7\x1b[?6l\x1b[H",
        ),
        (
            "the live cursor",
            "\x1b7\x1b[2;4r\x1b[?6h\x1b[2;3H\x1b[7m\x1b(0",
        ),
        ("history", "1\r\n2\r\n3\r\n4\r\n5\r\n6\x1b7\x1b[H"),
        ("both", "$ vim\x1b[?1049h\x1b[3Habc\x1b[31m\x1b7\x1b[H"),
    ] {
        let t = terminal(10, 5, input);
        for mut next in [restored(&t), imported(&t, 8)] {
            let mut t = imported(&t, 8);
            assert_eq!(next.dump_text(), t.dump_text(), "{name}");
            for back in ["q#", "\x1b8q#", "\x1b8\x1b[Hq#", "\x1b[?1049lq#"] {
                for t in [&mut t, &mut next] {
                    t.feed(back.as_bytes());
                }
                assert_eq!(next.dump_text(), t.dump_text(), "{name} {back:?}");
                assert_eq!(next.cursor(), t.cursor(), "{name} {back:?}");
                let grids = (t.active_grid(), next.active_grid());
                for row in 0..5 {
                    let cells = (grids.0.row_cells(row), grids.1.row_cells(row));
                    assert_eq!(cells.0, cells.1, "{name} {back:?} {row}");
                }
            }
        }
    }
}
