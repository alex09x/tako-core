/*
 * tako — Terminal emulator
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako
 * SPDX-License-Identifier: MIT
 */

//! `Terminal::replay_state` written to an empty terminal of the same size
//! restores what the source shows.

use tako_core::terminal::{HistoryFormat, ScreenBuffer, Terminal};

fn source(cols: usize, rows: usize, bytes: &[u8]) -> Terminal {
    let mut t = Terminal::new(cols, rows);
    t.feed(bytes);
    t
}

fn replayed(src: &Terminal) -> Terminal {
    let grid = src.active_grid();
    let mut t = Terminal::new(grid.cols(), grid.rows());
    t.feed(&src.replay_state());
    t
}

/// Each visible row as (text, styles per cell).
fn screen(t: &Terminal) -> Vec<(String, Vec<String>)> {
    (0..t.active_grid().rows())
        .map(|r| {
            let cells = t.viewport_row(r);
            let text: String = cells
                .iter()
                .map(|c| if c.char == '\0' { ' ' } else { c.char })
                .collect();
            let styles = cells
                .iter()
                .map(|c| format!("{:?}{:?}{:?}", c.fg, c.bg, c.attrs))
                .collect();
            (text.trim_end().to_string(), styles)
        })
        .collect()
}

fn assert_same(src: &Terminal, dst: &Terminal) {
    assert_eq!(screen(dst), screen(src), "screen");
    assert_eq!(dst.cursor(), src.cursor(), "cursor");
    assert_eq!(dst.pending_wrap(), src.pending_wrap(), "pending wrap");
    assert_eq!(
        dst.cursor_visible(),
        src.cursor_visible(),
        "cursor visibility"
    );
    assert_eq!(dst.title(), src.title(), "title");
    assert_eq!(
        dst.working_directory(),
        src.working_directory(),
        "working directory"
    );
    assert_eq!(dst.active_screen(), src.active_screen(), "active screen");
}

#[test]
fn styled_text_and_cursor_come_back() {
    let src = source(20, 5, b"plain \x1b[1;31mbold red\x1b[0m \x1b[48;5;100mbg\x1b[0m\r\n\x1b[4:3mcurly\x1b[0m x\x1b[2;3H");
    assert_same(&src, &replayed(&src));
}

#[test]
fn soft_wrapped_lines_rewrap_at_the_same_width() {
    let src = source(10, 5, b"0123456789abcdefghij-wraps\r\nnext");
    let dst = replayed(&src);
    assert_same(&src, &dst);
    assert!(
        dst.viewport_line_wrapped(1),
        "the continuation stays a soft wrap"
    );
}

/// A blank just past the right edge, or a row erased after the wrap: there
/// is nothing to show in it, and what follows still comes one row later.
#[test]
fn a_blank_row_that_continues_another_keeps_its_place() {
    for bytes in [
        &b"0123456789 \r\nnext"[..],
        b"0123456789ab\x1b[2K\r\nnext",
        b"\x1b[?1049h0123456789 \r\nnext",
        b"0123456789 \x1b[?1049hframe\x1b[?1049l\r\nnext",
    ] {
        let src = source(10, 5, bytes);
        assert_same(&src, &replayed(&src));
    }
    // Below the cursor and the text as well.
    let src = source(10, 5, b"0123456789ab\x1b[2K\x1b[H");
    assert!(src.viewport_line_wrapped(1) && replayed(&src).viewport_line_wrapped(1));
    let text = |t: &Terminal| String::from_utf8(t.history(HistoryFormat::Plain)).unwrap();
    let src = source(10, 2, b"0123456789 \r\nnext\r\nlast\r\n");
    assert_eq!(text(&src), "0123456789\n\nnext\nlast");
    assert_eq!(text(&replayed(&src)), text(&src));
}

/// A space can have a combining mark. It is no blank then.
#[test]
fn an_accent_on_a_space_comes_back() {
    let text = "a \u{301}b \u{301}\r\n \u{301}";
    let src = source(10, 3, text.as_bytes());
    assert_eq!(replayed(&src).dump_text(), src.dump_text());
    let plain = String::from_utf8(src.history(HistoryFormat::Plain)).unwrap();
    assert_eq!(plain, text.replace('\r', ""));
}

/// Rows of one line in the history and on the screen stay one line. If the
/// history has some of it at another width, at least the screen is the same.
#[test]
fn a_line_that_begins_in_the_history_comes_back() {
    let line: Vec<u8> = (b'!'..=b'~').take(70).collect();
    let mut src = source(20, 3, &line);
    for cols in [20, 15] {
        src.resize(cols, 3);
        let dst = replayed(&src);
        assert_same(&src, &dst);
        assert!(dst.viewport_line_wrapped(0), "{cols}");
    }
    // With the cursor above the last row the history is left as it is.
    src.feed(b"\x1b[H");
    src.resize(20, 3);
    assert_eq!(src.active_grid().scrollback_line(0).unwrap().len(), 15);
    assert_same(&src, &replayed(&src));
}

#[test]
fn scrollback_comes_back_before_the_screen() {
    let lines: Vec<u8> = (0..12)
        .flat_map(|i| format!("line {i}\r\n").into_bytes())
        .collect();
    let src = source(20, 4, &lines);
    assert!(src.active_grid().scrollback_len() > 0);
    let dst = replayed(&src);
    assert_same(&src, &dst);
    let history = String::from_utf8(dst.history(HistoryFormat::Plain)).unwrap();
    assert!(
        history.contains("line 0") && history.contains("line 11"),
        "{history}"
    );
}

#[test]
fn modes_region_keyboard_and_cursor_style_come_back() {
    let src = source(
        30,
        8,
        b"\x1b[?1h\x1b[?2004h\x1b[?1002h\x1b[?1006h\x1b[?1004h\x1b[2;6r\x1b[>5u\x1b[6 q\x1b[?25l\x1b[3;4Hhi",
    );
    let dst = replayed(&src);
    assert_same(&src, &dst);
    let (m, n) = (src.modes(), dst.modes());
    assert_eq!(
        (
            n.cursor_key_app_mode,
            n.bracketed_paste,
            n.mouse_sgr,
            n.focus_events
        ),
        (
            m.cursor_key_app_mode,
            m.bracketed_paste,
            m.mouse_sgr,
            m.focus_events
        )
    );
    assert_eq!(n.mouse_tracking, m.mouse_tracking);
    assert_eq!(dst.kitty_keyboard_flags(), 5);
    assert_eq!(dst.cursor_style(), src.cursor_style());
}

#[test]
fn the_alternate_screen_comes_back_active() {
    let src = source(20, 5, b"shell\r\n\x1b[?1049h\x1b[Htop row\x1b[3;1Hthird");
    assert_eq!(src.active_screen(), ScreenBuffer::Alternate);
    assert_same(&src, &replayed(&src));
}

#[test]
fn a_pending_wrap_survives() {
    let src = source(10, 3, b"0123456789");
    assert!(src.pending_wrap());
    let mut dst = replayed(&src);
    assert_same(&src, &dst);
    dst.feed(b"X");
    assert_eq!(
        screen(&dst)[1].0,
        "X",
        "the next character wraps as it would have"
    );
}

#[test]
fn title_working_directory_and_colour_overrides_come_back() {
    let src = source(
        20,
        3,
        b"\x1b]2;my title\x07\x1b]7;file://host/tmp\x1b\\\x1b]11;rgb:10/20/30\x1b\\text",
    );
    let dst = replayed(&src);
    assert_same(&src, &dst);
    assert_eq!(dst.default_colors().1, Some((0x10, 0x20, 0x30)));
}

#[test]
fn every_history_line_survives_including_the_newest() {
    let mut bytes: Vec<u8> = (0..12)
        .flat_map(|i| format!("line {i}\r\n").into_bytes())
        .collect();
    // One logical line that wraps from the history into the screen.
    bytes.extend_from_slice(b"\x1b[2J\x1b[H");
    let mut wrapped = (0..30)
        .flat_map(|i| format!("w{i:02}").into_bytes())
        .collect::<Vec<u8>>();
    wrapped.extend_from_slice(b"\r\nend");
    for input in [bytes.clone(), [bytes, wrapped].concat()] {
        let src = source(20, 4, &input);
        let dst = replayed(&src);
        assert_same(&src, &dst);
        let text = |t: &Terminal| String::from_utf8(t.history(HistoryFormat::Plain)).unwrap();
        assert_eq!(text(&dst), text(&src));
    }
}

#[test]
fn an_origin_mode_cursor_above_the_region_replays_without_panicking() {
    // DECRC puts back a cursor that the new top margin now lies below.
    let src = source(20, 8, b"\x1b[?6h\x1b[1;1H\x1b7\x1b[5;8r\x1b8x");
    assert!(
        src.modes().origin_mode && src.cursor().0 < 4,
        "{:?}",
        src.cursor()
    );
    let dst = replayed(&src);
    assert!(dst.modes().origin_mode);
}

/// No sequence takes the cursor to these places, and they are not saved. It
/// comes back as near as it gets, and nothing else changes for its sake.
#[test]
fn a_cursor_out_of_reach_changes_nothing_else() {
    for (input, cursor, nearest) in [
        // Behind a character below the region, in origin mode.
        (
            "one\r\ntwo\x1b[?6h\x1b[5;9H\x1b7\x1b[2;3r\x1b8xy",
            (4, 9),
            (2, 9),
        ),
        // A back tab has taken the wrap away from the margin, or to the first
        // column. Another character would push the last one out there.
        ("\x1b[?69h0123456789\x1b[Z", (0, 8), (0, 9)),
        ("0123456789\x1b[9Z\x1b[4h", (0, 0), (0, 1)),
        // The text has moved. The character there is narrow by now, but was
        // wide when it was printed: it has no room at the margin.
        (
            "\x1b[2Habcd\u{231A}\u{FE0E}\r\nKEEP\x1b[?69h\x1b[1;5s.....\x1b[S",
            (0, 4),
            (0, 5),
        ),
        (
            "\x1b[2Habcd\u{231A}\u{FE0E}\r\nKEEP\x1b[?69h\x1b[1;5s.....\x1b[S\x1b[?69l",
            (0, 4),
            (0, 5),
        ),
    ] {
        let src = source(10, 5, input.as_bytes());
        assert_eq!((src.cursor(), src.pending_wrap()), (cursor, true));
        let dst = replayed(&src);
        assert_eq!((dst.cursor(), dst.pending_wrap()), (nearest, false));
        assert_eq!(dst.dump_text(), src.dump_text());
        let modes = |t: &Terminal| (t.modes().origin_mode, t.modes().left_right_margin_mode);
        assert_eq!(modes(&dst), modes(&src));
    }
}

#[test]
fn a_wide_glyph_at_the_right_edge_keeps_its_pending_wrap() {
    let src = source(10, 3, "12345678漢".as_bytes());
    assert!(src.pending_wrap());
    let mut dst = replayed(&src);
    assert_same(&src, &dst);
    dst.feed(b"X");
    assert_eq!(screen(&dst)[0].0, "12345678漢");
    assert_eq!(screen(&dst)[1].0, "X");
}

#[test]
fn palette_underline_colour_and_cluster_width_come_back() {
    for cluster in [b"\x1b[?2027l", b"\x1b[?2027h"] {
        let mut bytes = b"\x1b]4;1;rgb:12/34/56\x1b\\\x1b[4;58;5;3mU\x1b[0m ".to_vec();
        bytes.extend_from_slice(cluster);
        bytes.extend_from_slice("❤\u{fe0f}x".as_bytes());
        let src = source(20, 3, &bytes);
        let dst = replayed(&src);
        assert_same(&src, &dst);
        assert_eq!(dst.palette().get(1), (0x12, 0x34, 0x56));
        assert_eq!(
            dst.viewport_row(0)[0].underline_color,
            src.viewport_row(0)[0].underline_color
        );
    }
}

#[test]
fn the_shell_screen_behind_a_full_screen_program_comes_back_when_it_exits() {
    // A shell with history, then vim-like full screen; the client returns
    // while it runs, and the program exits afterwards.
    let mut bytes: Vec<u8> = (0..30)
        .flat_map(|i| format!("\x1b[3{}mold {i}\x1b[0m\r\n", i % 8).into_bytes())
        .collect();
    bytes.extend_from_slice(b"$ vim notes\x1b[?1049h\x1b[2J\x1b[H~\r\n~\r\n\x1b[1;5Hediting");
    let mut src = source(30, 6, &bytes);
    let mut dst = replayed(&src);
    assert_same(&src, &dst);
    for t in [&mut src, &mut dst] {
        t.feed(b"\x1b[?1049l\r\n$ ");
    }
    assert_same(&src, &dst);
    let text = |t: &Terminal| String::from_utf8(t.history(HistoryFormat::Plain)).unwrap();
    assert_eq!(text(&dst), text(&src));
    assert!(
        text(&dst).contains("old 0") && text(&dst).contains("$ vim notes"),
        "{}",
        text(&dst)
    );
}

#[test]
fn leaving_the_alternate_screen_restores_what_entering_saved() {
    // (enter, leave, what the shell does after leaving)
    let wide = "12345678漢\x1b[?1049h\x1b[Hframe".as_bytes();
    let mark = "123456789e\u{301}\x1b[?1049h\x1b[Hframe".as_bytes();
    let cases: [(&[u8], &[u8], &[u8]); 5] = [
        // A wide glyph at the edge, and a cell with a combining mark.
        (wide, b"\x1b[?1049l", b"X"),
        (mark, b"\x1b[?1049l", b"X"),
        // Entered with 1047: nothing saved, the cursor stays where it is.
        (b"$ top\r\n\x1b[?1047h\x1b[Hframe", b"\x1b[?1047l", b"after"),
        // A wrap was pending at the right edge when the program started.
        (b"0123456789\x1b[?1049h\x1b[Hframe", b"\x1b[?1049l", b"X"),
        // Line drawing was on: what follows the exit is still translated.
        (b"\x1b(0lqk\x1b[?1049h\x1b[Hframe", b"\x1b[?1049l", b"q"),
    ];
    for (enter, leave, after) in cases {
        let mut src = source(10, 4, enter);
        let mut dst = replayed(&src);
        assert_same(&src, &dst);
        for t in [&mut src, &mut dst] {
            t.feed(leave);
            t.feed(after);
        }
        assert_same(&src, &dst);
    }
}

#[test]
fn line_drawing_stays_on_after_a_replay() {
    // A program draws a border, and keeps drawing after the client returns.
    let src = source(20, 3, b"\x1b(0lqqk");
    let mut dst = replayed(&src);
    assert_same(&src, &dst);
    let mut live = source(20, 3, b"\x1b(0lqqk");
    dst.feed(b"q");
    live.feed(b"q");
    assert_eq!(screen(&dst), screen(&live));
    assert_eq!(screen(&dst)[0].0, "┌──┐─");
}

#[test]
fn plain_history_has_no_escape_sequences() {
    let src = source(20, 3, b"\x1b[1mbold\x1b[0m\r\nsecond");
    let plain = src.history(HistoryFormat::Plain);
    assert!(!plain.contains(&0x1b));
    assert_eq!(String::from_utf8(plain).unwrap(), "bold\nsecond");
}
