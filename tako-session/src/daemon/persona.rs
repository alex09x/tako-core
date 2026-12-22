/*
 * tako-session — session runtime for Tako
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako-core
 * SPDX-License-Identifier: MIT
 */

//! The writer's terminal, as the session needs it to answer queries for it:
//! `key=value` lines with `fg`, `bg`, `cursor` and `p0`-`p255` as `rrggbb`,
//! `dark` as 0 or 1, and `name` for XTVERSION. These are defaults only: a
//! colour the program set with OSC 4, 10, 11 or 12 outranks them.

use tako_core::terminal::Terminal;

pub const MAX_PERSONA: usize = 4096;
const MAX_NAME: usize = 64;

type Rgb = (u8, u8, u8);

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Persona {
    fg: Option<Rgb>,
    bg: Option<Rgb>,
    cursor: Option<Rgb>,
    dark: Option<bool>,
    name: Option<String>,
    palette: Vec<(u8, Rgb)>,
}

fn rgb(v: &str) -> Option<Rgb> {
    if v.len() != 6 || !v.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let n = u32::from_str_radix(v, 16).ok()?;
    Some(((n >> 16) as u8, (n >> 8) as u8, n as u8))
}

impl Persona {
    /// None when anything known is malformed: the name goes into a reply the
    /// program reads as input, so nothing but plain characters may pass.
    /// Unknown keys come from newer clients and are skipped.
    pub fn parse(payload: &[u8]) -> Option<Persona> {
        if payload.len() > MAX_PERSONA {
            return None;
        }
        let mut p = Persona::default();
        for line in std::str::from_utf8(payload).ok()?.lines() {
            let (key, value) = line.split_once('=')?;
            match key {
                "fg" => p.fg = Some(rgb(value)?),
                "bg" => p.bg = Some(rgb(value)?),
                "cursor" => p.cursor = Some(rgb(value)?),
                "dark" => {
                    p.dark = Some(match value {
                        "0" => false,
                        "1" => true,
                        _ => return None,
                    })
                }
                "name" => {
                    let plain = |b: u8| b.is_ascii_alphanumeric() || b" ._-()/+".contains(&b);
                    if value.is_empty() || value.len() > MAX_NAME || !value.bytes().all(plain) {
                        return None;
                    }
                    p.name = Some(value.to_string());
                }
                _ => {
                    if let Some(index) = key.strip_prefix('p').and_then(|n| n.parse().ok()) {
                        p.palette.push((index, rgb(value)?));
                    }
                }
            }
        }
        Some(p)
    }

    /// Keys the client left out keep the session's current defaults.
    pub fn apply(&self, term: &mut Terminal) {
        let (fg, bg, cursor) = term.base_colors();
        let mut palette: Vec<(u8, Rgb)> =
            (0..=255u8).map(|i| (i, term.palette().base(i))).collect();
        for (index, color) in &self.palette {
            palette[usize::from(*index)].1 = *color;
        }
        term.set_base_colors(
            self.fg.or(fg),
            self.bg.or(bg),
            self.cursor.or(cursor),
            &palette,
        );
        if let Some(dark) = self.dark {
            term.set_dark_scheme(dark);
        }
        if let Some(name) = &self.name {
            term.set_xtversion(name);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_cannot_carry_a_control_sequence() {
        assert!(Persona::parse(b"name=tako 0.3 (macOS)\n").is_some());
        for bad in [
            &b"name=\n"[..],
            b"name=a\x1b\\rm\n",
            b"fg=12345\n",
            b"fg=+12345\n",
            b"dark=yes\n",
            b"no separator\n",
            b"\xff=1\n",
        ] {
            assert_eq!(Persona::parse(bad), None, "{bad:?}");
        }
        assert_eq!(Persona::parse(&vec![b'a'; MAX_PERSONA + 1]), None);
        assert_eq!(
            Persona::parse(b"later=1\np300=zz\n"),
            Some(Persona::default())
        );
    }

    #[test]
    fn a_program_override_outranks_the_writers_default() {
        let mut term = Terminal::new(80, 24);
        let ask = |term: &mut Terminal| {
            term.feed(b"\x1b]11;?\x1b\\");
            String::from_utf8(term.take_output()).unwrap()
        };
        Persona::parse(b"bg=112233\np1=010203\n")
            .unwrap()
            .apply(&mut term);
        assert!(ask(&mut term).contains("1111/2222/3333"));
        term.feed(b"\x1b]11;#445566\x1b\\");
        Persona::parse(b"bg=778899\n").unwrap().apply(&mut term);
        assert!(ask(&mut term).contains("4444/5555/6666"));
        term.feed(b"\x1b]111\x1b\\");
        assert!(ask(&mut term).contains("7777/8888/9999"));
        assert_eq!(
            term.palette().get(1),
            (1, 2, 3),
            "kept from the first writer"
        );
    }
}
