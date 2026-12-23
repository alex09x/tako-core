/*
 * tako — Compact terminal emulator engine
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako
 * SPDX-License-Identifier: MIT
 */

use crate::grid::Cell;
use crate::parser::Perform;
use crate::terminal::events::TerminalEvent;
use crate::terminal::response;
use crate::terminal::state::Terminal;
use crate::terminal::types::{MAX_SCREEN_CELLS, ProtectedMode};

use super::csi_private::handle_csi_private;
use super::params::{param_nonzero_or, param_or_default};

pub(crate) fn perform_csi_dispatch(
    terminal: &mut Terminal,
    params: &[u16],
    params_sep: u32,
    intermediates: &[u8],
    _ignore: bool,
    action: char,
) {
    if !intermediates.is_empty() {
        handle_csi_private(terminal, params, intermediates, action);
        return;
    }

    // Anything that erases or moves text cancels a deferred wrap. The moves of
    // the cursor do that by themselves.
    if matches!(action, 'J' | 'K' | 'X' | '@' | 'P' | 'L' | 'M') {
        terminal.pending_wrap = false;
    }

    let n = param_nonzero_or(params, 0, 1) as usize;
    match action {
        'A' => terminal.cursor_up(n),
        'B' => terminal.cursor_down(n),
        'C' => terminal.cursor_right(n),
        'D' => terminal.cursor_left(n),
        // CNL and CPL.
        'E' => {
            terminal.cursor_down(n);
            terminal.carriage_return();
        }
        'F' => {
            terminal.cursor_up(n);
            terminal.carriage_return();
        }
        'H' | 'f' => terminal.cursor_to(n, param_nonzero_or(params, 1, 1) as usize),
        // CHA and HPA, VPA, HPR, VPR: one coordinate of a position. The last
        // two do not stop at margins as CUF and CUD do.
        'G' | '`' => terminal.cursor_to(terminal.reported_cursor().0, n),
        'd' => terminal.cursor_to(n, terminal.reported_cursor().1),
        'a' => {
            let (row, col) = terminal.reported_cursor();
            terminal.cursor_to(row, col + n);
        }
        'e' => {
            let (row, col) = terminal.reported_cursor();
            terminal.cursor_to(row + n, col);
        }
        'h' | 'l' => {
            // ANSI SM/RM (no '?'): IRM (4) and LNM (20).
            for &p in params {
                match p {
                    4 => terminal.modes.insert = action == 'h',
                    20 => terminal.modes.linefeed_mode = action == 'h',
                    _ => {}
                }
            }
        }
        'J' => terminal.erase_in_display(param_or_default(params, 0, 0)),
        'K' => terminal.erase_in_line(param_or_default(params, 0, 0)),
        'm' => terminal.sgr(params, params_sep),
        'r' => {
            let rows = terminal.active_grid().rows();
            let top = param_nonzero_or(params, 0, 1) as usize;
            let bottom = param_nonzero_or(params, 1, rows as u16) as usize;
            let top0 = top.saturating_sub(1).min(rows.saturating_sub(1));
            let bottom0 = bottom.saturating_sub(1).min(rows.saturating_sub(1));
            // A region of fewer than two lines is refused whole, as in
            // xterm: the old margins stay and the cursor does not move.
            if top0 >= bottom0 {
                return;
            }
            terminal.scroll_top = top0;
            terminal.scroll_bottom = bottom0;
            terminal.cursor_to(1, 1);
        }
        's' if terminal.modes.left_right_margin_mode => {
            // DECSLRM: set left/right margins, then home the cursor.
            let cols = terminal.active_grid().cols();
            let left = param_nonzero_or(params, 0, 1) as usize;
            let right = param_nonzero_or(params, 1, cols as u16) as usize;
            let left0 = left.saturating_sub(1).min(cols.saturating_sub(1));
            let right0 = right.saturating_sub(1).min(cols.saturating_sub(1));
            // Margins less than two columns apart are refused whole, as
            // in xterm: the old ones stay and the cursor does not move.
            if left0 >= right0 {
                return;
            }
            terminal.scroll_left = left0;
            terminal.scroll_right = right0;
            terminal.cursor_to(1, 1);
        }
        's' => terminal.save_cursor(),
        'u' => terminal.restore_saved_cursor(),
        'L' => terminal.insert_lines(n),
        'M' => terminal.delete_lines(n),
        '@' => terminal.insert_chars(n),
        'P' => terminal.delete_chars(n),
        'c' => terminal.response.push_str(&response::da1_response()),
        'n' => match param_or_default(params, 0, 0) {
            5 => terminal.response.push_str(&response::device_status_ok()),
            6 => {
                let (row, col) = terminal.reported_cursor();
                let reply = response::cursor_position_report(row, col);
                terminal.response.push_str(&reply);
            }
            _ => {}
        },
        'g' => match param_or_default(params, 0, 0) {
            3 => terminal.tabstops.clear_all(),
            _ => terminal.tabstops.clear(terminal.cursor.col),
        },
        'I' => terminal.tab_right(n),
        'Z' => terminal.tab_left(n),
        'b' => {
            // REP: repeat the last printed character n times.
            if let Some(ch) = terminal.last_printed_char {
                for _ in 0..n {
                    terminal.print(ch);
                }
            }
        }
        't' => {
            // XTWINOPS: another size, size reports, and the stack of titles.
            match param_or_default(params, 0, 0) {
                8 => {
                    let grid = terminal.active_grid();
                    let present = |side| u16::try_from(side).unwrap_or(u16::MAX);
                    let rows = param_nonzero_or(params, 1, present(grid.rows()));
                    let cols = param_nonzero_or(params, 2, present(grid.cols()));
                    if usize::from(rows) * usize::from(cols) <= MAX_SCREEN_CELLS {
                        let request = TerminalEvent::SizeRequest { rows, cols };
                        terminal.events.push(request);
                    }
                }
                14 => {
                    if terminal.width_px > 0 && terminal.height_px > 0 {
                        let reply = format!("\x1b[4;{};{}t", terminal.height_px, terminal.width_px);
                        terminal.response.push_str(&reply);
                    }
                }
                16 => {
                    let rows = terminal.active_grid().rows() as u32;
                    let cols = terminal.active_grid().cols() as u32;
                    if terminal.width_px > 0 && terminal.height_px > 0 && rows > 0 && cols > 0 {
                        let reply = format!(
                            "\x1b[6;{};{}t",
                            terminal.height_px / rows,
                            terminal.width_px / cols
                        );
                        terminal.response.push_str(&reply);
                    }
                }
                18 => {
                    let reply = format!(
                        "\x1b[8;{};{}t",
                        terminal.active_grid().rows(),
                        terminal.active_grid().cols()
                    );
                    terminal.response.push_str(&reply);
                }
                // Not the title itself: a file or another host may have chosen
                // it, and a shell would read the answer as typed.
                21 => terminal.response.push_str("\x1b]l\x1b\\"),
                22 => terminal.title_stack.push(&terminal.title),
                23 => {
                    if let Some(title) = terminal.title_stack.pop() {
                        let changed = TerminalEvent::TitleChanged(title.clone());
                        terminal.title = title;
                        terminal.events.push(changed);
                    }
                }
                _ => {}
            }
        }
        'S' => terminal.scroll_region_up(n),
        'T' => terminal.scroll_region_down(n),
        'X' => {
            // ECH: blank n cells at the cursor without shifting, keeping
            // the current background (BCE), never splitting a wide pair.
            let row = terminal.cursor.row;
            let start = terminal.cursor.col;
            let end = start.saturating_add(n).min(terminal.active_grid().cols());
            let blank = Cell {
                bg: terminal.cursor.bg,
                ..Cell::default()
            };
            let respect = terminal.protected_mode == ProtectedMode::Iso;
            terminal
                .active_grid_mut()
                .fill_cells_respecting(row, start, end, blank, respect);
        }
        _ => {}
    }
}
