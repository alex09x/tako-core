/*
 * tako-core — remote terminal sessions
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako-core
 * SPDX-License-Identifier: MIT
 */

//! Keys that a terminal reports in escape sequences, because the program in
//! the session has asked for it.

pub(crate) const BACKSLASH: u8 = b'\\';
pub(crate) const C: u8 = b'c';

/// Whether what was read is Ctrl and `key`: its control character, or
/// reports of keys with that one among them. Anything else that was read
/// with it, as a paste would be, makes it text.
pub(crate) fn is_ctrl(key: u8, read: &[u8]) -> bool {
    read == [key & 0x1f] || ctrl(key, read)
}

/// Whether what was read are reports of keys, with a press of Ctrl and `key`
/// among them.
pub(crate) fn ctrl(key: u8, read: &[u8]) -> bool {
    let Some(reports) = std::str::from_utf8(read)
        .ok()
        .and_then(|text| text.strip_prefix("\x1b["))
    else {
        return false;
    };
    let mut pressed = false;
    for report in reports.split("\x1b[") {
        let Some((code, mods)) = parse(report) else {
            return false;
        };
        pressed |= code == u32::from(key) && mods & INTENDED == CTRL;
    }
    pressed
}

const CTRL: u32 = 0b100;
/// All but Caps Lock and Num Lock.
const INTENDED: u32 = 0b0011_1111;

/// The key and the modifiers of a report without its `CSI`: that of the
/// kitty keyboard protocol, `code:shifted:base;mods:event;text u`, or of
/// modifyOtherKeys, `27;mods;code~`. A key that goes up has the code 0.
fn parse(report: &str) -> Option<(u32, u32)> {
    let (body, last) = report.split_at_checked(report.len().checked_sub(1)?)?;
    // Text can follow a report, and end like one.
    let own = |byte| matches!(byte, b'0'..=b'9' | b':' | b';');
    if !body.bytes().all(own) {
        return None;
    }
    let number = |text: &str| text.parse::<u32>().ok();
    let [first, state, text] = parts(body, ';')?;
    if last == "~" {
        let held = number(state)?.checked_sub(1)?;
        return (first == "27").then_some((number(text)?, held));
    }
    let [code, _, base] = parts(first, ':')?;
    let [mods, event] = parts(state, ':')?;
    let mut code = number(code)?;
    // The key of a keyboard with Latin letters, if this one has others.
    if !base.is_empty() {
        code = number(base)?;
    }
    let held = match mods {
        "" => 0,
        mods => number(mods)?.checked_sub(1)?,
    };
    (last == "u").then_some((if event == "3" { 0 } else { code }, held))
}

/// The parts of a text that has `N` of them at most. One that is missing is
/// empty.
fn parts<const N: usize>(text: &str, by: char) -> Option<[&str; N]> {
    let mut all = [""; N];
    for (at, part) in text.split(by).enumerate() {
        *all.get_mut(at)? = part;
    }
    Some(all)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn leaves(read: &[u8]) -> bool {
        is_ctrl(BACKSLASH, read)
    }

    #[test]
    fn every_keyboard_mode_has_the_key_that_leaves() {
        for read in [
            &b"\x1c"[..],
            b"\x1b[92;5u",
            b"\x1b[92;5:1u",
            b"\x1b[92;5:2u",
            b"\x1b[92;69u",
            b"\x1b[92:124;5u",
            b"\x1b[92;5;92u",
            b"\x1b[92;5;92:93u",
            b"\x1b[1105::92;5u",
            b"\x1b[27;5;92~",
            b"\x1b[27;69;92~",
            b"\x1b[97;;97u\x1b[92;5u",
            // The key Ctrl itself, and both going up again.
            b"\x1b[57442;5u\x1b[92;5u\x1b[92;5:3u\x1b[57442;1:3u",
        ] {
            assert!(leaves(read), "{:?}", String::from_utf8_lossy(read));
        }
        assert!(is_ctrl(C, b"\x03") && is_ctrl(C, b"\x1b[99;5u"));
    }

    #[test]
    fn other_keys_and_text_do_not_leave() {
        for read in [
            &b""[..],
            b"\\",
            b"\x1c\x1c",
            b"x\x1c",
            b"\x1b[92;5:3u",
            b"\x1b[92u",
            b"\x1b[92;1u",
            b"\x1b[92;7u",
            b"\x1b[92;13u",
            b"\x1b[93;5u",
            b"\x1b[27;5;93~",
            b"\x1b[27;3;92~",
            b"\x1b[28;5;92~",
            b"\x1b[92;0u",
            b"\x1b[92;5",
            b"\x1b[A",
            // Where the cursor is, for a program that has asked.
            b"\x1b[92;5R",
            b"\x1b[200~\x1b[92;5u\x1b[201~",
            b"text\x1b[92;5u",
            b"\x1b[92;5utext",
            b"\x1b[92;5;92umenu",
            b"\x1b[27;5;92~home~",
            // More than a report has, or other than numbers.
            b"\x1b[92;5;92;5u",
            b"\x1b[92;5:1:1u",
            b"\x1b[92:1:92:1;5u",
            b"\x1b[27;5;92;5~",
            b"\x1b[27;5:1;92~",
            b"\x1b[+92;5u",
            b"\x1b[;5u",
            b"\xff\x1b[92;5u",
        ] {
            assert!(!leaves(read), "{:?}", String::from_utf8_lossy(read));
        }
        assert!(!is_ctrl(C, b"\x1b[92;5u") && !is_ctrl(BACKSLASH, b"\x03"));
    }
}
