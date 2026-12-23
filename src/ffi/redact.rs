/*
 * tako — Terminal emulator
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako
 * SPDX-License-Identifier: MIT
 */

use std::ops::Range;

use super::query_types::TakoCheckpointError;
use crate::terminal::Terminal;

/// A part of a text, from `start` up to `end`, in UTF-16 code units: the way
/// `NSRange` counts them.
#[derive(uniffi::Record, Debug, Clone, Copy, PartialEq, Eq)]
pub struct FfiTextRange {
    pub start: u32,
    pub end: u32,
}

/// Knows what is secret, for `redact_checkpoint`.
#[uniffi::export(callback_interface)]
pub trait SecretFinder: Send + Sync {
    /// The secrets in `text`. That is one line of the terminal, with all the
    /// rows that it is wrapped over and a line feed at its end, or another
    /// text such as its title.
    fn find(&self, text: String) -> Vec<FfiTextRange>;
}

/// The same checkpoint without the secrets in its text, for a host that stores
/// it. A star takes the place of each character of a secret, and a wide one
/// (U+FF0A) that of a character of double width.
///
/// Needs no terminal and can run on any thread. `finder` is asked about one
/// text after the other. Images stay as they are, and an escape sequence that
/// has come only in part is left out.
#[uniffi::export]
pub fn redact_checkpoint(
    blob: Vec<u8>,
    finder: Box<dyn SecretFinder>,
) -> Result<Vec<u8>, TakoCheckpointError> {
    if blob.is_empty() {
        return Err(TakoCheckpointError::NullArgument);
    }
    let find = |text: &str| in_bytes(text, finder.find(text.to_owned()));
    Ok(Terminal::redact_checkpoint(&blob, find)?)
}

/// These parts of `text` in bytes. One that begins or ends inside of a
/// character gets all of it.
fn in_bytes(text: &str, parts: Vec<FfiTextRange>) -> Vec<Range<usize>> {
    let parts = parts
        .into_iter()
        .map(|part| part.start as usize..part.end as usize);
    if text.is_ascii() {
        return parts.collect();
    }
    let characters = text
        .char_indices()
        .map(|(at, c)| (at..at + c.len_utf8(), c.len_utf16()));
    let units: Vec<_> = characters
        .flat_map(|(bytes, units)| std::iter::repeat_n(bytes, units))
        .collect();
    parts
        .filter_map(|part| {
            let units = units.get(part.start..part.end.min(units.len()))?;
            Some(units.first()?.start..units.last()?.end)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_part_of_a_text_is_counted_in_utf_16() {
        let parts = |text: &str, parts: &[(u32, u32)]| {
            let parts = parts
                .iter()
                .map(|&(start, end)| FfiTextRange { start, end });
            let bytes = in_bytes(text, parts.collect());
            let texts = bytes
                .into_iter()
                .map(|part| text.get(part).map(str::to_owned));
            texts.collect::<Vec<_>>()
        };
        let found = |text: &str| Some(text.to_owned());

        assert_eq!(
            parts("a key", &[(2, 5), (0, 1)]),
            [found("key"), found("a")]
        );
        // One unit each, two and three bytes, and then two units, four bytes.
        let text = "é世😀key";
        assert_eq!(parts(text, &[(0, 1), (1, 2)]), [found("é"), found("世")]);
        assert_eq!(parts(text, &[(2, 4), (4, 7)]), [found("😀"), found("key")]);
        // Half of a character.
        assert_eq!(
            parts(text, &[(3, 5), (1, 3)]),
            [found("😀k"), found("世😀")]
        );
        // More than there is, and nothing.
        assert_eq!(
            parts(text, &[(5, 99), (7, 9), (9, 12), (3, 3), (4, 2)]),
            [found("ey")]
        );
    }
}
