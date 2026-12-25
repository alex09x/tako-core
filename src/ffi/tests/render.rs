/*
 * tako — Terminal emulator
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako
 * SPDX-License-Identifier: MIT
 */

use crate::ffi::core::TakoCore;
use crate::ffi::pack::collapse_row_ranges;
use crate::ffi::render_types::{FfiRenderFrameOverscan, FfiRowRange};
use crate::ffi::types::{FfiSelectionMode, MAX_OVERSCAN_ROWS, PACKED_CELL_SIZE};

#[test]
fn test_collapse_row_ranges_merges_runs_only() {
    assert_eq!(collapse_row_ranges(&[]), vec![]);
    assert_eq!(
        collapse_row_ranges(&[0, 1, 2, 7, 8, 11]),
        vec![
            FfiRowRange { start: 0, count: 3 },
            FfiRowRange { start: 7, count: 2 },
            FfiRowRange {
                start: 11,
                count: 1
            },
        ]
    );
}

#[test]
fn test_render_frame_delta_leaves_render_frame_behavior_intact() {
    let core = TakoCore::new(40, 10);
    core.feed(b"Hello, Tako FFI!\r\nLine 2".to_vec());

    let frame = core.render_frame();
    assert_eq!(frame.packed_cells.len(), 40 * 10 * PACKED_CELL_SIZE);
    assert!(frame.snapshot.damaged_rows.contains(&0));
    assert_eq!(frame.snapshot.cursor_row, 1);
    let again = core.render_frame();
    assert!(again.snapshot.damaged_rows.is_empty());
    assert_eq!(again.packed_cells, frame.packed_cells);
}

fn packed_row(frame: &FfiRenderFrameOverscan, row: u32) -> &[u8] {
    let stride = frame.snapshot.cols as usize * PACKED_CELL_SIZE;
    let start = row as usize * stride;
    &frame.packed_cells[start..start + stride]
}

#[test]
fn test_overscan_row_is_the_line_scrolling_down_would_reveal() {
    let core = TakoCore::new(20, 5);
    for i in 0..20 {
        core.feed(format!("L{i}\r\n").into_bytes());
    }
    core.scroll_viewport_up(3);

    let frame = core.render_frame_overscan(1);
    assert_eq!(frame.overscan_rows, 1);
    assert_eq!(
        frame.packed_cells.len(),
        (frame.snapshot.rows as usize + 1) * frame.snapshot.cols as usize * PACKED_CELL_SIZE,
        "the payload must carry the viewport plus the rows it claims"
    );
    let overscan = packed_row(&frame, frame.snapshot.rows).to_vec();

    core.scroll_viewport_down(1);
    let revealed = core.render_frame_overscan(0);
    let last_visible = packed_row(&revealed, revealed.snapshot.rows - 1);

    assert_eq!(
        overscan, last_visible,
        "the overscan row must be the next real line, not a repeat or a blank"
    );
}

#[test]
fn test_at_the_tail_nothing_exists_below_the_viewport() {
    let core = TakoCore::new(20, 5);
    for i in 0..20 {
        core.feed(format!("L{i}\r\n").into_bytes());
    }
    let frame = core.render_frame_overscan(1);
    assert_eq!(frame.snapshot.viewport_offset, 0);

    let blank = TakoCore::new(20, 5).render_frame_overscan(0);
    assert_eq!(
        packed_row(&frame, frame.snapshot.rows),
        packed_row(&blank, 0),
        "below the live screen there is no line, so the strip must draw as blank"
    );
}

#[test]
fn test_overscan_viewport_prefix_matches_render_frame_exactly() {
    let core = TakoCore::new(40, 8);
    core.feed(b"top\r\nmiddle\r\nbottom".to_vec());
    core.scroll_viewport_up(1);

    let plain = core.render_frame();
    let over = core.render_frame_overscan(1);

    let viewport_bytes = plain.packed_cells.len();
    assert_eq!(
        &over.packed_cells[..viewport_bytes],
        &plain.packed_cells[..],
        "a host ignoring the extra rows must see the frame it always saw"
    );
    assert_eq!(over.snapshot.rows, plain.snapshot.rows);
    assert_eq!(over.snapshot.cursor_row, plain.snapshot.cursor_row);
    assert_eq!(
        over.snapshot.viewport_offset,
        plain.snapshot.viewport_offset
    );
}

#[test]
fn test_a_selection_goes_on_into_the_overscan_rows() {
    let core = TakoCore::new(20, 5);
    for i in 0..20 {
        core.feed(format!("L{i}\r\n").into_bytes());
    }
    core.scroll_viewport_up(4);
    let rows_of = |below| {
        let selection = core.render_frame_overscan(below).snapshot.selection;
        selection.map(|s| (s.start_row, s.end_row, s.end_col))
    };

    // The first row below the viewport is a place for a finger as well.
    core.start_selection(3, 0, FfiSelectionMode::Linear);
    core.extend_selection(5, 1);
    assert_eq!(core.render_frame().snapshot.selection.unwrap().end_row, 4);
    assert_eq!(rows_of(0), Some((3, 4, 19)));
    assert_eq!(rows_of(1), Some((3, 5, 1)));
    assert_eq!(rows_of(2), Some((3, 5, 1)));
    // One that is only there has nothing to show in the viewport.
    core.start_selection(6, 2, FfiSelectionMode::Linear);
    core.extend_selection(6, 4);
    assert_eq!(rows_of(1), None);
    assert_eq!(rows_of(2), Some((6, 6, 4)));
}

/// A terminal with more rows shows what the picture does.
#[test]
fn test_a_taller_picture_is_that_of_a_taller_terminal() {
    let feed = |rows, lines: usize| {
        let core = TakoCore::new(20, rows);
        let text: Vec<String> = (0..lines).map(|i| format!("L{i}")).collect();
        core.feed(text.join("\r\n").into_bytes());
        core
    };
    for (lines, back, above) in [(20, 0, 3), (20, 4, 3), (6, 0, 1), (3, 0, 0), (20, 14, 1)] {
        let core = feed(5, lines);
        core.scroll_viewport_up(back);
        let taller = feed(5 + above, lines);
        taller.scroll_viewport_up(back);
        // It asks for three rows. The history can have fewer.
        let (frame, expected) = (
            core.render_frame_taller(3, 2),
            taller.render_frame_overscan(2),
        );
        assert_eq!(frame.packed_cells, expected.packed_cells);
        assert_eq!(frame.snapshot.rows, 5 + above);
        // Scrolled back it is a row of the live screen, as in every frame.
        let cursor = if back == 0 {
            &expected
        } else {
            &core.render_frame_overscan(0)
        };
        assert_eq!(frame.snapshot.cursor_row, cursor.snapshot.cursor_row);
        assert_eq!(frame.snapshot.viewport_offset, back);
        assert_eq!(core.viewport_offset(), back, "it has moved the terminal");

        core.start_selection_above(3, 1, 2, FfiSelectionMode::Linear);
        core.extend_selection_above(3, 5, 4);
        taller.start_selection(1, 2, FfiSelectionMode::Linear);
        taller.extend_selection(5, 4);
        assert_eq!(core.selected_text(), taller.selected_text());
        assert_eq!(
            core.render_frame_taller(3, 2).snapshot.selection,
            taller.render_frame_overscan(2).snapshot.selection
        );
    }
}

/// A full history drops its oldest line for each new one, but not from under the
/// eyes of whoever reads it above the viewport.
#[test]
fn test_a_full_history_keeps_the_rows_above_for_a_reader() {
    let core = TakoCore::new(20, 5);
    core.set_scrollback_limit(50);
    let feed = |count: usize| core.feed("x\r\n".repeat(count).into_bytes());
    core.feed(
        (0..60)
            .flat_map(|i| format!("L{i}\r\n").into_bytes())
            .collect(),
    );
    // As many rows as the history has: 45 back there are five.
    for (back, asked, above, kept) in [(45, 8, 5, 70), (30, 8, 8, 58), (45, 0, 0, 65)] {
        core.scroll_viewport_bottom();
        assert_eq!(core.scrollback_len(), 50, "the lines of the last reader");
        core.scroll_viewport_up(back);
        let picture = || core.render_frame_taller(asked, 0);
        let first = picture();
        assert_eq!(first.snapshot.rows, 5 + above);
        // Somebody else looks at the terminal as well.
        core.render_frame();
        core.render_frame_overscan(1);
        feed(20);
        assert_eq!(core.scrollback_len(), kept, "{back} back");
        assert_eq!(core.viewport_offset(), back + 20);
        assert_eq!(picture().packed_cells, first.packed_cells);
    }
}

#[test]
fn test_overscan_frame_carries_the_same_epoch_as_the_plain_frame() {
    let core = TakoCore::new(20, 5);
    core.feed(b"before the import\r\n".to_vec());

    let before_plain = core.render_frame().epoch;
    let before_over = core.render_frame_overscan(1).epoch;
    assert_eq!(
        before_over, before_plain,
        "the overscan frame reported a different generation from the plain one"
    );

    let source = TakoCore::new(31, 7);
    source.feed(b"after the import\r\n".to_vec());
    let blob = source
        .checkpoint_export(0, 8 << 20)
        .expect("bounded export of a small terminal");
    core.checkpoint_import(blob).expect("honest checkpoint");

    let after_over = core.render_frame_overscan(1).epoch;
    assert_ne!(
        after_over, before_over,
        "an import replaced the engine without moving the overscan frame's epoch"
    );
    assert_eq!(
        after_over,
        core.render_frame().epoch,
        "the two frame calls disagree about which engine they came from"
    );
    assert_eq!(after_over, core.state_epoch());
}

#[test]
fn test_overscan_request_is_clamped_not_honored_unbounded() {
    let core = TakoCore::new(10, 4);
    let frame = core.render_frame_overscan(9_000);
    assert_eq!(frame.overscan_rows, MAX_OVERSCAN_ROWS);
    assert_eq!(
        frame.packed_cells.len(),
        (4 + MAX_OVERSCAN_ROWS as usize) * 10 * PACKED_CELL_SIZE
    );
}

#[test]
fn test_render_frame_payload_and_packed_size() {
    let core = TakoCore::new(80, 24);
    core.feed(b"Hello, Tako FFI!\r\nLine 2".to_vec());

    let frame = core.render_frame();
    assert_eq!(frame.snapshot.cols, 80);
    assert_eq!(frame.snapshot.rows, 24);
    assert_eq!(frame.snapshot.cursor_row, 1);
    assert_eq!(frame.snapshot.cursor_col, 6);
    assert!(frame.snapshot.cursor_visible);

    assert!(!frame.snapshot.damaged_rows.is_empty());

    let expected_packed_bytes = 80 * 24 * PACKED_CELL_SIZE;
    assert_eq!(frame.packed_cells.len(), expected_packed_bytes);

    let snap = core.snapshot();
    let packed = core.viewport_packed();
    assert_eq!(snap.cols, frame.snapshot.cols);
    assert_eq!(snap.rows, frame.snapshot.rows);
    assert_eq!(packed.len(), expected_packed_bytes);
}

#[test]
fn test_render_frame_single_lock_tearing_prevention() {
    let core = TakoCore::new(40, 10);
    core.feed(b"Test lock consistency".to_vec());

    let frame = core.render_frame();
    assert_eq!(frame.snapshot.cols, 40);
    assert_eq!(frame.snapshot.rows, 10);
    assert_eq!(frame.packed_cells.len(), 40 * 10 * PACKED_CELL_SIZE);
}
