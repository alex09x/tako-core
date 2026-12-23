/*
 * tako — Terminal emulator
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako
 * SPDX-License-Identifier: MIT
 */

//! Random lines through random sizes.

use super::{lines, row};
use tako_core::terminal::Terminal;

struct Dice(u64);

impl Dice {
    /// A number below `n` (xorshift).
    fn roll(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 16) as usize % n
    }
}

/// Prints lines while the size changes, also in the middle of one. With
/// `restores` a new terminal sometimes goes on with the restored screen.
/// Otherwise some lines are prompts, whose marks have to stay on them (a
/// restore does not bring those back), and sometimes the cursor is saved in
/// the middle of a line and moved away until the size has changed.
fn print_while_resizing(restores: bool) {
    for seed in 1..=30u64 {
        let mut dice = Dice(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
        let mut t = Terminal::new(80, 24);
        let mut printed = vec![String::new()];
        let mut prompts: Vec<String> = Vec::new();
        for n in 0..150 {
            let name = format!("<{n}>");
            let mut line = name.clone();
            for word in 0..dice.roll(30) {
                let glyph = ["", "", "", "", "\u{4e16}\u{754c}"][dice.roll(5)];
                line.push_str(&format!(" {glyph}{word}"));
            }
            let mut chars = line.char_indices();
            let (at, _) = chars.nth(dice.roll(line.chars().count())).unwrap();
            let prompt = !restores && dice.roll(4) == 0;
            t.feed(b"\r\n");
            if prompt {
                t.feed(b"\x1b]133;A\x07");
            }
            t.feed(&line.as_bytes()[..at]);
            let saves = !restores && at > 0 && dice.roll(3) == 0;
            if saves {
                t.feed(b"\x1b7\x1b[H");
            }
            let mut change = String::new();
            if dice.roll(3) == 0 {
                let (cols, rows) = (10 + dice.roll(110), 2 + dice.roll(40));
                t.resize(cols, rows);
                change = format!(", {cols}x{rows}");
            }
            if restores && dice.roll(3) == 0 {
                let grid = t.active_grid();
                let mut next = Terminal::new(grid.cols(), grid.rows());
                next.feed(&t.replay_state());
                assert_eq!(next.dump_text(), t.dump_text(), "seed {seed}, line {n}");
                assert_eq!(next.cursor(), t.cursor(), "seed {seed}, line {n}");
                t = next;
                change.push_str(", restored");
            }
            if saves {
                t.feed(b"\x1b8");
            }
            t.feed(&line.as_bytes()[at..]);
            if prompt {
                t.feed(b"\x1b]133;C\x07\x1b]133;D;0\x07");
                prompts.push(name);
            }
            printed.push(line);
            if change.is_empty() {
                continue;
            }
            let context = format!("seed {seed}, line {n}{change}");
            assert_eq!(lines(&t), printed, "{context}");
            let marks = t.command_marks();
            assert_eq!(marks.len(), prompts.len(), "{context}");
            for (mark, name) in marks.iter().zip(&prompts) {
                let (cells, _) = row(&t, mark.retained_row);
                let text: String = cells.iter().map(|cell| cell.char).collect();
                assert!(text.starts_with(name.as_str()), "{context}: {name}, {text}");
            }
        }
    }
}

#[test]
fn no_sequence_of_sizes_changes_a_line() {
    print_while_resizing(false);
}

#[test]
fn neither_does_a_restore_between_them() {
    print_while_resizing(true);
}
