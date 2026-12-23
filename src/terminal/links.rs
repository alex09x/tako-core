/*
 * tako — Terminal emulator
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako
 * SPDX-License-Identifier: MIT
 */

//! The links of a terminal (OSC 8). A cell has the number of its link, and
//! programs can open any number of them.

use super::state::Terminal;
use std::collections::HashMap;

/// The longest that a target can be, and the longest that a name can be. A
/// host that asks for a row gets the target with every cell.
const LONGEST: usize = 64 * 1024;

/// What the links of a terminal can take together. A million usual ones do.
const MOST_BYTES: usize = 256 * 1024 * 1024;

/// What a link takes besides its text.
const SPINE: usize = 128;

/// When so much of new links has come, those that no cell has any more go.
const SWEEP_EVERY: usize = 4 * 1024 * 1024;

/// Whether neither of them is too long.
fn fits(name: &str, target: &str) -> bool {
    name.len().max(target.len()) <= LONGEST
}

/// A link with a name.
#[derive(Clone, Copy)]
pub(super) struct Named {
    pub(super) link: u32,
    /// Lower than that of any link which was opened later. The number does not
    /// tell that: it can have belonged to another link before.
    pub(super) order: u64,
}

pub(crate) struct Links {
    /// The target of link 1, of link 2 and so on. It is empty if that number
    /// is no link.
    pub(super) targets: Vec<String>,
    /// The links that were opened with a name, by that and their target as
    /// OSC 8 has them: `id=...;uri`. If one is opened again, after plain text
    /// for example, it is still the same link.
    pub(super) names: HashMap<Box<str>, Named>,
    /// The numbers that no cell has.
    pub(super) free: Vec<u32>,
    /// What all of them take.
    pub(super) bytes: usize,
    /// The most that they can take.
    room: usize,
    /// What has been opened since the last sweep.
    fresh: usize,
    /// The order of the next one with a name.
    order: u64,
}

impl Default for Links {
    fn default() -> Self {
        Self::with_room(MOST_BYTES)
    }
}

impl Links {
    pub(super) fn with_room(room: usize) -> Self {
        Self {
            targets: Vec::new(),
            names: HashMap::new(),
            free: Vec::new(),
            bytes: 0,
            room,
            fresh: 0,
            order: 0,
        }
    }

    /// How many can have room at the most.
    pub(super) fn most(&self) -> usize {
        self.room / SPINE
    }

    /// Whether there is room for so many bytes more. They are taken then.
    fn take(&mut self, bytes: usize) -> bool {
        self.fresh += bytes;
        let has_room = self.bytes + bytes <= self.room;
        self.bytes += if has_room { bytes } else { 0 };
        has_room
    }

    /// The next link of a checkpoint. If it is too long, it is none, but a cell
    /// can have its number: that is not free before a sweep.
    pub(super) fn read(&mut self, target: &str) -> bool {
        let has_room = self.take(SPINE + target.len());
        if has_room {
            let target = if fits("", target) { target } else { "" };
            self.targets.push(target.to_owned());
        }
        has_room
    }

    /// The name of a link of a checkpoint, as a key of `names`.
    pub(super) fn read_name(&mut self, named: String, link: u32) -> bool {
        let parts = named.split_once(';');
        if !parts.is_some_and(|(name, target)| fits(name, target)) {
            return true;
        }
        let has_room = self.take(named.len());
        if has_room {
            self.name(named, link);
        }
        has_room
    }

    fn name(&mut self, named: String, link: u32) {
        let order = self.order;
        self.order += 1;
        self.names.insert(named.into(), Named { link, order });
    }

    pub(super) fn target(&self, link: u32) -> Option<&str> {
        let target = self.targets.get((link as usize).checked_sub(1)?)?;
        Some(target.as_str()).filter(|target| !target.is_empty())
    }

    /// A new link, if there is room for it.
    fn add(&mut self, named: Option<String>, target: String) -> Option<u32> {
        let bytes = SPINE + target.len() + named.as_ref().map_or(0, String::len);
        if !self.take(bytes) {
            return None;
        }
        let link = self.free.pop().unwrap_or_else(|| {
            self.targets.push(String::new());
            self.targets.len() as u32
        });
        self.targets[link as usize - 1] = target;
        if let Some(named) = named {
            self.name(named, link);
        }
        Some(link)
    }

    /// Drops the links that no cell has. `used` tells it for every number.
    fn sweep(&mut self, used: &[bool]) {
        let last = used.iter().rposition(|&used| used).unwrap_or(0);
        self.targets.truncate(last);
        self.targets.shrink_to(2 * last);
        self.names.retain(|_, named| used[named.link as usize]);
        self.names.shrink_to(2 * self.names.len());
        let numbers = (1..=last as u32).rev();
        self.free = numbers.filter(|&link| !used[link as usize]).collect();
        for &link in &self.free {
            self.targets[link as usize - 1] = String::new();
        }
        self.count();
    }

    pub(super) fn count(&mut self) {
        let links = self.targets.iter().filter(|target| !target.is_empty());
        let targets = links.map(|target| SPINE + target.len());
        let names = self.names.keys().map(|named| named.len());
        self.bytes = targets.chain(names).sum();
        self.fresh = 0;
    }
}

impl Terminal {
    /// Handle OSC 8 (`ESC ] 8 ; pairs ; uri ST`): open or close a hyperlink span.
    pub(crate) fn osc8_hyperlink(&mut self, pairs: &[u8], uri: String) {
        self.current_hyperlink = None;
        // Cells belong to one link if both its name and its target are the
        // same. `id` is the name that a program gives it, `tako` the one from
        // a restore: a program can never mean that link.
        let pairs = String::from_utf8_lossy(pairs);
        let name = |key| {
            pairs.split(':').find(|pair| {
                pair.strip_prefix(key)
                    .is_some_and(|value| !value.is_empty())
            })
        };
        let name = name("tako=").or_else(|| name("id="));
        if uri.is_empty() || !fits(name.unwrap_or_default(), &uri) {
            return;
        }
        let named = name.map(|name| format!("{name};{uri}"));
        let known = named.as_deref().and_then(|key| self.links.names.get(key));
        self.current_hyperlink = known.map(|known| known.link).or_else(|| {
            if self.links.fresh >= SWEEP_EVERY {
                let used = self.used_links();
                self.links.sweep(&used);
            }
            self.links.add(named, uri)
        });
    }

    /// Tells for every number whether a cell has that link, on either screen
    /// or in the history, or whether the next one will.
    pub(super) fn used_links(&self) -> Vec<bool> {
        let mut used = vec![false; self.links.targets.len() + 1];
        if self.links.targets.is_empty() {
            return used;
        }
        let mut mark = |link: Option<u32>| {
            if let Some(used) = link.and_then(|link| used.get_mut(link as usize)) {
                *used = true;
            }
        };
        mark(self.current_hyperlink);
        for cells in self.primary.all_rows().chain(self.alternate.all_rows()) {
            cells.iter().for_each(|cell| mark(cell.hyperlink));
        }
        used
    }

    pub fn hyperlink_uri(&self, id: u32) -> Option<&str> {
        self.links.target(id)
    }
}
