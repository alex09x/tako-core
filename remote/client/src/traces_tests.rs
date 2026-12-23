/*
 * tako-core — remote terminal sessions
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako-core
 * SPDX-License-Identifier: MIT
 */

use super::*;

/// The traces of this output, which comes in any two parts.
fn of(output: &str) -> Traces {
    let mut whole = Traces::default();
    whole.follow(output.as_bytes());
    for at in 0..=output.len() {
        let mut parts = Traces::default();
        parts.follow(&output.as_bytes()[..at]);
        parts.follow(&output.as_bytes()[at..]);
        assert_eq!(parts, whole, "{output:?} at {at}");
    }
    whole
}

/// What undoes this output, without what is always there.
fn undone(output: &str, stays: bool) -> [String; 2] {
    let all = of(output).undo(stays);
    let (screens, rest) = all.split_once(MARGINS).unwrap();
    let screens = screens.strip_prefix('\x18').unwrap();
    [screens, rest.strip_prefix(MODES).unwrap()].map(|text| text.replace('\x1b', "^"))
}

#[test]
fn a_program_that_ends_what_it_began_leaves_nothing() {
    for output in [
        "",
        "text\r\n",
        "\x1b[31mred\x1b[m",
        "\x1b[?1049h\x1b[>1u\x1b[?1000hfull\x1b[<u\x1b[?1049l",
        "\x1b[>1u\x1b[>2u\x1b[>4u\x1b[<3u",
        "\x1b[>1u\x1b[<9u",
        "\x1b[?1007l\x1b[?1007h",
        "\x1b[?12h\x1b[?12l",
        "\x1b7\x1b[?47hfull\x1b[?47l\x1b8",
        // A letter behind a set of characters that is named like a string, and
        // behind something that ends an escape.
        "\x1bN\x1b(Xq",
        "\x1bN\x1b\x7fq",
        "\x1b*0\x1bNq",
        "\x1bN ",
        "\x1bO\x1b[1m~",
        // The first and the last ones that count as letters.
        "\x1bN\u{c0}",
        "\x1bN\u{2ff}",
        "\x1bN\u{3b1}",
        "\x1bN\u{47f}",
        "\x1bO\r\n\u{4e2d}",
        "\x1bN\u{9f99}",
        "\x1bN\x1bc",
    ] {
        for stays in [false, true] {
            assert_eq!(undone(output, stays), ["", ""], "{output:?}");
        }
    }
}

#[test]
fn the_screens_and_their_keyboard_flags_come_back() {
    for (output, after, failed) in [
        ("\x1b[?1049h", "^[?1049l", ""),
        ("\x1b[?1;47;25h", "^[?47l", ""),
        ("\x1b[?1047h", "^[?1047l", ""),
        ("\x1b[?47h\x1b[?1049h", "^[?47l", ""),
        ("\x1b[?47h\x1b[?1049l\x1b[?1049h", "^[?1049l", ""),
        ("\x1b[>1u\x1b[>2u", "^[<2u", "^[<2u"),
        // This makes a set if there is none, and changes the last one.
        ("\x1b[=1u\x1b[=5;2u", "^[<1u", "^[<1u"),
        ("\x1b[>1u\x1b[<u\x1b[=5u", "^[<1u", "^[<1u"),
        (
            "\x1b[>1u\x1b[?1049h\x1b[>1u\x1b[>1u",
            "^[<2u^[?1049l^[<1u",
            "^[<2u^[?47l^[<1u^[?47h",
        ),
        ("\x1b[?1049h\x1b[>1u", "^[<1u^[?1049l", "^[<1u"),
        (
            "\x1b[>1u\x1b[?1049h\x1b[>1u\x1b[>1u\x1b[?1049l",
            "^[<1u^[?47h^[<2u^[?47l",
            "^[<1u^[?47h^[<2u^[?47l",
        ),
        // A full reset, and what comes after it.
        ("\x1b[>1u\x1b[?1049h\x1b[?1007l\x1bc", "", ""),
        ("\x1b[?1049h\x1bc\x1b[>1u", "^[<1u", "^[<1u"),
    ] {
        assert_eq!(undone(output, false), [after, ""], "{output:?}");
        assert_eq!(undone(output, true), [failed, ""], "{output:?}");
    }
}

/// A program that uses an older mode saves the cursor before.
#[test]
fn the_cursor_that_was_saved_for_the_other_screen_comes_back() {
    for (output, after) in [
        ("\x1b7\x1b[?47h", "^[?47l^8"),
        ("\x1b[s\x1b[?1047h", "^[?1047l^8"),
        ("\x1b[?1048;47h\x1b8", "^[?47l^8"),
        (
            "\x1b7\x1b[?47h\x1b[>1u\x1b[?47l\x1b[>1u\x1b[?47h",
            "^[<1u^[?47l^8^[<1u",
        ),
        // Taken back, forgotten, or that of the other screen.
        ("\x1b7\x1b8\x1b[?47h", "^[?47l"),
        ("\x1b7\x1b[u\x1b[?47h", "^[?47l"),
        ("\x1b7\x1b[?1048l\x1b[?47h", "^[?47l"),
        ("\x1b[?1049h\x1b[?1049l\x1b[?47h", "^[?47l"),
        ("\x1b7\x1b[!p\x1b[?47h", "^[?47l"),
        ("\x1b7\x1bc\x1b[?47h", "^[?47l"),
        ("\x1b[?47h\x1b7", "^[?47l"),
        // Margins on the sides.
        ("\x1b[?69h\x1b[s\x1b[?47h", "^[?47l"),
        ("\x1b[?69h\x1b[?69l\x1b[s\x1b[?47h", "^[?47l^8"),
        ("\x1b[?69h\x1b[!p\x1b[s\x1b[?47h", "^[?47l^8"),
        ("\x1b[?69h\x1b[!p\x1b[s\x1b[?1047h", "^[?1047l^8"),
        ("\x1b[?69h\x1b[!p\x1b[?69h\x1b[s\x1b[?47h", "^[?47l"),
        // Without effect on the main screen.
        ("\x1b7\x1b[?1049l\x1b[?47h", "^[?47l^8"),
    ] {
        assert_eq!(undone(output, false), [after, ""], "{output:?}");
    }
}

#[test]
fn the_next_character_is_no_longer_one_of_another_set() {
    for output in [
        "\x1bN",
        "a\x1bO",
        "\x1bNa\x1bN",
        "\x1bN\r\n\x7f\x1b[m",
        // Not printed: a set of characters, a command, a question, an image and
        // two more.
        "\x1bN\x1b(%5",
        "\x1bN\x1b]2;title\x07",
        "\x1bN\x1bP$qm\x1b\\",
        "\x1bN\x1b_Gm=1;AAAA\x07q\x1b\\",
        "\x1bN\x1b^text\x1b\\\x1bXtext\x1b\\",
        // Also if it is not known what has been printed.
        "\x1bO\u{301}",
        "\x1bO\u{ad}\u{345}\u{483}\u{5b0}\u{e31}\u{3099}\u{a66f}\u{fe0f}\u{1f3fd}",
    ] {
        // No other screen: whoever has started the client may show one.
        assert_eq!(undone(output, false), ["", "^N"], "{output:?}");
        assert_eq!(undone(output, true), ["", "^N"], "{output:?}");
        let full = format!("\x1b[?1049h{output}");
        assert_eq!(undone(&full, false), ["^[?1049l", "^N"], "{full:?}");
        assert_eq!(undone(&full, true), ["", "^N"], "{full:?}");
    }
}

/// Turning origin mode off costs the line that is due.
#[test]
fn origin_mode_is_turned_off_only_if_it_is_on() {
    for (output, after, failed) in [
        ("\x1b[?6h", "^[!p", "^[!p"),
        ("\x1b[?6h\x1b[?6l", "", ""),
        ("\x1b[?6h\x1b[!p", "", ""),
        ("\x1b[?6h\x1b[0!p", "", ""),
        ("\x1b[?6h\x1bc", "", ""),
        // It is saved with the cursor.
        ("\x1b[?6h\x1b7\x1b[?6l", "", ""),
        ("\x1b[?6h\x1b7\x1b[?6l\x1b8", "^[!p", "^[!p"),
        ("\x1b[?6h\x1b[s\x1b[?6l\x1b[u", "^[!p", "^[!p"),
        ("\x1b[?6;1048h\x1b[?6;1048l", "^[!p", "^[!p"),
        ("\x1b7\x1b[?6h\x1b8", "", ""),
        ("\x1b[?6h\x1b7\x1b[!p\x1b8", "", ""),
        ("\x1b[?6h\x1b7\x1bc\x1b8", "", ""),
        ("\x1b[?6h\x1b7\x1b[?6l\x1b[?1049l", "", ""),
        // On each of the screens.
        ("\x1b[?6h\x1b[?1049h\x1b[?6l", "^[?1049l^[!p", ""),
        ("\x1b[?1049h\x1b[?6h", "^[?1049l", "^[!p"),
        ("\x1b[?1049h\x1b[?6h\x1b7\x1b[?6;47l\x1b8", "", ""),
        (
            "\x1b[?47h\x1b[?6h\x1b7\x1b[?6;47l\x1b[?47h\x1b8",
            "^[?47l^[!p",
            "^[!p",
        ),
        ("\x1b7\x1b[?6;47h", "^[?47l^8", "^[!p"),
    ] {
        assert_eq!(undone(output, false), [after, ""], "{output:?}");
        assert_eq!(undone(output, true), [failed, ""], "{output:?}");
    }
}

#[test]
fn only_what_was_changed_is_reset() {
    for (output, after) in [
        ("\x1b[5 q", "^[0 q"),
        ("\x1b[3g\x1b[9G\x1bH", "^[?5W"),
        ("\x1bH", "^[?5W"),
        ("\x1b[g", "^[?5W"),
        ("\x1b[?1007l", "^[?1007h"),
        ("\x1b[?12;25h", "^[?12l"),
        ("\x1b[>1s", "^[>0s"),
        ("\x1b]9;4;1;40\x07", "^]9;4;0^\\"),
        ("\x1b]10;#123456\x07", "^]110^\\"),
        ("text\x1b]11;rgb:12/34/56\x1b\\text", "^]111^\\"),
        ("\x1b]10;?;red;?;blue\x07", "^]111^\\^]113^\\"),
        ("\x1b]19;red;blue\x07", "^]119^\\"),
        (
            "\x1b]4;255;red\x07\x1b]4;7;red\x07",
            "^]104;7^\\^]104;255^\\",
        ),
        ("\x1b]4;1;?;2;red;x;red;300;red;3\x07", "^]104;2^\\"),
        ("\x1b]4;\r\n7;red\x07", "^]104;7^\\"),
        ("\x1b]12;red\x07\x1b[5 q\x1bc", "^[0 q^]112^\\"),
    ] {
        assert_eq!(undone(output, false), ["", after], "{output:?}");
        assert_eq!(undone(output, true), ["", after], "{output:?}");
    }
}

#[test]
fn other_output_changes_nothing() {
    for output in [
        "H [5 q ]10;red\x07 c",
        "\x1b[H\x1b[2J\x1b[s\x1b[u\x1b[31;5;6;47;1049m\x1b[4h",
        "\x1b(H\x1b#H\x1b(N\x1b#8\x1b[1q\x1b[1\"q",
        "\x1b]10;?\x07\x1b]4;1;?\x07\x1b]104;1\x07\x1b]110\x07",
        "\x1b]133;A\x07\x1b]2;4;10;red\x07\x1b]1;name\x07\x1b]9;5;4\x07\x1b]9;4 done\x07",
        "\x1b[?6$p\x1b[?1049$p\x1b[?u\x1b[?1049s",
        // Text in another command, or in one that is cancelled.
        "\x1b]2;[5 q\x07\x1bP1$r5 q\x1b\\",
        "\x1b]10;red\x18\x1b]10;red\x1a\x1b[5 \x18q",
        "\x1b[5 \x1b[mq",
        "\x1b[\u{e9}5 q",
    ] {
        assert_eq!(undone(output, false), ["", ""], "{output:?}");
    }
    // A control character does its work, and the sequence goes on.
    assert_eq!(undone("\x1b[5\r \nq", false), ["", "^[0 q"]);
}

#[test]
fn a_long_command_is_not_kept() {
    let mut traces = Traces::default();
    for (start, end) in [("[", "m"), ("_G", "\x1b\\"), ("]52;c;", "\x07")] {
        traces.follow(format!("\x1b{start}").as_bytes());
        for _ in 0..100 {
            traces.follow(&[b'1'; 1000]);
        }
        assert_eq!(traces.open.len(), MOST, "{start}");
        traces.follow(end.as_bytes());
        assert!(traces.open.is_empty(), "{start}");
    }
    traces.follow(b"\x1b[?1049h");
    assert_eq!(traces.now.alternate, Some(1049));
    // One with all colors is shorter.
    let colors = (0..=255).map(|n| format!(";{n};rgb:ffff/ffff/ffff"));
    let all = format!("\x1b]4{}\x07", colors.collect::<String>());
    traces.follow(all.as_bytes());
    assert_eq!(traces.palette.len(), 256);
}
