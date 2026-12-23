/*
 * tako — Terminal emulator
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako
 * SPDX-License-Identifier: MIT
 */

//! What a cell has besides its character and its colours: a link, and whether
//! programs have protected it from erasing.

use super::cells::Drawing;
use super::style::{sgr_into, style_of};
use crate::grid::Cell;
use crate::parser::MAX_OSC_RAW_BYTES;
use crate::terminal::{ProtectedMode, Terminal};
use std::borrow::Cow;
use std::collections::HashMap;

/// The most bytes that the links of cells take in a restore. Every run of them
/// names the target again, so a few cells with a long one could take any
/// number. The link that the program prints in comes on top of that.
const MAX_LINK_BYTES: usize = 64 * 1024 * 1024;

const CLOSE_LINK: &str = "\x1b]8;;\x1b\\";

/// What the next characters there get besides their colours.
pub(super) struct Marks<'t> {
    term: &'t Terminal,
    /// The names that programs gave their links, as `id=...;`.
    named: HashMap<u32, &'t str>,
    /// The link of the last cell.
    link: Option<u32>,
    /// It is open there, unless it had no room.
    is_open: bool,
    /// How many bytes the links may still take.
    link_room: usize,
    protected: bool,
}

impl<'t> Marks<'t> {
    pub(super) fn new(term: &'t Terminal) -> Self {
        let named = term.hyperlink_ids.iter().filter_map(|(key, &link)| {
            // The target follows the name there.
            let end = key.len().checked_sub(term.hyperlink_uri(link)?.len())?;
            let name = key.get(..end).filter(|name| name.starts_with("id="))?;
            Some((link, name))
        });
        Self {
            term,
            named: named.collect(),
            link: None,
            is_open: false,
            link_room: MAX_LINK_BYTES,
            protected: false,
        }
    }

    /// The name of a link and its target. It is opened again for every run of
    /// cells that has it, and without a name each time would make another
    /// link. The one that is made up has a key of its own, so that no program
    /// can come to use it. Other terminals know only `id`.
    ///
    /// This is asked for every run, also when there is no room left. Both can
    /// be very long, so nothing here may take longer because of that.
    fn name_and_target(&self, link: u32) -> Option<(Cow<'t, str>, &'t str)> {
        let target = self.term.hyperlink_uri(link)?;
        let name = match self.named.get(&link) {
            Some(&name) => Cow::Borrowed(name),
            None => Cow::Owned(format!("id=tako-{link}:tako={link};")),
        };
        // The destination cuts a command that is longer, and a part of a
        // target is another one.
        let fits = |name: &Cow<str>| "8;".len() + name.len() + target.len() <= MAX_OSC_RAW_BYTES;
        let name = [name, Cow::Borrowed(";")].into_iter().find(fits)?;
        Some((name, target))
    }
}

/// The sequence that begins this kind of protection, or ends any.
pub(super) fn protect(mode: ProtectedMode) -> &'static [u8] {
    match mode {
        ProtectedMode::Off => b"\x1b[0\"q",
        ProtectedMode::Dec => b"\x1b[1\"q",
        ProtectedMode::Iso => b"\x1bV",
    }
}

impl Drawing<'_> {
    /// All of a cell but its character.
    pub(super) fn pen(&mut self, cell: &Cell) {
        sgr_into(&mut self.out, style_of(cell));
        self.mark(cell.hyperlink, cell.protected);
    }

    /// The link of the next characters, and whether they are protected.
    #[inline]
    pub(super) fn mark(&mut self, link: Option<u32>, protected: bool) {
        if (link, protected) != (self.marks.link, self.marks.protected) {
            self.change_marks(link, protected);
        }
    }

    /// The link of what the program prints next. It always has room.
    pub(super) fn last_link(&mut self, link: Option<u32>) {
        self.marks.link_room = usize::MAX;
        if !self.marks.is_open {
            self.marks.link = None;
        }
        self.mark(link, false);
    }

    /// Returns false if there is no room for this link.
    fn open_link(&mut self, link: u32) -> bool {
        let Some((name, target)) = self.marks.name_and_target(link) else {
            return false;
        };
        let parts = ["\x1b]8;", &name, target, "\x1b\\"];
        // Another one or the end of it closes it.
        let bytes = parts.map(str::len).iter().sum::<usize>() + CLOSE_LINK.len();
        let Some(rest) = self.marks.link_room.checked_sub(bytes) else {
            return false;
        };
        self.marks.link_room = rest;
        for part in parts {
            self.out.extend_from_slice(part.as_bytes());
        }
        true
    }

    fn change_marks(&mut self, link: Option<u32>, protected: bool) {
        if link != self.marks.link {
            self.marks.link = link;
            let is_open = link.is_some_and(|link| self.open_link(link));
            if self.marks.is_open && !is_open {
                self.out.extend_from_slice(CLOSE_LINK.as_bytes());
            }
            self.marks.is_open = is_open;
        }
        if protected != self.marks.protected {
            self.marks.protected = protected;
            // Of the kind that no erase of the restore itself respects.
            let mode = if protected {
                ProtectedMode::Dec
            } else {
                ProtectedMode::Off
            };
            self.out.extend_from_slice(protect(mode));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_name_of_a_program_is_not_copied() {
        let mut term = Terminal::new(10, 2);
        term.feed(b"\x1b]8;id=x;http://a\x07x");
        let (name, target) = Marks::new(&term).name_and_target(1).unwrap();
        assert!(matches!(name, Cow::Borrowed("id=x;")), "{name:?}");
        assert_eq!(target, "http://a");
    }
}
