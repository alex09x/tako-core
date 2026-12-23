/*
 * tako — Terminal emulator
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako
 * SPDX-License-Identifier: MIT
 */

//! A device control string reaches the performer as a hook with its
//! parameters and final byte, each data byte put in order, then an unhook.

use super::*;

#[test]
fn a_dcs_is_hooked_put_byte_by_byte_and_unhooked() {
    let p = parse_str("\x1bP1;2|ab\x1b\\");
    assert_eq!(
        p.actions.first(),
        Some(&Action::Hook(vec![1, 2], 0, vec![], false, '|'))
    );
    let puts: Vec<_> = p
        .actions
        .iter()
        .filter_map(|a| match a {
            Action::Put(b) => Some(*b),
            _ => None,
        })
        .collect();
    assert_eq!(puts, b"ab");
    assert!(p.actions.contains(&Action::Unhook));
    assert!(matches!(
        p.actions.last(),
        Some(Action::EscDispatch(_, _, b'\\')) | Some(Action::Unhook)
    ));
}

#[test]
fn a_dcs_keeps_its_intermediates() {
    // DECRQSS: DCS $ q <setting> ST.
    let p = parse_str("\x1bP$qm\x1b\\");
    assert_eq!(
        p.actions.first(),
        Some(&Action::Hook(vec![], 0, vec![b'$'], false, 'q'))
    );
    assert!(p.actions.contains(&Action::Put(b'm')));
    assert!(p.actions.contains(&Action::Unhook));
}

#[test]
fn a_cancelled_dcs_is_unhooked_without_its_rest() {
    let p = parse_str("\x1bPqab\x18cd");
    assert!(p.actions.contains(&Action::Unhook), "CAN ends the string");
    assert!(
        !p.actions.contains(&Action::Put(b'c')),
        "bytes after CAN are not part of it: {:?}",
        p.actions
    );
    assert!(p.actions.contains(&Action::Print('c')));
}

/// What a string gave the performer: its data, if it was hooked at all, and
/// what was printed after it.
fn taken(bytes: &[u8]) -> (Option<Vec<u8>>, String) {
    let (mut data, mut printed) = (None, String::new());
    let mut open = false;
    for action in parse(bytes).actions {
        match action {
            Action::Hook(..) => (data, open) = (Some(Vec::new()), true),
            Action::Put(byte) => data.as_mut().unwrap().push(byte),
            Action::Unhook => open = false,
            Action::Print(c) if !open => printed.push(c),
            Action::EscDispatch(_, _, b'\\') => {}
            other => panic!("{other:?} in {bytes:?}"),
        }
    }
    assert!(!open, "{bytes:?}");
    (data, printed)
}

#[test]
fn a_header_can_be_cancelled() {
    // `ESC c` would be a full reset.
    for start in ["\x1bP", "\x1bP1", "\x1bP1;", "\x1bP$", "\x1bP1$"] {
        for cancel in ["\x18", "\x1a"] {
            let text = format!("{start}{cancel}c");
            assert_eq!(taken(text.as_bytes()), (None, "c".into()), "{text:?}");
        }
    }
}

/// It ends all the same, and nothing of it is printed.
#[test]
fn a_string_with_a_wrong_header_is_for_nobody() {
    for start in [
        "\u{e9}",
        "\u{672c}",
        "1\u{e9}",
        "1;\u{dc}",
        "$\u{e9}",
        "1$\u{1f61c}",
        "1?",
        "1;2=",
        "$1",
        "$?",
    ] {
        for end in [&b"\x1b\\"[..], b"\x9c", b"\x18"] {
            let text = [b"\x1bP", start.as_bytes(), b"qtext\x07", end, b"after"].concat();
            assert_eq!(taken(&text), (None, "after".into()), "{start:?} {end:?}");
        }
    }
}

/// U+00DC and U+672C have the byte 0x9C in them, which is ST by itself.
#[test]
fn a_string_takes_every_character() {
    let data = "\u{dc}ber \u{672c}\u{1f61c}\u{e9}\r\n".as_bytes();
    for end in [&b"\x1b\\"[..], b"\x9c"] {
        let text = [b"\x1bPq", data, end, b"after"].concat();
        assert_eq!(taken(&text), (Some(data.to_vec()), "after".into()));
    }
    // A character that breaks off does not hide the end.
    for part in [&b"\xc3"[..], b"\xe6\x9c", b"\xc3a", b"\xff"] {
        let text = [b"\x1bPq", part, b"b\x9cafter"].concat();
        let data = [part, b"b"].concat();
        assert_eq!(taken(&text), (Some(data), "after".into()), "{part:?}");
    }
    assert_eq!(taken(b"\x1bPq\xc3\x18\x9c").1, "\u{fffd}");
}

#[test]
fn a_delete_character_is_no_part_of_a_string() {
    let text = b"\x1bP\x7f1\x7f$\x7fq\x7fa\x7fb\x1b\\after";
    assert_eq!(taken(text), (Some(b"ab".to_vec()), "after".into()));
}
