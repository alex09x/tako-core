/*
 * tako — Terminal emulator core library
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako
 * SPDX-License-Identifier: MIT
 */

//! Reading back in a full history while a program keeps printing: what is
//! read stays, up to a bound, and the lines held go once the reader is back.

use crate::terminal::Terminal;

/// 24 rows, a history of 100 lines, filled: lines 177..=276 in history,
/// 277..=299 on screen, the cursor on the empty last row.
fn full_history() -> Terminal {
    let mut term = Terminal::new(80, 24);
    term.set_scrollback_capacity(100);
    print_lines(&mut term, 0..300);
    assert_eq!(term.active_grid().scrollback_len(), 100);
    term
}

fn print_lines(term: &mut Terminal, lines: std::ops::Range<u32>) {
    for i in lines {
        term.feed(format!("line {i}\r\n").as_bytes());
    }
}

fn viewport_text(term: &Terminal) -> Vec<String> {
    (0..term.active_grid().rows())
        .map(|r| {
            term.viewport_row(r)
                .iter()
                .map(|c| if c.char == '\0' { ' ' } else { c.char })
                .collect::<String>()
                .trim_end()
                .to_string()
        })
        .collect()
}

#[test]
fn what_is_read_back_survives_a_flood_of_output() {
    let mut term = full_history();
    term.scroll_viewport_up(80);
    let shown = viewport_text(&term);
    assert_eq!(shown[0], "line 197");
    // More than the whole capacity again, while reading.
    print_lines(&mut term, 300..550);
    assert_eq!(viewport_text(&term), shown);
    assert_eq!(term.active_grid().scrollback_len(), 350);
}

#[test]
fn history_held_for_a_reader_stops_at_four_times_its_capacity() {
    let mut term = full_history();
    term.scroll_viewport_up(100);
    print_lines(&mut term, 300..700);
    // 400 lines held, no more: the oldest went again, and the reader waits
    // at the oldest line left.
    assert_eq!(term.active_grid().scrollback_len(), 400);
    assert_eq!(term.viewport_offset(), 400);
    assert_eq!(viewport_text(&term)[0], "line 277");
}

#[test]
fn back_at_the_live_screen_the_held_lines_go() {
    let mut term = full_history();
    term.scroll_viewport_up(10);
    print_lines(&mut term, 300..350);
    assert_eq!(term.active_grid().scrollback_len(), 150);
    term.scroll_viewport_bottom();
    assert_eq!(term.active_grid().scrollback_len(), 100);
    print_lines(&mut term, 350..360);
    assert_eq!(term.active_grid().scrollback_len(), 100);
}

#[test]
fn scrolling_down_to_the_live_screen_gives_the_held_lines_back_too() {
    let mut term = full_history();
    term.scroll_viewport_up(10);
    print_lines(&mut term, 300..350);
    assert_eq!(term.viewport_offset(), 60);
    term.scroll_viewport_down(30);
    // Still reading: still held.
    assert_eq!(term.active_grid().scrollback_len(), 150);
    term.scroll_viewport_down(30);
    assert_eq!(term.viewport_offset(), 0);
    assert_eq!(term.active_grid().scrollback_len(), 100);
}

#[test]
fn switching_to_the_alternate_screen_gives_the_held_lines_back() {
    let mut term = full_history();
    term.scroll_viewport_up(10);
    print_lines(&mut term, 300..350);
    term.feed(b"\x1b[?1049h");
    assert_eq!(term.viewport_offset(), 0);
    term.feed(b"\x1b[?1049l");
    assert_eq!(term.active_grid().scrollback_len(), 100);
}

#[test]
fn at_the_live_screen_nothing_is_held() {
    let mut term = full_history();
    print_lines(&mut term, 300..700);
    assert_eq!(term.viewport_offset(), 0);
    assert_eq!(term.active_grid().scrollback_len(), 100);
}

fn oldest_line(term: &Terminal) -> String {
    term.active_grid()
        .scrollback_iter()
        .next()
        .unwrap_or(&[])
        .iter()
        .map(|c| if c.char == '\0' { ' ' } else { c.char })
        .collect::<String>()
        .trim_end()
        .to_string()
}

#[test]
fn a_jump_to_the_live_screen_by_prompt_gives_the_held_lines_back() {
    let mut term = full_history();
    term.scroll_viewport_up(10);
    print_lines(&mut term, 300..350);
    // A prompt on the live screen, then a jump down to it.
    term.feed(b"\x1b]133;A\x07$ ");
    assert!(term.scroll_to_next_prompt());
    assert_eq!(term.viewport_offset(), 0);
    assert_eq!(term.active_grid().scrollback_len(), 100);
}

#[test]
fn a_resize_while_reading_back_drops_no_held_line() {
    let mut term = full_history();
    term.scroll_viewport_up(100);
    assert_eq!(oldest_line(&term), "line 177");
    // Half the rows leave the screen for the history.
    term.resize(80, 12);
    assert_eq!(oldest_line(&term), "line 177");
    assert!(term.active_grid().scrollback_len() > 100);
}

#[test]
fn a_checkpoint_saved_while_reading_back_restores_the_held_lines() {
    let mut term = full_history();
    term.scroll_viewport_up(10);
    print_lines(&mut term, 300..350);
    let shown = viewport_text(&term);
    let saved = term.export_checkpoint().expect("checkpoint");

    let mut restored = Terminal::new(80, 24);
    restored.import_checkpoint(&saved).expect("restore");
    assert_eq!(restored.active_grid().scrollback_len(), 150);
    assert_eq!(restored.viewport_offset(), 60);
    assert_eq!(viewport_text(&restored), shown);
    // Still reading: still held.
    print_lines(&mut restored, 350..360);
    assert_eq!(viewport_text(&restored), shown);
    assert_eq!(restored.active_grid().scrollback_len(), 160);
}

#[test]
fn a_history_of_no_lines_holds_none() {
    let mut term = Terminal::new(80, 24);
    term.set_scrollback_capacity(0);
    print_lines(&mut term, 0..100);
    term.scroll_viewport_up(10);
    print_lines(&mut term, 100..200);
    assert_eq!(term.active_grid().scrollback_len(), 0);
    assert_eq!(term.viewport_offset(), 0);
}
