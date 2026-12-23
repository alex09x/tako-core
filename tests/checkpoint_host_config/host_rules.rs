/*
 * tako — Terminal emulator
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako
 * SPDX-License-Identifier: MIT
 */

// What the host has set stays through its own reset and through a restore.

use super::common::*;
use tako_core::terminal::{ClipboardPolicy, GraphemeWidthMethod};

/// Every setting at a value that is not the default.
fn configured() -> Terminal {
    let mut term = Terminal::new(20, 4);
    term.set_answerback("me");
    term.set_xtversion("Host 1.2");
    term.set_dark_scheme(true);
    term.set_pixel_size(200, 80);
    term.set_grapheme_width_method(GraphemeWidthMethod::Legacy);
    term.set_clipboard_policy(ClipboardPolicy::ReadWrite);
    term.set_max_image_memory_bytes(1234);
    term.set_program_status_probe_reply_enabled(false);
    term
}

/// The settings that a program sees in the terminal's answers.
fn answers(term: &mut Terminal) -> String {
    term.feed(b"\x05\x1b[>q\x1b[?996n\x1b[14t\x1b[?2027$p");
    String::from_utf8(term.take_output()).unwrap()
}

/// Those that limit what a program may do.
fn rules(term: &Terminal) -> (ClipboardPolicy, u64, bool) {
    (
        term.clipboard_policy(),
        term.max_image_memory_bytes(),
        term.is_program_status_probe_reply_enabled(),
    )
}

#[test]
fn a_host_reset_keeps_the_answers_and_the_rules_of_the_host() {
    let mut term = configured();
    let before = answers(&mut term);
    let default = answers(&mut Terminal::new(20, 4));
    assert!(before.contains("me\x1bP>|Host 1.2") && !default.contains("Host"));
    let mut fresh = term.fresh_keeping_host_config();
    assert_eq!(answers(&mut fresh), before);
    assert_eq!(rules(&fresh), (ClipboardPolicy::ReadWrite, 1234, false));

    let core = TakoCore::new(20, 4);
    core.set_clipboard_read_allowed(true);
    core.reset();
    assert!(core.is_clipboard_read_allowed());
}

/// A checkpoint may come from a terminal with other rules.
#[test]
fn a_restore_keeps_the_rules_of_the_host() {
    let blob = Terminal::new(20, 4).export_checkpoint().unwrap();
    for policy in [ClipboardPolicy::ReadWrite, ClipboardPolicy::Disabled] {
        let mut term = configured();
        term.set_clipboard_policy(policy);
        term.import_checkpoint(&blob).unwrap();
        assert_eq!(rules(&term), (policy, 1234, false));
    }
    let mut plain = Terminal::new(20, 4);
    let default = rules(&plain);
    let blob = configured().export_checkpoint().unwrap();
    plain.import_checkpoint(&blob).unwrap();
    assert_eq!(rules(&plain), default);
}

/// A place without its image would still be shown, and saved again.
#[test]
fn an_image_the_host_has_no_room_for_goes_with_its_place() {
    let image = |id: u32| {
        let pixels = "A".repeat(4 * 64 * 64);
        format!("\x1b_Ga=T,f=24,s=64,v=64,c=1,r=1,C=1,i={id};{pixels}\x1b\\")
    };
    let ids = |term: &Terminal| -> Vec<u32> {
        let placements = term.graphics_placements();
        placements.iter().map(|p| p.image_id).collect()
    };
    // The older one is on the screen that is not shown.
    let mut source = Terminal::new(20, 4);
    source.feed(format!("{}\x1b[?1049h{}", image(1), image(2)).as_bytes());
    let blob = source.export_checkpoint().unwrap();
    assert_eq!(ids(&source), [1, 2]);

    let mut small = Terminal::new(20, 4);
    small.set_max_image_memory_bytes(30_000);
    small.import_checkpoint(&blob).unwrap();
    assert_eq!(ids(&small), [2]);
    assert!(small.graphics_image(1).is_none() && small.graphics_image(2).is_some());
    let again = small.export_checkpoint().unwrap();
    assert_eq!(ids(&restored(&again)), [2]);

    source.set_max_image_memory_bytes(0);
    assert!(ids(&source).is_empty());
}
