// tako-core — Tako Web
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

use crate::grid::Color;
use crate::terminal::Terminal;
use std::cell::RefCell;

// One module instance per terminal. JS copies results before the next call.
thread_local! {
    static TERM: RefCell<Terminal> = RefCell::new(Terminal::new(80, 24));
    static INPUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    static OUTPUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

#[unsafe(no_mangle)]
pub extern "C" fn reserve(len: usize) -> *mut u8 {
    INPUT.with_borrow_mut(|buf| {
        buf.resize(len.min(4 * 1024 * 1024), 0);
        buf.as_mut_ptr()
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn result_len() -> usize {
    OUTPUT.with_borrow(Vec::len)
}

#[unsafe(no_mangle)]
pub extern "C" fn consume(paste: bool) -> *const u8 {
    TERM.with_borrow_mut(|term| {
        INPUT.with_borrow(|bytes| {
            OUTPUT.with_borrow_mut(|out| {
                *out = if paste {
                    crate::paste::encode(
                        &String::from_utf8_lossy(bytes),
                        term.modes().bracketed_paste,
                    )
                } else {
                    term.feed(bytes);
                    term.take_events();
                    term.take_output()
                };
                out.as_ptr()
            })
        })
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn resize(cols: usize, rows: usize) {
    TERM.with_borrow_mut(|t| {
        t.resize(cols.clamp(2, 512), rows.clamp(1, 256));
        t.mark_all_damaged();
    });
}

#[unsafe(no_mangle)]
pub extern "C" fn scroll(lines: i32) {
    TERM.with_borrow_mut(|t| {
        let n = lines.unsigned_abs() as usize;
        if lines < 0 {
            t.scroll_viewport_up(n);
        } else {
            t.scroll_viewport_down(n);
        }
    });
}

#[unsafe(no_mangle)]
pub extern "C" fn application_cursor() -> bool {
    TERM.with_borrow(|t| t.modes().cursor_key_app_mode)
}

fn rgb(t: &Terminal, color: Color, fallback: (u8, u8, u8)) -> [u8; 3] {
    let (r, g, b) = match color {
        Color::Default => fallback,
        Color::Indexed(i) => t.palette().get(i),
        Color::Rgb(r, g, b) => (r, g, b),
    };
    [r, g, b]
}

// Little-endian cursor row/column, then dirty rows. Each row starts
// with its index and covers exactly the viewport width in columns.
#[unsafe(no_mangle)]
pub extern "C" fn render() -> *const u8 {
    TERM.with_borrow_mut(|t| {
        OUTPUT.with_borrow_mut(|out| {
            out.clear();
            if t.is_synchronized_output() {
                return out.as_ptr();
            }
            let (row, col) = t.cursor();
            let visible = t.cursor_visible() && t.viewport_offset() == 0;
            let y = if visible { row as u16 } else { u16::MAX };
            out.extend(y.to_le_bytes());
            out.extend((col as u16).to_le_bytes());
            let (fg, bg, _) = t.default_colors();
            for y in t.take_damage() {
                out.extend((y as u16).to_le_bytes());
                let cells = t.viewport_row(y as usize);
                for (x, cell) in cells.iter().enumerate() {
                    if cell.is_wide_spacer {
                        continue;
                    }
                    let wide = cells.get(x + 1).is_some_and(|next| next.is_wide_spacer);
                    out.push(1 + u8::from(wide));
                    out.extend(cell.attrs.bits().to_le_bytes());
                    out.extend(rgb(t, cell.fg, fg.unwrap_or((226, 232, 240))));
                    out.extend(rgb(t, cell.bg, bg.unwrap_or((15, 19, 27))));
                    let extra = t.active_grid().grapheme(cell).as_bytes();
                    let len = cell.char.len_utf8() + extra.len();
                    out.extend((len as u32).to_le_bytes());
                    out.extend(cell.char.encode_utf8(&mut [0; 4]).as_bytes());
                    out.extend(extra);
                }
            }
            out.as_ptr()
        })
    })
}
