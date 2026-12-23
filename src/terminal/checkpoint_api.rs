/*
 * Tako — Terminal Emulation Engine
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako
 * SPDX-License-Identifier: MIT
 */

use std::ops::Range;

use super::checkpoint::{self, CheckpointError, CheckpointInfo};
use super::state::Terminal;

impl Terminal {
    /// Export the complete terminal state as a native versioned binary checkpoint.
    ///
    /// Fails rather than emitting a checkpoint this build could not read back:
    /// the invariant callers depend on is that a successful export is
    /// importable under the same version and limits. A failed export has not
    /// touched the terminal -- nothing truncated, cleared or reset.
    pub fn export_checkpoint(&self) -> Result<Vec<u8>, CheckpointError> {
        checkpoint::export(self)
    }

    /// [`Self::export_checkpoint`] with a caller-supplied byte cap. The
    /// effective limit is `min(max_bytes, checkpoint::MAX_CONTAINER_LEN)`, or the
    /// ceiling alone when `max_bytes` is 0, and it bounds the whole container
    /// including its header.
    pub fn export_checkpoint_limited(&self, max_bytes: u64) -> Result<Vec<u8>, CheckpointError> {
        checkpoint::export_limited(self, max_bytes)
    }

    /// [`Self::export_checkpoint_limited`] in a chosen container version (0 for
    /// the current one), for a peer that reads no newer. See
    /// [`checkpoint::export_version`].
    ///
    /// Fails if such a peer would refuse the state or get it wrong: with more
    /// than 100,000 links before version 8, for example.
    pub fn export_checkpoint_version(
        &self,
        version: u32,
        max_bytes: u64,
    ) -> Result<Vec<u8>, CheckpointError> {
        checkpoint::export_version(self, version, max_bytes)
    }

    /// [`Self::export_checkpoint_version`] for a host saving a screen within
    /// a size. Lines the history holds for a viewer reading back can make the
    /// checkpoint too large where it would have fit without them; it is then
    /// exported as if the viewer were back at the live screen: the newest
    /// `capacity` lines of history, the viewport at most that far back. The
    /// terminal itself is left exactly as it was.
    pub fn export_checkpoint_fitting(
        &mut self,
        version: u32,
        max_bytes: u64,
    ) -> Result<Vec<u8>, CheckpointError> {
        let held = self
            .primary
            .scrollback_len()
            .saturating_sub(self.primary.scrollback_capacity());
        match self.export_checkpoint_version(version, max_bytes) {
            Err(CheckpointError::TooLarge { .. }) if held > 0 => {
                let aside = self.primary.set_aside_oldest(held);
                let offset = self.viewport_offset;
                self.viewport_offset = offset.min(self.active_grid().scrollback_len());
                let released = self.export_checkpoint_version(version, max_bytes);
                self.viewport_offset = offset;
                self.primary.put_back(aside);
                released
            }
            result => result,
        }
    }

    /// How many bytes [`Self::export_checkpoint_version`] would produce.
    pub fn measure_checkpoint_version(
        &self,
        version: u32,
        max_bytes: u64,
    ) -> Result<u64, CheckpointError> {
        checkpoint::measure_version(self, version, max_bytes)
    }

    /// How many bytes [`Self::export_checkpoint`] would produce, without
    /// producing them.
    pub fn measure_checkpoint(&self) -> Result<u64, CheckpointError> {
        checkpoint::measure(self)
    }

    /// [`Self::measure_checkpoint`] bounded by a caller-supplied byte cap,
    /// mirroring [`Self::export_checkpoint_limited`].
    pub fn measure_checkpoint_limited(&self, max_bytes: u64) -> Result<u64, CheckpointError> {
        checkpoint::measure_limited(self, max_bytes)
    }

    /// The checkpoint container version this build writes.
    pub fn checkpoint_version() -> u32 {
        checkpoint::version()
    }

    /// Whether this build can import that container version.
    pub fn checkpoint_supports(version: u32) -> bool {
        checkpoint::supports(version)
    }

    /// Header and geometry of a checkpoint, without decoding it.
    pub fn inspect_checkpoint(data: &[u8]) -> Result<CheckpointInfo, CheckpointError> {
        checkpoint::inspect(data)
    }

    /// The same checkpoint without the secrets in its text, for a host that
    /// stores it.
    ///
    /// `find` is asked about every text on its own: a line of the screen or
    /// of the history, with all the rows that it is wrapped over and a line
    /// feed at its end, a title, the target of a link, the command line of a
    /// shell and so on. It returns which parts are secret, as bytes of that
    /// text. Every character that has a part of them becomes a star of the
    /// same width: `*`, or U+FF0A for one of double width, or U+2B50 with
    /// U+FE0E for one that U+FE0E has made narrow.
    ///
    /// The name of a link goes if there is a secret in it, and so does the
    /// status of a program (OSC 7501) that has one in its id or application.
    /// An escape sequence that has come only in part goes in any case, and so
    /// does the character that REP would print again: nobody can tell what
    /// they belong to. Images stay as they are.
    pub fn redact_checkpoint(
        data: &[u8],
        mut find: impl FnMut(&str) -> Vec<Range<usize>>,
    ) -> Result<Vec<u8>, CheckpointError> {
        checkpoint::redact::redact(data, &mut find)
    }

    /// Restore the terminal state from a native checkpoint.
    ///
    /// Validates magic, format version, CRC32 checksum, dimensions, and payload integrity.
    /// Restoration is atomic: if validation or decoding fails, `self` is
    /// unmodified.
    ///
    /// The replacement is built *beside* the terminal it replaces -- `self` is
    /// not freed until the assignment -- so both are live at the peak, and the
    /// allocation budget is charged for both. A checkpoint that a fresh
    /// `Terminal` would accept can therefore be refused here, with `self`
    /// intact, rather than admitted into a process that is already holding the
    /// destination.
    pub fn import_checkpoint(&mut self, data: &[u8]) -> Result<(), CheckpointError> {
        // The destination stays live across the import, and so does the
        // container the caller handed us. What the destination costs is what it
        // has *reserved*, not what a checkpoint of it would decode to: a
        // cleared 8 MiB OSC buffer still occupies 8 MiB while reporting a
        // length of zero, and that memory is live for the whole import.
        let reserved = checkpoint::retained_cost(self).saturating_add(data.len() as u64);
        let mut restored = checkpoint::import_reserving(data, reserved)?;
        let clusters = restored.modes.grapheme_cluster;
        restored.set_grapheme_width_method(self.grapheme_width_method);
        if checkpoint::api::declared_version(data) >= 8 {
            // As programs have left the mode. Older versions do not say.
            restored.modes.grapheme_cluster = clusters;
        }
        restored.keep_host_rules(self);
        *self = restored;
        Ok(())
    }

    /// Verify the integrity and version of a native checkpoint without mutating state.
    pub fn verify_checkpoint(data: &[u8]) -> bool {
        checkpoint::verify(data)
    }
}
