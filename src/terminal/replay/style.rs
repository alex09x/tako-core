/*
 * tako — Terminal emulator
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako
 * SPDX-License-Identifier: MIT
 */

use crate::grid::{Cell, CellAttrs, Color};

pub(super) type Style = (Color, Color, CellAttrs, u8, Color);

/// What every terminal reads of one sequence. Some drop the rest, or take it
/// for a part of the last parameter.
const MAX_PARAMS: usize = 16;

/// `;<params>` for a colour: the short 30-37/90-97 forms for the 16 basic
/// colours (when `base` has them), else `<extended>;5;n` or `;2;r;g;b`.
/// Returns how many they are.
fn color_params(out: &mut Vec<u8>, color: Color, base: Option<u16>, extended: u16) -> usize {
    match (color, base) {
        (Color::Default, _) => 0,
        (Color::Indexed(n), Some(b)) if n < 8 => {
            param(out, b + u16::from(n));
            1
        }
        (Color::Indexed(n), Some(b)) if n < 16 => {
            param(out, b + 60 + u16::from(n) - 8);
            1
        }
        (Color::Indexed(n), _) => {
            param(out, extended);
            param(out, 5);
            param(out, u16::from(n));
            3
        }
        (Color::Rgb(r, g, b), _) => {
            param(out, extended);
            param(out, 2);
            for c in [r, g, b] {
                param(out, u16::from(c));
            }
            5
        }
    }
}

/// `;n` in decimal, without the formatting machinery (a replay writes one
/// SGR per style run, and `write!` was a fifth of its time).
fn param(out: &mut Vec<u8>, n: u16) {
    out.push(b';');
    let mut digits = [0u8; 5];
    let mut len = 0;
    let mut v = n;
    loop {
        digits[len] = b'0' + (v % 10) as u8;
        len += 1;
        v /= 10;
        if v == 0 {
            break;
        }
    }
    out.extend(digits[..len].iter().rev());
}

/// The SGR that resets the pen and sets `style`, appended to `out` without
/// intermediate strings: a replay writes one per style run. Colours that would
/// make it too long go into a second one.
pub(super) fn sgr_into(out: &mut Vec<u8>, (fg, bg, attrs, ul_style, ul_color): Style) {
    out.extend_from_slice(b"\x1b[0");
    let mut params = 1;
    for (flag, code) in [
        (CellAttrs::BOLD, &b";1"[..]),
        (CellAttrs::DIM, b";2"),
        (CellAttrs::ITALIC, b";3"),
        (CellAttrs::BLINK, b";5"),
        (CellAttrs::REVERSE, b";7"),
        (CellAttrs::HIDDEN, b";8"),
        (CellAttrs::STRIKETHROUGH, b";9"),
        (CellAttrs::OVERLINE, b";53"),
    ] {
        if attrs.contains(flag) {
            out.extend_from_slice(code);
            params += 1;
        }
    }
    if attrs.contains(CellAttrs::UNDERLINE) {
        out.extend_from_slice(b";4");
        params += 1;
        if ul_style > 1 {
            out.push(b':');
            out.push(b'0' + ul_style.min(9));
            params += 1;
        }
    }
    for (color, base, extended) in [
        (fg, Some(30), 38),
        (bg, Some(40), 48),
        // No short form for underline colours: every index is `58;5;n`.
        (ul_color, None, 58),
    ] {
        let start = out.len();
        let count = color_params(out, color, base, extended);
        if params + count > MAX_PARAMS {
            out.splice(start..=start, *b"m\x1b[");
            params = 0;
        }
        params += count;
    }
    out.push(b'm');
}

pub(super) fn style_of(cell: &Cell) -> Style {
    (
        cell.fg,
        cell.bg,
        cell.attrs,
        cell.underline_style,
        cell.underline_color,
    )
}

/// Whether a cell is like one of an empty screen.
pub(super) fn is_blank(cell: &Cell) -> bool {
    cell.is_space()
        && cell.attrs.is_empty()
        && cell.bg == Color::Default
        && cell.hyperlink.is_none()
        && !cell.protected
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal::Terminal;

    /// Every style comes back, and no sequence is longer than what every
    /// terminal reads.
    #[test]
    fn a_style_of_any_length_is_set_whole() {
        let colors = [
            Color::Default,
            Color::Indexed(3),
            Color::Indexed(12),
            Color::Indexed(200),
            Color::Rgb(255, 128, 100),
        ];
        let underlined = CellAttrs::UNDERLINE;
        for attrs in [
            CellAttrs::empty(),
            CellAttrs::BOLD,
            underlined,
            CellAttrs::all(),
        ] {
            let lines = if attrs.contains(underlined) {
                1..6
            } else {
                0..1
            };
            for line in lines {
                for n in 0..125 {
                    let [fg, bg, line_color] = [n / 25, n / 5 % 5, n % 5].map(|n| colors[n]);
                    let style = (fg, bg, attrs, line, line_color);
                    let mut out = Vec::new();
                    sgr_into(&mut out, style);
                    let text = String::from_utf8(out).unwrap();
                    for sequence in text.split_terminator('m') {
                        let count = sequence.split([';', ':']).count();
                        assert!(count <= 16, "{text:?}");
                    }
                    let mut t = Terminal::new(4, 1);
                    t.feed(b"\x1b[1;2;3;4:3;5;7;8;9;53;31;42;58;5;1m");
                    t.feed(text.as_bytes());
                    t.feed(b"x");
                    let cell = t.active_grid().get(0, 0).unwrap();
                    assert_eq!(style_of(cell), style, "{text:?}");
                }
            }
        }
    }
}
