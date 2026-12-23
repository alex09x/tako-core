/*
 * tako — Terminal emulator core library
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako
 * SPDX-License-Identifier: MIT
 */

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
        let mut names: Vec<_> = next.links.names.keys().map(|key| &**key).collect();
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
    const RUNS: usize = 1100;
    // To open a link and to close it.
    let around = "\x1b]8;;\x1b\\\x1b]8;;\x1b\\".len();
    let long = |length: usize, rest: &str| "a".repeat(length - around - rest.len());
    let room = MOST / 1024;
    for (length, open, runs) in [(room, true, 1024), (room + 1, false, 1023)] {
        let long_target = (String::new(), long(length, "id=tako-1:tako=1"));
        let long_name = (format!("id={}", long(length, "id=b")), "b".to_owned());
        for (pairs, target) in [long_target, long_name] {
            let mut term = Terminal::new(2 * RUNS, 2);
            term.osc8_hyperlink(pairs.as_bytes(), target.clone());
            term.feed(&b"x\x1b[C".repeat(RUNS));
            if !open {
                term.feed(b"\x1b]8;;\x07");
            }
            let restore = term.replay_state();
            let most = MOST + usize::from(open) * room;
            assert!(restore.len() < most + 10_000, "{}", restore.len());
            let is_open = |raw: &[u8]| raw != b"8;;";
            let is: Vec<_> = link_commands(&restore).into_iter().map(is_open).collect();
            let mut should = [true, false].repeat(runs);
            should.extend(open.then_some(true));
            assert_eq!(is, should, "{runs} runs, a target of {}", target.len());
        }
    }
}
