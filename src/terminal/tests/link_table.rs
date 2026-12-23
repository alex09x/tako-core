/*
 * tako — Terminal emulator
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako
 * SPDX-License-Identifier: MIT
 */

//! A program can open links for ever, and of any length.

use crate::terminal::Terminal;
use crate::terminal::links::Links;

/// The longest name, and the longest target.
pub(super) const LONGEST: usize = 64 << 10;

/// The target of the link in a cell.
pub(super) fn target(term: &Terminal, row: usize, col: usize) -> Option<&str> {
    let cell = term.active_grid().get(row, col).unwrap();
    term.hyperlink_uri(cell.hyperlink?)
}

/// Of 8 KiB, with a number at the end.
fn long(number: usize) -> String {
    format!("{}/{number}", "a".repeat(8 << 10))
}

/// One line with a link, and every other one with a name.
pub(super) fn line(number: usize) -> String {
    let id = if number.is_multiple_of(2) { "" } else { "id=x" };
    format!("\x1b]8;{id};{}\x07{number}\x1b]8;;\x07\r\n", long(number))
}

/// What the links that there are take.
fn taken(links: &Links) -> usize {
    let targets = links.targets.iter().filter(|target| !target.is_empty());
    let targets: usize = targets.map(|target| 128 + target.len()).sum();
    targets + links.names.keys().map(|key| key.len()).sum::<usize>()
}

#[test]
fn links_that_no_cell_has_are_forgotten() {
    let mut term = Terminal::new(10, 3);
    term.set_scrollback_capacity(4);
    term.feed(line(0).as_bytes());
    let mut most = 0;
    for number in 1..3000 {
        term.feed(line(number).as_bytes());
        assert_eq!(target(&term, 0, 0), Some(&*long(number - 1)));
        assert_eq!(target(&term, 1, 0), Some(&*long(number)));
        most = most.max(term.links.targets.len());
        assert_eq!(term.links.bytes, taken(&term.links));
        if number == 1500 {
            most = 0;
        }
    }
    // 4 MiB of them wait for the next time. These are 340.
    assert!((300..360).contains(&most), "{most}");

    // Its name does not lead to the link that has its number now.
    term.feed(line(1).as_bytes());
    assert_eq!(target(&term, 1, 0), Some(&*long(1)));
}

/// It does not stay as large as it once was.
#[test]
fn a_table_gets_small_again() {
    let mut term = Terminal::new(10, 2);
    term.set_scrollback_capacity(4);
    for number in 0..30_000 {
        term.feed(format!("\x1b]8;id=x;http://{number}\x07x\r").as_bytes());
    }
    assert!(term.links.targets.len() > 20_000);
    for number in 0..1000 {
        term.feed(line(number).as_bytes());
    }
    let Links { targets, names, .. } = &term.links;
    assert!(targets.capacity() < 1000, "{}", targets.capacity());
    assert!(names.capacity() < 1000, "{}", names.capacity());
}

/// On the screen that is not shown, and in the history.
#[test]
fn links_of_other_cells_stay() {
    let mut term = Terminal::new(10, 2);
    for link in ["first", "second", "third"] {
        term.feed(format!("\x1b]8;id={link};http://{link}\x07x\x1b]8;;\x07\r\n").as_bytes());
    }
    term.feed(b"\x1b[?1049h");
    for number in 0..2000 {
        term.feed(line(number).as_bytes());
    }
    assert_eq!(target(&term, 0, 0), Some(&*long(1999)));
    term.feed(b"\x1b[?1049l");
    assert!(term.links.targets.len() < 360);
    assert_eq!(target(&term, 0, 0), Some("http://third"));
    let old: Vec<_> = (0..2)
        .map(|line| term.primary.scrollback_line(line).unwrap()[0].hyperlink)
        .collect();
    let uris: Vec<_> = old
        .iter()
        .map(|link| term.hyperlink_uri(link.unwrap()))
        .collect();
    assert_eq!(uris, [Some("http://second"), Some("http://first")]);

    // They still have their names.
    term.feed(b"\x1b]8;id=first;http://first\x07y");
    assert_eq!(term.current_hyperlink, old[1]);
}

/// Its cell is on the alternate screen, and those of the others go.
#[test]
fn a_link_of_the_alternate_screen_stays() {
    let mut term = Terminal::new(10, 3);
    term.feed(b"\x1b[?1049h\x1b]8;;http://first\x07x\x1b]8;;\x07\x1b[2;3r\x1b[2H");
    for number in 0..2000 {
        term.feed(line(number).as_bytes());
    }
    assert!(term.links.targets.len() < 360);
    assert_eq!(target(&term, 0, 0), Some("http://first"));
    assert_eq!(target(&term, 1, 0), Some(&*long(1999)));
}

/// A longer one is none, and its text does not belong to the link before it.
/// The longest is still one after a restore, which has a name for each.
#[test]
fn a_link_has_a_longest_length() {
    let id = |length: usize| format!("id={}", "b".repeat(length - "id=".len()));
    for (name, length, is_link) in [
        (String::new(), LONGEST, true),
        (String::new(), LONGEST + 1, false),
        (id(LONGEST), LONGEST, true),
        (id(LONGEST), LONGEST + 1, false),
        (id(LONGEST + 1), 1, false),
    ] {
        let uri = "a".repeat(length);
        let mut term = Terminal::new(10, 2);
        term.feed(b"\x1b]8;;http://before\x07x");
        term.feed(format!("\x1b]8;{name};{uri}\x07y").as_bytes());
        let mut restored = Terminal::new(10, 2);
        restored.feed(&term.replay_state());
        for term in [term, restored] {
            assert_eq!(target(&term, 0, 0), Some("http://before"));
            let is = target(&term, 0, 1);
            assert_eq!(is, is_link.then_some(&*uri), "{}, {length}", name.len());
            assert_eq!(term.plain_string(), "xy");
        }
    }
}

/// The others are none until some of these are gone.
#[test]
fn there_is_an_end_of_links() {
    // Each takes 128 bytes besides its text.
    assert_eq!(Links::default().most(), (256 << 20) / 128);
    let mut term = Terminal::new(100, 2);
    term.links = Links::with_room(8 << 20);
    let link = "a".repeat(LONGEST);
    let print = |term: &mut Terminal| {
        term.osc8_hyperlink(b"", link.clone());
        term.feed(b"x");
        term.current_hyperlink.is_some()
    };
    let opened = (0..200).filter(|_| print(&mut term)).count();
    assert_eq!(opened, (8 << 20) / (LONGEST + 128));

    // All but 27. This is found out after 4 MiB more.
    term.feed(b"\x1b[H\x1b[K");
    let refused = (0..100).filter(|_| !print(&mut term)).count();
    assert!(refused <= 64, "{refused}");
}
