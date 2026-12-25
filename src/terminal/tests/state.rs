/*
 * tako — Terminal emulator core library
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako
 * SPDX-License-Identifier: MIT
 */

//! What a terminal knows, field by field: a reset leaves nothing of a
//! program, and a restore brings back all that the next output or the next
//! key depends on.

use crate::grid::{Cell, Grid};
use crate::terminal::{SavedCursor, SemanticContent, Terminal};
use programs::{NEXT, PROGRAMS};

mod programs;

/// The links in the order they show up in the cells, and after them the open
/// one: the numbers they have are the terminal's own.
struct Links<'t> {
    term: &'t Terminal,
    seen: Vec<u32>,
}

impl Links<'_> {
    fn name(&mut self, link: Option<u32>) -> String {
        let Some(link) = link else {
            return String::new();
        };
        let known = self.seen.iter().position(|&l| l == link);
        let index = known.unwrap_or_else(|| {
            self.seen.push(link);
            self.seen.len() - 1
        });
        format!("{index} {}", self.term.hyperlink_uri(link).unwrap_or("?"))
    }

    /// Every cell of a screen and its history that shows something.
    fn cells(&mut self, grid: &Grid) -> Vec<String> {
        let mut out = Vec::new();
        for row in 0..grid.retained_rows() {
            let (cells, continues) = grid.retained_row(row);
            // What the first one continues is gone.
            let continues = continues && row > 0;
            // Without the cell that a wide character left empty: it gets the
            // colours of the one that is there now.
            let part = grid.line_part(row).0.len();
            for (col, cell) in cells[..part].iter().enumerate() {
                let shown = Cell {
                    char: if cell.char == '\0' { ' ' } else { cell.char },
                    hyperlink: None,
                    grapheme: 0,
                    is_wide_spacer_head: false,
                    ..*cell
                };
                let blank = Cell {
                    char: ' ',
                    ..Cell::default()
                };
                let (link, marks) = (self.name(cell.hyperlink), grid.grapheme(cell));
                if shown != blank || !link.is_empty() || !marks.is_empty() {
                    out.push(format!(
                        "{row},{col} {continues} {shown:?} {marks:?} {link}"
                    ));
                }
            }
        }
        out
    }
}

/// Everything the next output or the next key depends on, by name. All fields
/// are listed: a new one has to be sorted in here, or this does not build.
fn state(t: &Terminal) -> Vec<(&'static str, String)> {
    let Terminal {
        primary,
        alternate,
        active,
        cursor,
        saved_behind,
        scroll_top,
        scroll_bottom,
        scroll_left,
        scroll_right,
        title,
        cursor_visible,
        parser,
        links: _,
        current_hyperlink,
        g0,
        g1,
        g2,
        g3,
        shift_out,
        gr_slot,
        single_shift,
        tabstops,
        kitty_keyboard,
        kitty_keyboard_behind,
        checksum_ext,
        modes,
        cursor_style,
        cursor_style_overridden,
        palette,
        title_stack,
        last_printed_char,
        protected_mode,
        last_cwd,
        viewport_offset,
        dcs,
        dcs_buf,
        default_fg,
        default_bg,
        cursor_color,
        pending_wrap,
        // Images.
        graphics: _,
        graphics_placements: _,
        // Marks of the shell, notifications and reports.
        semantic_content: _,
        commands: _,
        input_start: _,
        last_prompt_line: _,
        in_flight_osc99: _,
        unidentified_osc99: _,
        context_stack: _,
        evicted_elevated: _,
        program_status: _,
        // What `history` writes back.
        charsets_designated: _,
        // Of the host and its reader.
        rows_above: _,
        selection: _,
        response: _,
        default_cursor_style: _,
        events: _,
        answerback: _,
        xtversion: _,
        width_px: _,
        height_px: _,
        dark_scheme: _,
        grapheme_width_method: _,
        clipboard_policy: _,
        notification_timestamps: _,
        was_reset: _,
    } = t;
    let mut links = Links {
        term: t,
        seen: Vec::new(),
    };
    let colors = |index| (palette.is_overridden(index), palette.get(index));
    // Text is UTF-8: the right half of the character sets changes nothing.
    let saved = |saved: Option<SavedCursor>| saved.map(|s| SavedCursor { gr_slot: 0, ..s });
    let mut cursor = cursor.clone();
    cursor.saved = saved(cursor.saved);
    vec![
        ("primary", links.cells(primary).join("\n")),
        ("alternate", links.cells(alternate).join("\n")),
        ("link", links.name(*current_hyperlink)),
        ("active", format!("{active:?}")),
        ("cursor", format!("{cursor:?}")),
        ("saved behind", format!("{:?}", saved(*saved_behind))),
        ("rows", format!("{scroll_top}-{scroll_bottom}")),
        ("columns", format!("{scroll_left}-{scroll_right}")),
        ("title", title.clone()),
        ("visible", cursor_visible.to_string()),
        ("parser", parser.is_at_rest().to_string()),
        ("charsets", format!("{:?} {shift_out}", [g0, g1, g2, g3])),
        ("shifts", format!("{gr_slot} {single_shift:?}")),
        ("tab stops", format!("{tabstops:?}")),
        ("keyboard", format!("{kitty_keyboard:?}")),
        ("keyboard behind", format!("{kitty_keyboard_behind:?}")),
        ("checksum", checksum_ext.to_string()),
        ("modes", format!("{:?}", all_modes(modes))),
        (
            "style",
            format!("{cursor_style:?} {cursor_style_overridden}"),
        ),
        (
            "colors",
            format!("{:?}", (0..=255).map(colors).collect::<Vec<_>>()),
        ),
        (
            "default colors",
            format!("{default_fg:?} {default_bg:?} {cursor_color:?}"),
        ),
        ("title stack", format!("{:?}", title_stack.items())),
        ("last character", format!("{last_printed_char:?}")),
        ("protected", format!("{protected_mode:?}")),
        ("directory", format!("{last_cwd:?}")),
        ("viewport", viewport_offset.to_string()),
        ("dcs", format!("{dcs:?} {dcs_buf:?}")),
        ("wrap", pending_wrap.to_string()),
    ]
}

fn all_modes(modes: &crate::modes::TerminalModes) -> Vec<String> {
    let crate::modes::TerminalModes {
        autowrap,
        origin_mode,
        cursor_key_app_mode,
        mouse_tracking,
        mouse_utf8,
        mouse_sgr,
        focus_events,
        bracketed_paste,
        insert,
        linefeed_mode,
        reverse_wrap,
        reverse_wrap_extended,
        left_right_margin_mode,
        alternate_scroll,
        // Of the client the program was drawing for.
        synchronized_output: _,
        shift_capture,
        grapheme_cluster,
        modify_other_keys,
        color_scheme_updates,
    } = modes;
    vec![
        format!("7 {autowrap}, 6 {origin_mode}, 1 {cursor_key_app_mode}"),
        format!("{mouse_tracking:?}, 1005 {mouse_utf8}, 1006 {mouse_sgr}"),
        format!("1004 {focus_events}, 2004 {bracketed_paste}, 4 {insert}"),
        format!("20 {linefeed_mode}, 45 {reverse_wrap}"),
        format!("1045 {reverse_wrap_extended}, 69 {left_right_margin_mode}"),
        format!("1007 {alternate_scroll}, shift {shift_capture:?}"),
        format!("2027 {grapheme_cluster}, keys {modify_other_keys}"),
        format!("2031 {color_scheme_updates}"),
    ]
}

fn new() -> Terminal {
    Terminal::new(30, 5)
}

/// What differs, line by line.
fn compare(name: &str, is: &Terminal, should: &Terminal) -> Vec<String> {
    let mut wrong = Vec::new();
    for ((field, is), (_, should)) in state(is).into_iter().zip(state(should)) {
        let missing = |from: &str, other: &str| -> Vec<String> {
            let known: Vec<_> = other.lines().collect();
            let lines = from.lines().filter(|line| !known.contains(line));
            lines.map(str::to_owned).collect()
        };
        if is != should {
            let (is, should) = (missing(&is, &should), missing(&should, &is));
            wrong.push(format!(
                "{name}: {field}\n  is {}\n  should be {}",
                is.join("\n    "),
                should.join("\n    ")
            ));
        }
    }
    wrong
}

/// What differs, and what differs after more output.
fn compare_with_next(name: &str, mut is: Terminal, mut should: Terminal) -> Vec<String> {
    let mut wrong = compare(name, &is, &should);
    for output in NEXT {
        is.feed(output.as_bytes());
        should.feed(output.as_bytes());
        wrong.extend(compare(&format!("{name}, then {output:?}"), &is, &should));
    }
    wrong
}

#[test]
fn a_reset_leaves_nothing_of_a_program() {
    let mut wrong = Vec::new();
    for (name, program) in PROGRAMS {
        let mut t = new();
        t.feed(program.as_bytes());
        t.feed(b"\x1bc");
        wrong.extend(compare_with_next(name, t, new()));
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The same for what is not part of a restore: text that comes after a reset
/// is not a prompt, and a notification does not begin with the title of one
/// that has never been sent whole.
#[test]
fn a_reset_ends_what_a_program_has_begun() {
    let mut t = new();
    t.feed(b"\x1b]133;A\x07$ \x1b]99;i=1:d=0;one\x07\x1b]99;d=0;two\x07");
    t.feed(b"\x1b]8;id=x;http://a\x07");
    assert_eq!(t.semantic_content, SemanticContent::Prompt);
    assert_eq!(t.in_flight_osc99.len(), 1);
    assert!(t.unidentified_osc99.is_some());
    t.feed(b"\x1bc");
    assert_eq!(t.semantic_content, SemanticContent::None);
    assert!(t.in_flight_osc99.is_empty());
    assert!(t.unidentified_osc99.is_none());
    assert!(t.links.targets.is_empty() && t.links.names.is_empty());
}

#[test]
fn a_checkpoint_brings_back_all_of_it() {
    let mut wrong = Vec::new();
    for (name, program) in PROGRAMS {
        let mut t = new();
        t.feed(program.as_bytes());
        let mut next = new();
        let checkpoint = t.export_checkpoint().unwrap();
        next.import_checkpoint(&checkpoint).unwrap();
        wrong.extend(compare_with_next(name, next, t));
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// In a client that has shown another session before.
#[test]
fn a_restore_brings_back_all_of_it() {
    let mut wrong = Vec::new();
    let mut before = "";
    for (name, program) in PROGRAMS {
        let mut t = new();
        t.feed(program.as_bytes());
        let mut next = new();
        next.feed(before.as_bytes());
        next.feed(b"\x1bc");
        next.feed(&t.replay_state());
        wrong.extend(compare_with_next(name, next, t));
        before = program;
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The client's terminal can be the one that the next client gets. Its links
/// have names from the first restore, which are not those of a program.
#[test]
fn a_restore_of_a_restored_terminal_is_the_same() {
    let mut t = new();
    t.feed(b"\x1b]8;;http://a\x07one\x1b]8;id=x;http://a\x07two");
    let restore = t.replay_state();
    let mut next = new();
    next.feed(&restore);
    let again = String::from_utf8(next.replay_state()).unwrap();
    assert_eq!(again, String::from_utf8(restore).unwrap());
    // Other terminals know a link by its id alone.
    assert!(again.contains("\x1b]8;id=tako-1:"), "{again:?}");
}

/// A character that became narrow takes two cells for a moment if it is
/// printed again. It is not if something stands in the second one.
#[test]
fn a_restore_leaves_what_stands_behind_a_narrowed_character() {
    let mut t = new();
    t.feed("  text\x1b[H\u{231a}\u{fe0e}\x1b[P".as_bytes());
    let mut next = new();
    next.feed(&t.replay_state());
    assert_eq!(next.plain_string(), "\u{231a}\u{fe0e}text");
    assert_eq!(next.cursor(), t.cursor());
}

/// A back tab takes the cursor away from the edge, and the wrap stays due. If
/// lines do not wrap, the next character goes where the cursor is.
#[test]
fn a_restore_keeps_the_column_if_lines_do_not_wrap() {
    for program in [
        // On the first cell of a wide character, on a narrow one, on one that
        // became narrow, and before the margin.
        "\x1b[?7l\x1b[25G\u{754c}abcd\x1b[Z",
        "\x1b[?7l\x1b[25Gabcdef\x1b[Z",
        "\x1b[?7l\x1b[25G\u{231a}\u{fe0e}\x1b[26Gabcde\x1b[Z",
        "\x1b[?7l\x1b[?69h\x1b[1;20s\x1b[17Gabcd\x1b[Z",
        // From the other screen, on a cell that a wide character left empty.
        "\x1b[29Ga\u{754c}\x1b[?47h\x1b[?7l\x1b[1;30Hx\x1b[?47l",
    ] {
        let mut t = new();
        t.feed(program.as_bytes());
        let mut next = new();
        next.feed(&t.replay_state());
        let text = |t: &Terminal| t.plain_string_unwrapped();
        assert_eq!(text(&next), text(&t), "{program:?}");
        for t in [&mut t, &mut next] {
            t.feed(b"x");
        }
        let is = (next.plain_string(), next.cursor());
        assert_eq!(is, (t.plain_string(), t.cursor()), "{program:?}");
    }
}

/// Another terminal can take the set at the moment of the character. So the
/// shift is written as the program wrote it, unless the set is gone.
#[test]
fn a_shift_for_one_character_comes_back_as_it_was() {
    for (program, end) in [
        ("\x1b*0\x1bN", "\x1b*0\x1bN"),
        ("\x1b+0\x1bO", "\x1b+0\x1bO"),
        ("\x1b*0\x1bN\x1b*B", "\x1b*0\x1bN\x1b*B"),
    ] {
        let mut t = new();
        t.feed(program.as_bytes());
        let restore = String::from_utf8(t.replay_state()).unwrap();
        assert!(restore.ends_with(end), "{restore:?}");
    }
}
