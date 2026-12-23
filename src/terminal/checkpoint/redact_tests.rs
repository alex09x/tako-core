/*
 * tako — Terminal emulator
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako
 * SPDX-License-Identifier: MIT
 */

use std::collections::BTreeSet;
use std::ops::Range;

use base64::Engine as _;

use super::api::declared_version;
use super::crc::crc32;
use super::types::{CheckpointError, HEADER_SIZE, MIN_EXPORT_VERSION};
use super::{export, export_version, import, version};
use crate::grid::{Cell, Color};
use crate::parser::Parser;
use crate::terminal::{ScreenBuffer, Terminal};

const SECRET: &str = "sk-7f3a9c";

/// Every word that begins with `sk-`.
fn keys(text: &str) -> Vec<Range<usize>> {
    let starts = text.match_indices("sk-").map(|(at, _)| at);
    let end = |at: usize| text[at..].find(' ').map_or(text.len(), |len| at + len);
    starts.map(|at| at..end(at)).collect()
}

fn redacted(term: &Terminal) -> Terminal {
    let data = Terminal::redact_checkpoint(&export(term).unwrap(), keys).unwrap();
    import(&data).unwrap()
}

fn fed(cols: usize, rows: usize, bytes: &str) -> Terminal {
    let mut term = Terminal::new(cols, rows);
    term.feed(bytes.as_bytes());
    term
}

fn screen(term: &Terminal) -> Vec<String> {
    term.buffer_text().lines().map(str::to_owned).collect()
}

#[test]
fn a_secret_becomes_stars_and_keeps_its_colours() {
    let term = redacted(&fed(30, 2, "key \x1b[31msk-1\x1b[0m end\r\nnothing"));
    assert_eq!(screen(&term), ["key **** end", "nothing"]);
    let color = |col| term.active_grid().get(0, col).unwrap().fg;
    assert_eq!(color(3), Color::Default);
    assert!((4..8).all(|col| color(col) == Color::Indexed(1)));
    // REP prints the last character again, also when it is on no screen any
    // more. After this it cannot.
    let term = fed(30, 1, "sk-1\x1b[2K");
    for (mut term, shown) in [(redacted(&term), ""), (term, "    11")] {
        term.feed(b"\x1b[2b");
        assert_eq!(screen(&term), [shown]);
    }
}

#[test]
fn a_line_ends_with_what_was_printed_last() {
    let mut asked = Vec::new();
    let ask = |text: &str| {
        asked.push(text.to_owned());
        // The line feed, and a blank before it.
        std::iter::once(text.trim_end().len()..text.len()).collect()
    };
    // The third line is wrapped, and has been erased from its last blank on.
    let term = fed(5, 6, "a \r\n\r\nb\x1b[4Gc\r\n12345678 \x1b[1D\x1b[K\r\nend");
    let data = Terminal::redact_checkpoint(&export(&term).unwrap(), ask).unwrap();
    assert_eq!(asked, ["a \n", "b  c\n", "12345678\n", "end\n", "tako"]);
    let term = import(&data).unwrap();
    assert_eq!(screen(&term), ["a*", "", "b  c", "12345678", "end"]);
}

#[test]
fn a_secret_goes_on_over_the_rows_of_its_line() {
    // Two rows of it are in the history already.
    let term = redacted(&fed(6, 3, "a sk-1234567890 b\r\nsk-5\r\n6"));
    assert_eq!(term.primary.scrollback_len(), 2);
    assert_eq!(screen(&term), ["a ************* b", "****", "6"]);
    assert_eq!(
        term.primary.retained_row(1),
        (&*term.primary.scrollback[1].cells, true)
    );

    // The next line is another one, however close it is.
    let term = redacted(&fed(4, 2, "sk-1\r\n2345"));
    assert_eq!(screen(&term), ["****", "2345"]);
}

#[test]
fn a_secret_of_wide_characters_has_its_place() {
    let mut term = fed(8, 2, "sk-世x世q\u{301} é");
    let row = |term: &Terminal, row| {
        let cells = term.primary.row_cells(row).iter();
        let show = |c: char| if c == '\0' { '_' } else { c };
        cells.map(|cell| show(cell.char)).collect::<String>()
    };
    assert_eq!(
        (row(&term, 0), row(&term, 1)),
        ("sk-世 x世 ".into(), "q é_____".into())
    );
    term = redacted(&term);
    assert_eq!(
        (row(&term, 0), row(&term, 1)),
        ("***＊ *＊ ".into(), "* é_____".into())
    );
    assert!(term.primary.row_cells(1)[0].grapheme == 0);
}

/// What the rows of a terminal look like without their characters, when it has
/// `cols` columns.
fn layout(term: &Terminal, cols: usize) -> (Vec<String>, (usize, usize)) {
    let mut term = import(&export(term).unwrap()).unwrap();
    term.resize(cols, 20);
    let grid = &term.primary;
    let kind = |cell: &Cell| match cell {
        _ if cell.is_wide_spacer => '<',
        _ if cell.is_wide_spacer_head => '#',
        _ if grid.cell_is_wide(cell) => 'W',
        _ if grid.is_narrowed(cell) => 'n',
        _ if cell.char == '\0' => '_',
        _ => '.',
    };
    let rows = (0..grid.retained_rows()).map(|row| {
        let (cells, wrapped) = grid.retained_row(row);
        let mark = if wrapped { "+" } else { "" };
        mark.chars().chain(cells.iter().map(kind)).collect()
    });
    (rows.collect(), term.cursor())
}

#[test]
fn a_line_with_stars_is_wrapped_like_the_one_before() {
    // The watch is wide, and U+FE0E makes it narrow. The heart is narrow, and
    // U+FE0F makes it wide.
    let line = "sk-世x⌚\u{fe0e}世⌚\u{fe0e}❤\u{fe0f}🇺🇸 end";
    let stars = "***＊*⭐\u{fe0e}＊⭐\u{fe0e}＊＊ end";
    for (cols, rows) in [(1, 20), (1, 2), (3, 20), (4, 20), (4, 2), (5, 2), (30, 2)] {
        let term = fed(cols, rows, &format!("{line}\r\nnext"));
        assert_eq!(screen(&term)[..2], [line, "next"]);
        let hidden = redacted(&term);
        assert_eq!(screen(&hidden)[..2], [stars, "next"]);
        for to in 1..=20 {
            assert_eq!(layout(&hidden, to), layout(&term, to), "{cols} to {to}");
        }
    }
}

#[test]
fn both_screens_are_searched() {
    let mut term = redacted(&fed(20, 2, "main sk-1\x1b[?1049h\x1b[Hother sk-23"));
    assert_eq!(term.active_screen(), ScreenBuffer::Alternate);
    assert_eq!(screen(&term)[0], "other *****");
    term.feed(b"\x1b[?1049l");
    assert_eq!(screen(&term)[0], "main ****");
}

/// A terminal that has the secret in every other text that a checkpoint has,
/// and how many those are.
fn with_secret_texts() -> (Terminal, usize) {
    let coded = base64::engine::general_purpose::STANDARD.encode(SECRET);
    let mut term = Terminal::new(40, 4);
    term.set_answerback(SECRET);
    term.set_xtversion(SECRET);
    let texts = [
        // The title, also as one of those put aside, and two directories.
        format!("\x1b]2;{SECRET}\x07\x1b[22t\x1b]7;file:///{SECRET}\x07"),
        // A command line of a shell.
        format!("\x1b]133;A\x07$ \x1b]133;B\x07{SECRET}\x1b]133;C\x07\r\n"),
        // A link and its name.
        format!("\x1b]8;id={SECRET};x:{SECRET}\x07link\x1b]8;;\x07"),
        // The states of three programs.
        format!("\x1b]7501;state=idle:id=a:title={coded}:msg={coded}\x07"),
        format!("\x1b]7501;state=idle:id={SECRET}\x07"),
        format!("\x1b]7501;state=idle:id=b:app={SECRET}\x07"),
    ];
    texts.iter().for_each(|text| term.feed(text.as_bytes()));
    (term, 2 + 4 + 1 + 2 + 4)
}

/// How often it is in the bytes of a checkpoint. The text of cells is not
/// found by this.
fn occurrences(data: &[u8]) -> usize {
    let secret = SECRET.as_bytes();
    data.windows(secret.len())
        .filter(|part| *part == secret)
        .count()
}

#[test]
fn every_text_of_a_checkpoint_is_searched() {
    let (term, texts) = with_secret_texts();
    for version in MIN_EXPORT_VERSION..=version() {
        let data = export_version(&term, version, 0).unwrap();
        if version == self::version() {
            assert_eq!(occurrences(&data), texts);
        }
        let data = Terminal::redact_checkpoint(&data, keys).unwrap();
        assert_eq!(occurrences(&data), 0, "version {version}");
    }

    // Each of them is a text of its own.
    let mut asked = BTreeSet::new();
    let ask = |text: &str| {
        asked.insert(text.to_owned());
        Vec::new()
    };
    Terminal::redact_checkpoint(&export(&term).unwrap(), ask).unwrap();
    let (directory, target) = (format!("file:///{SECRET}"), format!("x:{SECRET}"));
    let line = format!("$ {SECRET}\n");
    let texts = [&line, "a", "b", &directory, "link\n", SECRET, &target];
    assert_eq!(asked.iter().collect::<Vec<_>>(), texts);

    let term = redacted(&term);
    let stars = "*".repeat(SECRET.len());
    assert_eq!(term.title(), stars);
    assert_eq!(term.title_stack.items(), std::slice::from_ref(&stars));
    assert_eq!(term.answerback, stars);
    assert_eq!(term.last_cwd.as_deref(), Some(&*format!("file:///{stars}")));
    let command = term.commands.records().next().unwrap();
    assert_eq!(command.input.as_deref(), Some(&*stars));
    assert_eq!(command.cwd, term.last_cwd);
    let link = term.primary.get(1, 0).unwrap().hyperlink.unwrap();
    assert_eq!(term.hyperlink_uri(link), Some(&*format!("x:{stars}")));
    assert!(term.links.names.is_empty());
    let records: Vec<_> = term.program_status.records.values().collect();
    let [record] = records[..] else {
        panic!("{records:?}")
    };
    assert_eq!(
        (record.title.as_ref(), record.msg.as_ref()),
        (Some(&stars), Some(&stars))
    );
}

#[test]
fn what_has_come_only_in_part_goes() {
    for start in ["\x1b]2;", "\x1b]52;c;", "\x1b_G", "\x1bP+q", "\x1b_Ga=T;"] {
        let mut term = fed(20, 2, &format!("text {start}{SECRET}"));
        assert_eq!(occurrences(&export(&term).unwrap()), 1, "{start:?}");
        // It goes even if there is nothing else to find.
        let data = Terminal::redact_checkpoint(&export(&term).unwrap(), |_| Vec::new());
        let data = data.unwrap();
        assert_eq!(occurrences(&data), 0, "{start:?}");
        term = import(&data).unwrap();
        term.feed(b"more");
        assert_eq!(screen(&term)[0], "text more", "{start:?}");
    }
}

/// What the function leaves of a checkpoint without a secret: it has no part of
/// an escape sequence, and nothing for REP.
fn resting(data: &[u8]) -> Vec<u8> {
    let version = declared_version(data);
    let mut term = import(data).unwrap();
    term.parser = Parser::new();
    term.last_printed_char = None;
    export_version(&term, version, 0).unwrap()
}

#[test]
fn everything_else_stays_as_it_is() {
    let stays = |term: &Terminal, version: u32| {
        let data = export_version(term, version, 0).unwrap();
        // Some patterns match nothing at all, and do so everywhere.
        let nothing = |text: &str| vec![0..0, text.len()..text.len() + 1];
        let same = Terminal::redact_checkpoint(&data, nothing).unwrap();
        assert!(same == resting(&data), "version {version}");
    };
    let (mut term, _) = with_secret_texts();
    term.resize_with_cell_size(40, 4, 10, 20);
    term.feed("\r\n\n\n\x1b[1;4;58:5:3m世q\u{301}\x1b[0m\x1b]4;1;#123456\x07".as_bytes());
    term.feed(b"\x1b[?1049h\x1b[3;5Hx\x1b7\x1b[2;4r\x1b[?25l");
    for version in MIN_EXPORT_VERSION..=version() {
        stays(&term, version);
    }

    // Older versions have no room for an image.
    term.feed(b"\x1b_Ga=T,f=24,s=1,v=1;AAAA\x1b\\\x1b_Ga=t,f=24,s=1,v=1,i=7,m=1;AAAA\x1b\\");
    assert_eq!(term.graphics_placements.len(), 1);
    assert_eq!(term.graphics.pending().len(), 1);
    for version in 7..=version() {
        stays(&term, version);
    }
}

#[test]
fn the_first_version_becomes_the_second() {
    let second = export_version(&with_secret_texts().0, 2, 0).unwrap();
    // It has a selection at the end. No engine writes it any more.
    let mut first = [&second[..], &[0]].concat();
    let payload = &first[HEADER_SIZE..];
    let (len, crc) = (payload.len() as u32, crc32(payload));
    first[4..8].copy_from_slice(&1u32.to_le_bytes());
    first[12..16].copy_from_slice(&len.to_le_bytes());
    first[16..20].copy_from_slice(&crc.to_le_bytes());
    let same = Terminal::redact_checkpoint(&first, |_| Vec::new()).unwrap();
    assert!(same == resting(&second));
}

#[test]
fn parts_can_come_in_any_order_and_be_wrong() {
    let data = export(&fed(20, 1, "abcdefghij")).unwrap();
    let redacted = |parts: &[(usize, usize)]| {
        let mut asked = Vec::new();
        let find = |text: &str| {
            asked.push(text.to_owned());
            let parts = parts.iter().map(|&(start, end)| start..end);
            parts.filter(|_| text != "tako").collect()
        };
        let data = Terminal::redact_checkpoint(&data, find).unwrap();
        // The other one is the terminal's name.
        assert_eq!(asked, ["abcdefghij\n", "tako"]);
        screen(&import(&data).unwrap()).remove(0)
    };
    assert_eq!(redacted(&[(8, 9), (1, 3), (2, 4), (4, 5)]), "a****fgh*j");
    assert_eq!(redacted(&[(1, 6), (2, 3)]), "a*****ghij");
    assert_eq!(
        redacted(&[(3, 3), (5, 4), (12, 15), (10, 11)]),
        "abcdefghij"
    );
    assert_eq!(redacted(&[(9, 15), (0, 0)]), "abcdefghi*");
}

#[test]
fn a_damaged_checkpoint_is_refused() {
    let mut data = export(&fed(20, 1, SECRET)).unwrap();
    *data.last_mut().unwrap() ^= 1;
    let result = Terminal::redact_checkpoint(&data, |_| panic!("nothing to search"));
    assert!(matches!(
        result,
        Err(CheckpointError::ChecksumMismatch { .. })
    ));
}
