/*
 * tako — Terminal emulator core library
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako
 * SPDX-License-Identifier: MIT
 */

//! Reading back in a full history while a program keeps printing: the line
//! being read stays, up to a bound, and what was held goes once the reader
//! is back at the live screen.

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

fn text(cells: &[crate::grid::Cell]) -> String {
    cells
        .iter()
        .map(|c| if c.char == '\0' { ' ' } else { c.char })
        .collect::<String>()
        .trim_end()
        .to_string()
}

fn viewport_text(term: &Terminal) -> Vec<String> {
    (0..term.active_grid().rows())
        .map(|r| text(&term.viewport_row(r)))
        .collect()
}

fn oldest_line(term: &Terminal) -> String {
    text(term.active_grid().scrollback_iter().next().unwrap_or(&[]))
}

/// Scrolled back 90 lines, then 50 more printed: the viewport is 140 lines
/// back, past the capacity, so 40 lines are held.
fn reading_with_lines_held() -> Terminal {
    let mut term = full_history();
    term.scroll_viewport_up(90);
    print_lines(&mut term, 300..350);
    assert_eq!(term.viewport_offset(), 140);
    assert_eq!(term.active_grid().scrollback_len(), 140);
    term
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
    // Exactly what keeps the line read: it is now the oldest.
    assert_eq!(term.active_grid().scrollback_len(), 330);
    assert_eq!(oldest_line(&term), "line 197");
}

#[test]
fn reading_near_the_live_screen_holds_nothing() {
    let mut term = full_history();
    term.scroll_viewport_up(10);
    let shown = viewport_text(&term);
    print_lines(&mut term, 300..350);
    // The lines above the viewport went as usual; the viewport kept its own.
    assert_eq!(viewport_text(&term), shown);
    assert_eq!(term.active_grid().scrollback_len(), 100);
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
    let mut term = reading_with_lines_held();
    term.scroll_viewport_bottom();
    assert_eq!(term.active_grid().scrollback_len(), 100);
    print_lines(&mut term, 350..360);
    assert_eq!(term.active_grid().scrollback_len(), 100);
}

#[test]
fn scrolling_down_keeps_what_was_held_until_the_live_screen() {
    let mut term = reading_with_lines_held();
    let oldest = oldest_line(&term);
    term.scroll_viewport_down(100);
    // Still reading: still held, and back up again finds it.
    assert_eq!(term.active_grid().scrollback_len(), 140);
    term.scroll_viewport_up(100);
    assert_eq!(viewport_text(&term)[0], oldest);
    term.scroll_viewport_down(140);
    assert_eq!(term.viewport_offset(), 0);
    assert_eq!(term.active_grid().scrollback_len(), 100);
}

#[test]
fn switching_to_the_alternate_screen_gives_the_held_lines_back() {
    let mut term = reading_with_lines_held();
    term.feed(b"\x1b[?1049h");
    assert_eq!(term.viewport_offset(), 0);
    term.feed(b"\x1b[?1049l");
    assert_eq!(term.active_grid().scrollback_len(), 100);
}

#[test]
fn a_jump_to_the_live_screen_by_prompt_gives_the_held_lines_back() {
    let mut term = reading_with_lines_held();
    // A prompt on the live screen, then a jump down to it.
    term.feed(b"\x1b]133;A\x07$ ");
    assert!(term.scroll_to_next_prompt());
    assert_eq!(term.viewport_offset(), 0);
    assert_eq!(term.active_grid().scrollback_len(), 100);
}

#[test]
fn at_the_live_screen_nothing_is_held() {
    let mut term = full_history();
    print_lines(&mut term, 300..700);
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
    let term = reading_with_lines_held();
    let shown = viewport_text(&term);
    let saved = term.export_checkpoint().expect("checkpoint");

    let mut restored = Terminal::new(80, 24);
    restored.import_checkpoint(&saved).expect("restore");
    assert_eq!(restored.active_grid().scrollback_len(), 140);
    assert_eq!(restored.viewport_offset(), 140);
    assert_eq!(viewport_text(&restored), shown);
    assert_eq!(restored.export_checkpoint().expect("again"), saved);
    // Still reading: still held.
    print_lines(&mut restored, 350..360);
    assert_eq!(viewport_text(&restored), shown);
    assert_eq!(restored.active_grid().scrollback_len(), 150);
}

#[test]
fn a_checkpoint_too_large_with_the_held_lines_is_saved_without_them() {
    let mut term = reading_with_lines_held();
    let full = term.export_checkpoint().expect("checkpoint");
    // Room for everything but the held lines.
    let budget = full.len() as u64 - 1;
    assert!(term.export_checkpoint_limited(budget).is_err());

    let saved = term
        .export_checkpoint_fitting(0, budget)
        .expect("fits without the held lines");
    // The terminal is as it was.
    assert_eq!(term.active_grid().scrollback_len(), 140);
    assert_eq!(term.viewport_offset(), 140);
    assert_eq!(term.export_checkpoint().expect("again"), full);

    // As if the reader had come back to the live screen: the newest 100
    // lines, the viewport at the oldest of them.
    let mut restored = Terminal::new(80, 24);
    restored.import_checkpoint(&saved).expect("restore");
    assert_eq!(restored.active_grid().scrollback_len(), 100);
    assert_eq!(restored.viewport_offset(), 100);
    assert_eq!(oldest_line(&restored), "line 227");
    assert_eq!(
        restored.first_retained_line(),
        term.first_retained_line() + 40
    );
}

#[test]
fn a_checkpoint_that_fits_keeps_the_held_lines() {
    let mut term = reading_with_lines_held();
    let full = term.export_checkpoint().expect("checkpoint");
    assert_eq!(term.export_checkpoint_fitting(0, 0).expect("fits"), full);
}

#[test]
fn reapplying_the_same_limit_keeps_what_is_read() {
    // A host reloading its configuration sets the limit it already had.
    let mut term = reading_with_lines_held();
    let shown = viewport_text(&term);
    term.set_scrollback_capacity(100);
    assert_eq!(term.active_grid().scrollback_len(), 140);
    assert_eq!(term.viewport_offset(), 140);
    assert_eq!(viewport_text(&term), shown);
}

#[test]
fn a_higher_limit_keeps_the_held_lines_that_fit_under_it() {
    let mut term = reading_with_lines_held();
    let shown = viewport_text(&term);
    term.set_scrollback_capacity(200);
    assert_eq!(term.active_grid().scrollback_len(), 140);
    assert_eq!(term.viewport_offset(), 140);
    assert_eq!(viewport_text(&term), shown);
}

#[test]
fn a_huge_scroll_up_holds_no_more_than_a_screenful() {
    let mut term = full_history();
    term.scroll_viewport_up(90);
    let shown = viewport_text(&term);
    // CSI 30000 S moves the 24 screen rows into history, no more.
    term.feed(b"\x1b[30000S");
    assert_eq!(term.viewport_offset(), 114);
    assert_eq!(term.active_grid().scrollback_len(), 114);
    assert_eq!(viewport_text(&term), shown);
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
