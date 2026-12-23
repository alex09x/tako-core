/*
 * tako — Terminal emulator
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako
 * SPDX-License-Identifier: MIT
 */

//! What a checkpoint has of the links, for this engine and for older ones.

use super::link_table::{LONGEST, line, target};
use crate::terminal::Terminal;
use crate::terminal::checkpoint::{CheckpointError, HEADER_SIZE, crc32};
use crate::terminal::links::Named;

fn exported(term: &Terminal, version: u32) -> Vec<u8> {
    term.export_checkpoint_version(version, 0).unwrap()
}

fn imported(checkpoint: &[u8]) -> Terminal {
    let mut term = Terminal::new(10, 2);
    term.import_checkpoint(checkpoint).unwrap();
    term
}

/// This checkpoint, with other bytes in the only place that has these.
fn forged(checkpoint: &[u8], from: &[u8], to: &[u8]) -> Vec<u8> {
    let places = checkpoint.windows(from.len()).enumerate();
    let places: Vec<_> = places.filter(|(_, bytes)| *bytes == from).collect();
    let [(at, _)] = places[..] else {
        panic!("{} places", places.len())
    };
    let mut forged = [&checkpoint[..at], to, &checkpoint[at + from.len()..]].concat();
    let length = (forged.len() - HEADER_SIZE) as u32;
    forged[12..16].copy_from_slice(&length.to_le_bytes());
    let checksum = crc32(&forged[HEADER_SIZE..]);
    forged[16..20].copy_from_slice(&checksum.to_le_bytes());
    forged
}

/// The targets in a checkpoint: how many there are, then each with its length.
fn targets(count: u32, targets: &[&str]) -> Vec<u8> {
    let mut bytes = count.to_le_bytes().to_vec();
    for target in targets {
        bytes.extend((target.len() as u32).to_le_bytes());
        bytes.extend(target.as_bytes());
    }
    bytes
}

/// Every cell can have a link of its own. Engines that know no version after 7
/// read 100,000 at the most.
#[test]
fn an_older_version_has_fewer_links() {
    let mut term = Terminal::new(1000, 101);
    let print = |n: usize| format!("\x1b]8;;http://{n}\x07x");
    let text: String = (0..100_000).map(print).collect();
    term.feed(text.as_bytes());
    // No cell has the first one any more, so it does not count.
    term.feed(b"\x1b[H\x1b]8;;http://first\x07x");
    let is = imported(&exported(&term, 7));
    assert_eq!(is.links.targets.len(), 100_000);
    assert_eq!(target(&is, 0, 0), Some("http://first"));
    assert_eq!(target(&is, 99, 999), Some("http://99999"));

    term.feed(b"\x1b[101H\x1b]8;;http://last\x07x");
    let refused =
        CheckpointError::InvalidData("more than 100000 links require checkpoint version 8");
    for version in [2, 7] {
        let is = term.export_checkpoint_version(version, 0);
        assert_eq!(is, Err(refused.clone()));
        let is = term.measure_checkpoint_version(version, 0);
        assert_eq!(is, Err(refused.clone()));
    }
    let is = imported(&exported(&term, 8));
    assert_eq!(target(&is, 50, 7), Some("http://50007"));
    assert_eq!(target(&is, 100, 0), Some("http://last"));
}

/// They have the numbers 1, 2, 3 there, and those with a name come first.
#[test]
fn a_checkpoint_has_only_the_links_of_cells() {
    let mut term = Terminal::new(10, 2);
    for (pairs, uri) in [("", "a"), ("", "b"), ("id=1", "c"), ("id=2", "d")] {
        term.feed(format!("\x1b]8;{pairs};{uri}\x07x").as_bytes());
    }
    // The first and the third go, and no cell has the last one yet.
    term.feed(b"\x1b]8;;\x07\x1b[H \x1b[C \x1b[2H\x1b]8;id=3;e\x07");
    for version in [7, 8] {
        let mut next = imported(&exported(&term, version));
        assert_eq!(next.links.targets, ["d", "e", "b"]);
        let mut names: Vec<_> = next.links.names.keys().map(|key| &**key).collect();
        names.sort_unstable();
        assert_eq!(names, ["id=2;d", "id=3;e"]);
        next.feed(b"x");
        let cells = [(0, 0), (0, 1), (0, 2), (0, 3), (1, 0)];
        let is = cells.map(|(row, col)| target(&next, row, col));
        assert_eq!(is, [None, Some("b"), None, Some("d"), Some("e")]);
    }
}

/// Before version 8 an id has one link there: the first one that is left. A
/// later one can have a lower number, after a link that is gone.
#[test]
fn an_id_has_its_first_link_in_an_older_version() {
    let of_x = |term: &Terminal| {
        let names = imported(&exported(term, 7)).links.names;
        let mut names = names.into_keys().filter(|key| key.starts_with("id=x;"));
        let name = names.next().unwrap();
        assert_eq!(names.next(), None);
        name
    };
    let mut term = Terminal::new(10, 3);
    term.set_scrollback_capacity(0);
    term.feed(b"\x1b]8;;http://gone\x07x\x1b[2H\x1b]8;id=x;http://first\x07x");
    term.feed(b"\x1b]8;id=y;http://other\x07x");
    term.feed(b"\x1b[H\x1b]8;;\x07 ");
    // The first link after 4 MiB of them can have any number that is free.
    let long = format!("\x1b[3H\x1b]8;;{}\x07x", "a".repeat(LONGEST));
    term.feed(long.repeat(64).as_bytes());
    term.feed(b"\x1b[H\x1b]8;id=x;http://second\x07x");
    let number = |row| term.active_grid().get(row, 0).unwrap().hyperlink;
    assert!(number(0) < number(1));
    assert_eq!(&*of_x(&term), "id=x;http://first");

    let mut next = imported(&exported(&term, 8));
    assert_eq!(&*of_x(&next), "id=x;http://first");
    next.feed(b"\x1b[2H\x1b]8;id=x;http://third\x07x");
    assert_eq!(&*of_x(&next), "id=x;http://second");
}

/// The older engines take every name for the id of a program. One from a restore
/// is none: no program can mean that link.
#[test]
fn a_name_from_a_restore_is_not_in_an_older_version() {
    let mut term = Terminal::new(10, 2);
    term.feed(b"\x1b]8;tako=1;http://a\x07x\x1b]8;id=2;http://a\x07x");
    let (restored, id) = ("tako=1;http://a", "id=2;http://a");
    for (version, names) in [(7, vec![id]), (8, vec![id, restored])] {
        let next = imported(&exported(&term, version));
        let mut is: Vec<_> = next.links.names.keys().map(|key| &**key).collect();
        is.sort_unstable();
        assert_eq!(is, names);
        let links = [0, 1].map(|col| next.active_grid().get(0, col).unwrap().hyperlink);
        assert!(links[0].is_some() && links[0] != links[1]);
    }
}

/// As many as a terminal can have. The memory for more is not even reserved.
#[test]
fn a_checkpoint_with_too_many_links_is_refused() {
    let mut term = Terminal::new(10, 2);
    term.feed(b"\x1b]8;;http://a\x07x");
    let count = 256 * 1024 * 1024 / 128 + 1;
    let many = targets(count, &vec![""; count as usize]);
    let checkpoint = forged(&exported(&term, 8), &targets(1, &["http://a"]), &many);
    let refused = Err(CheckpointError::AllocationLimitExceeded);
    assert_eq!(term.import_checkpoint(&checkpoint), refused);
    assert_eq!(target(&term, 0, 0), Some("http://a"));
}

/// A cell of a checkpoint can have a link that is none here. Nobody else gets
/// its number then: the cell would belong to that link.
#[test]
fn a_number_in_a_cell_is_not_free() {
    let mut term = Terminal::new(10, 2);
    term.feed(b"\x1b]8;id=x;http://a\x07x\x1b]8;;http://b\x07y\x1b]8;id=x;http://a\x07");
    term.links.targets[0] = "a".repeat(LONGEST + 1);
    let name = format!("id={};http://b", "x".repeat(LONGEST));
    let named = Named { link: 2, order: 9 };
    term.links.names.insert(name.into(), named);
    let mut next = imported(&exported(&term, 8));
    assert_eq!(next.current_hyperlink, None);
    assert!(next.links.names.is_empty());
    assert_eq!(next.links.bytes, 128 + "http://b".len());
    // That cell has no link at all in the next checkpoint.
    let after = imported(&exported(&next, 7));
    let links = [0, 1].map(|col| after.active_grid().get(0, col).unwrap().hyperlink);
    assert_eq!(links, [None, Some(1)]);

    next.feed(b"\x1b[?1049h");
    for number in 0..1200 {
        next.feed(line(number).as_bytes());
    }
    next.feed(b"\x1b[?1049l");
    assert!(next.links.targets.len() < 360);
    let is = [0, 1].map(|col| target(&next, 0, col));
    assert_eq!(is, [None, Some("http://b")]);
}

/// The next link has the number that these cells had.
#[test]
fn a_cell_with_a_link_that_does_not_exist_has_none() {
    let mut term = Terminal::new(10, 2);
    term.feed(b"\x1b]8;id=1;http://a\x07a\x1b]8;;http://b\x07b\r\n\n");
    term.feed(b"\x1b[Hb\x1b[?1049h\x1b[Hb\x1b]8;id=1;http://a\x07a");
    let two = targets(2, &["http://a", "http://b"]);
    let one = targets(1, &["http://a"]);
    let mut next = imported(&forged(&exported(&term, 8), &two, &one));
    next.feed(b"\x1b]8;;http://c\x07c");
    let is = [0, 1, 2].map(|col| target(&next, 0, col));
    assert_eq!(is, [None, Some("http://a"), Some("http://c")]);
    next.feed(b"\x1b[?1049l");
    assert_eq!(target(&next, 0, 0), None);
    let old = next.primary.scrollback_line(0).unwrap();
    let old = [0, 1].map(|col| old[col].hyperlink.and_then(|link| next.hyperlink_uri(link)));
    assert_eq!(old, [Some("http://a"), None]);
}

#[test]
fn an_open_link_that_does_not_exist_is_none() {
    let mut term = Terminal::new(10, 2);
    term.feed(b"\x1b]8;;http://a\x07");
    // No names, and the link with this number is open.
    let open = |link: u32| {
        let rest = [&[0, 0, 0, 0, 1], &link.to_le_bytes()[..]].concat();
        [targets(1, &["http://a"]), rest].concat()
    };
    for (link, is) in [(1, Some("http://a")), (0, None), (2, None), (7, None)] {
        let mut next = imported(&forged(&exported(&term, 8), &open(1), &open(link)));
        next.feed(b"x\x1b]8;;http://b\x07y");
        assert_eq!(target(&next, 0, 0), is);
        assert_eq!(target(&next, 0, 1), Some("http://b"));
    }
}
