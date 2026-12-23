/*
 * tako — Terminal emulator
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako
 * SPDX-License-Identifier: MIT
 */

//! The links in a checkpoint.

use super::reader::Reader;
use super::types::{
    CheckpointError, HYPERLINK_ID_ENTRY, MIN_BYTES_PER_HYPERLINK_ID, MIN_BYTES_PER_LENGTH_PREFIXED,
    STRING_SPINE, map_spine,
};
use super::writer::Writer;
use crate::terminal::Terminal;
use crate::terminal::links::Links;

/// The most that engines which know no version after 7 can read.
const MOST_BEFORE_8: usize = 100_000;

/// What the names lack: since version 8 they have their keys, before it they
/// were the ids that programs gave their links.
fn key(version: u32) -> &'static str {
    if version >= 8 { "" } else { "id=" }
}

/// The links of a terminal as a checkpoint has them: only those of cells and
/// the open one, with the numbers 1, 2, 3 and so on. First come the ones with
/// a name, in the order in which programs opened them.
pub(super) struct SavedLinks<'t> {
    version: u32,
    targets: Vec<&'t str>,
    names: Vec<(&'t str, u32)>,
    open: Option<u32>,
}

impl<'t> SavedLinks<'t> {
    /// Also returns which number every link of the terminal has here. 0 is
    /// none.
    pub(super) fn of(term: &'t Terminal, version: u32) -> (Self, Vec<u32>) {
        let mut named: Vec<_> = term.links.names.iter().collect();
        named.sort_unstable_by_key(|(_, named)| named.order);
        let mut waiting = term.used_links();
        let mut numbers = vec![0; waiting.len()];
        let mut targets = Vec::new();
        let first = named.iter().map(|(_, named)| named.link);
        for link in first.chain(1..waiting.len() as u32) {
            let target = term.links.target(link);
            if let Some(target) = target.filter(|_| std::mem::take(&mut waiting[link as usize])) {
                targets.push(target);
                numbers[link as usize] = targets.len() as u32;
            }
        }

        let number = |link: u32| numbers.get(link as usize).copied().filter(|&n| n > 0);
        let names = named.iter().filter_map(|(named, of)| {
            let (name, _) = named.split_once(';')?;
            Some((name.strip_prefix(key(version))?, number(of.link)?))
        });
        let mut names: Vec<(&str, u32)> = names.collect();
        if version < 8 {
            // An id had one link there: the first one that a program gave it.
            names.sort_unstable();
            names.dedup_by_key(|(id, _)| *id);
        }
        let links = Self {
            version,
            targets,
            names,
            open: term.current_hyperlink.and_then(number),
        };
        (links, numbers)
    }

    /// Whether the engines that this version is for can read them.
    pub(super) fn can_be_read(&self) -> bool {
        self.version >= 8 || self.targets.len() <= MOST_BEFORE_8
    }

    /// What [`read_links`] charges for them.
    pub(super) fn cost(&self) -> u64 {
        let targets = self.targets.iter().map(|target| target.len());
        let names = self.names.iter().map(|&(name, link)| {
            let target = self.targets[link as usize - 1];
            key(self.version).len() + name.len() + ";".len() + target.len()
        });
        targets.chain(names).sum::<usize>() as u64
            + self.targets.len() as u64 * STRING_SPINE
            + map_spine(self.names.len() as u64, HYPERLINK_ID_ENTRY)
    }

    pub(super) fn write(&self, w: &mut Writer) {
        w.write_u32(self.targets.len() as u32);
        for target in &self.targets {
            w.write_string(target);
        }
        w.write_u32(self.names.len() as u32);
        for &(name, link) in &self.names {
            w.write_string(name);
            w.write_u32(link);
        }
        w.write_bool(self.open.is_some());
        if let Some(link) = self.open {
            w.write_u32(link);
        }
    }
}

/// Reads them into these `links`, which are empty and have a limit, and the
/// open one. A damaged checkpoint can have any number in it.
pub(super) fn read_links(
    r: &mut Reader<'_>,
    version: u32,
    mut links: Links,
) -> Result<(Links, Option<u32>), CheckpointError> {
    let within = |has_room: bool| {
        let full = CheckpointError::AllocationLimitExceeded;
        has_room.then_some(()).ok_or(full)
    };
    let count = r.read_u32()? as usize;
    r.check_count(count, MIN_BYTES_PER_LENGTH_PREFIXED)?;
    within(count <= links.most())?;
    r.charge_spine(count, STRING_SPINE)?;
    links.targets.reserve_exact(count);
    for _ in 0..count {
        within(links.read(r.read_str_budgeted()?))?;
    }

    let named = r.read_u32()? as usize;
    r.check_count(named, MIN_BYTES_PER_HYPERLINK_ID)?;
    // A link has no second name.
    let mut waiting = vec![true; count + 1];
    let most = named.min(count);
    r.charge(map_spine(most as u64, HYPERLINK_ID_ENTRY))?;
    links.names.reserve(most);
    let key = key(version);
    for _ in 0..named {
        let name = r.read_str_budgeted()?;
        let link = r.read_u32()?;
        let target = links.target(link);
        if let Some(target) = target.filter(|_| std::mem::take(&mut waiting[link as usize])) {
            r.charge((key.len() + ";".len() + target.len()) as u64)?;
            let named = format!("{key}{name};{target}");
            within(links.read_name(named, link))?;
        }
    }
    links.count();
    let open = if r.read_bool()? {
        Some(r.read_u32()?).filter(|&link| links.target(link).is_some())
    } else {
        None
    };
    Ok((links, open))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a checkpoint with these links comes to, and what it is charged.
    fn read(
        links: Links,
        targets: &[&str],
        names: &[(&str, u32)],
    ) -> (Result<Links, CheckpointError>, u64) {
        let mut w = Writer::with_capacity(0, usize::MAX);
        let saved = SavedLinks {
            version: 8,
            targets: targets.to_vec(),
            names: names.to_vec(),
            open: None,
        };
        saved.write(&mut w);
        let mut r = Reader::new(&w.buf);
        let links = read_links(&mut r, 8, links);
        (links.map(|(links, _)| links), r.alloc)
    }

    /// Room for ten, and for 100 bytes of text.
    fn small() -> Links {
        Links::with_room(10 * 128 + 100)
    }

    #[test]
    fn links_of_a_checkpoint_have_the_limits_of_a_terminal() {
        let full = Some(CheckpointError::AllocationLimitExceeded);
        // A number takes room, also if it is no link.
        let (links, charged) = read(small(), &[""; 11], &[]);
        assert_eq!((links.err(), charged), (full.clone(), 0));
        assert_eq!(read(small(), &[""; 10], &[]).0.err(), None);

        let (longest, short) = ("a".repeat(91), "bbbbb");
        let mut targets = [["a"; 9].as_slice(), &[&longest]].concat();
        assert_eq!(read(small(), &targets, &[]).0.err(), None);
        targets[0] = "aa";
        assert_eq!(read(small(), &targets, &[]).0.err(), full);

        // The name of a link has its target, too.
        let mut names: Vec<_> = (1..=5).map(|link| ("id=x", link)).collect();
        let links = read(small(), &[short; 10], &names).0.ok().unwrap();
        assert_eq!((links.names.len(), links.bytes), (1, 10 * 128 + 50 + 10));
        for (name, link) in names.iter_mut() {
            *name = ["id=1", "id=2", "id=3", "id=4", "id=5"][*link as usize - 1];
        }
        let links = read(small(), &[short; 10], &names).0.ok().unwrap();
        assert_eq!((links.names.len(), links.bytes), (5, 10 * 128 + 100));
        names[4].0 = "id=55";
        assert_eq!(read(small(), &[short; 10], &names).0.err(), full);
    }

    #[test]
    fn a_link_has_one_name() {
        let mut names = vec![("id=a", 0), ("id=b", 2), ("id=c", 2), ("id=d", 3)];
        names.extend([("id=e", 1); 1000]);
        let (links, charged) = read(small(), &["x", "y"], &names);
        let links = links.ok().unwrap();
        let mut names: Vec<_> = links.names.iter().collect();
        names.sort_unstable_by_key(|(_, named)| named.link);
        let names: Vec<_> = names
            .iter()
            .map(|(key, named)| (&***key, named.link))
            .collect();
        assert_eq!(names, [("id=e;x", 1), ("id=b;y", 2)]);
        // Two of them have room, however many there are.
        assert!(links.names.capacity() < 10);
        assert!(charged < 2 * STRING_SPINE + 2 * HYPERLINK_ID_ENTRY + 5000);
    }
}
