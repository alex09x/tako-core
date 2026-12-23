/*
 * tako — Terminal emulator core library
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako
 * SPDX-License-Identifier: MIT
 */

use crate::parser::MAX_OSC_RAW_BYTES;
use crate::terminal::Terminal;

/// The link of each cell in the first row, and its target.
fn links(term: &Terminal, cols: usize) -> Vec<(u32, &str)> {
    let link = |col| term.active_grid().get(0, col).unwrap().hyperlink.unwrap();
    let of = |col| (link(col), term.hyperlink_uri(link(col)).unwrap());
    (0..cols).map(of).collect()
}

/// A program can use one id for everything. A click must still open what the
/// text belongs to, and the parts of a link belong together whatever is
/// between them.
#[test]
fn a_link_is_its_id_and_its_target() {
    let mut term = Terminal::new(10, 2);
    for (id, uri) in [(1, "a"), (1, "b"), (1, "a"), (1, "b"), (2, "a")] {
        term.feed(format!("\x1b]8;id={id};{uri}\x07x\x1b]8;;\x07").as_bytes());
    }
    let should = [(1, "a"), (2, "b"), (1, "a"), (2, "b"), (3, "a")];
    assert_eq!(links(&term, 5), should);

    // Before version 8 an id had one link in a checkpoint: the first.
    let names = ["id=1;a", "id=1;b", "id=2;a"];
    for (version, should_be) in [(7, vec![names[0], names[2]]), (8, names.to_vec())] {
        let checkpoint = term.export_checkpoint_version(version, u64::MAX).unwrap();
        let mut next = Terminal::new(10, 2);
        next.import_checkpoint(&checkpoint).unwrap();
        assert_eq!(links(&next, 5), should);
        let mut names: Vec<_> = next.hyperlink_ids.keys().collect();
        names.sort_unstable();
        assert_eq!(names, should_be);
    }
}

/// A restore has to name the links that have no id. It uses a key of its own
/// for that, so a program that says `id=tako-1` never means such a link. The
/// `id` beside it is for other terminals. An empty one is no name.
#[test]
fn a_name_from_a_restore_is_not_an_id() {
    let mut term = Terminal::new(10, 2);
    let restored = "id=tako-1:tako=1";
    for pairs in [restored, "id=tako-1", restored, "id=", "id="] {
        term.feed(format!("\x1b]8;{pairs};a\x07x\x1b]8;;\x07").as_bytes());
    }
    let should = [(1, "a"), (2, "a"), (1, "a"), (3, "a"), (4, "a")];
    assert_eq!(links(&term, 5), should);

    // What follows a checkpoint belongs to the same links. Versions before 8
    // know only the ids of programs.
    for (version, link) in [(7, 5), (8, 1)] {
        let mut next = Terminal::new(10, 2);
        let checkpoint = term.export_checkpoint_version(version, u64::MAX).unwrap();
        next.import_checkpoint(&checkpoint).unwrap();
        for pairs in [restored, "id=tako-1"] {
            next.feed(format!("\x1b]8;{pairs};a\x07x\x1b]8;;\x07").as_bytes());
        }
        let after = [(link, "a"), (2, "a")];
        assert_eq!(links(&next, 7), [&should[..], &after].concat());
    }
}

/// In a checkpoint that this engine has not written.
#[test]
fn an_id_without_a_link_is_left_out() {
    let mut term = Terminal::new(10, 2);
    for (named, link) in [("id=x;http://a", 0), ("id=y;http://a", 1)] {
        term.hyperlink_ids.insert(named.into(), link);
    }
    let mut next = Terminal::new(10, 2);
    let checkpoint = term.export_checkpoint().unwrap();
    next.import_checkpoint(&checkpoint).unwrap();
    assert!(next.hyperlink_ids.is_empty());
}

/// The commands of a restore that open a link or close one, from the `8;` to
/// the end of the target.
fn link_commands(restore: &[u8]) -> Vec<&[u8]> {
    let pieces = restore.split(|&byte| byte == 0x1b);
    pieces
        .filter_map(|piece| {
            piece
                .strip_prefix(b"]")
                .filter(|raw| raw.starts_with(b"8;"))
        })
        .collect()
}

/// The name and the target are written again for every run of cells. The last
/// of these are no links any more, or a small file could fill the memory. The
/// link that the program is in stays open.
#[test]
fn the_links_of_a_restore_have_an_end() {
    const MOST: usize = 64 << 20;
    // To open a link and to close it.
    let around = "\x1b]8;;\x1b\\\x1b]8;;\x1b\\".len();
    let long = |length: usize, rest: &str| "a".repeat(length - around - rest.len());
    for (length, open, runs) in [(MOST / 4, true, 4), (MOST / 4 + 1, false, 3)] {
        let long_target = (String::new(), long(length, "id=tako-1:tako=1"));
        let long_name = (format!("id={}", long(length, "id=b")), "b".to_owned());
        for (pairs, target) in [long_target, long_name] {
            let mut term = Terminal::new(20, 2);
            term.osc8_hyperlink(&[b"8", pairs.as_bytes(), target.as_bytes()]);
            term.feed(b"x\x1b[Cx\x1b[Cx\x1b[Cx\x1b[Cx\x1b[Cx");
            if !open {
                term.feed(b"\x1b]8;;\x07");
            }
            let restore = term.replay_state();
            let most = MOST + usize::from(open) * MOST / 4;
            assert!(restore.len() < most + 1000, "{}", restore.len());
            let is_open = |raw: &[u8]| raw != b"8;;";
            let is: Vec<_> = link_commands(&restore).into_iter().map(is_open).collect();
            let mut should = [true, false].repeat(runs);
            should.extend(open.then_some(true));
            assert_eq!(is, should, "{runs} runs, a target of {}", target.len());
        }
    }
}

/// A command has a longest length, and the destination cuts what is longer. A
/// link that has no room for a made-up name comes back without one, and one
/// that has no room for all of its target does not come back.
#[test]
fn a_restore_shortens_no_target() {
    let name = "id=tako-1:tako=1;".len();
    let longest = MAX_OSC_RAW_BYTES - "8;;".len();
    let with_name = MAX_OSC_RAW_BYTES - "8;".len() - name;
    for (length, named) in [(longest, false), (with_name + 1, false), (with_name, true)] {
        let mut term = Terminal::new(10, 2);
        let target = format!("{}b", "a".repeat(length - 1));
        term.osc8_hyperlink(&[b"8", b"", target.as_bytes()]);
        term.feed(b"A");
        let restore = term.replay_state();
        let mut commands = link_commands(&restore);
        commands.retain(|raw| *raw != b"8;;");
        // For the character, and for the next one.
        assert_eq!(commands.len(), 2);
        for raw in commands {
            assert!(raw.len() <= MAX_OSC_RAW_BYTES && raw.ends_with(target.as_bytes()));
            assert_eq!(raw.len() == "8;".len() + name + length, named);
        }
    }

    // Each of these bytes becomes a character of three.
    let mut term = Terminal::new(10, 2);
    term.osc8_hyperlink(&[b"8", b"", &vec![0xff; longest / 3 + 1]]);
    term.feed(b"A");
    assert!(link_commands(&term.replay_state()).is_empty());
}
