/*
 * tako — Terminal emulator
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako
 * SPDX-License-Identifier: MIT
 */

// The terminal answers some of what a program prints, and the program that
// runs reads the answer like typed keys. So an answer never repeats a text
// out of the output and never has a line end.

use tako_core::terminal::Terminal;

/// A text of the output that must not come back.
const TEXT: &str = "touch /tmp/x";

/// What the terminal answers to `printed`, where `%` stands for the text.
fn answer(printed: &str) -> String {
    let mut term = Terminal::new(80, 24);
    term.feed(printed.replace('%', TEXT).as_bytes());
    let answer = String::from_utf8(term.take_output()).expect("an answer is text");
    let of_an_answer = |c: char| !c.is_control() || c == '\x1b' || c == '\x07';
    assert!(answer.chars().all(of_an_answer), "{printed:?}: {answer:?}");
    assert!(!answer.contains(TEXT), "{printed:?}: {answer:?}");
    answer
}

#[test]
fn a_capability_that_is_no_hex_is_answered_without_its_name() {
    for name in ["%", "\r%\r", "\n%\n", "54%", "5", "zz", "\u{e9}", ""] {
        let printed = format!("\x1bP+q{name}\x1b\\");
        assert_eq!(answer(&printed), "\x1bP0+r\x1b\\", "{name:?}");
    }
    // The names around it have their answers.
    assert_eq!(
        answer("\x1bP+q436f;\r%\r;626365\x1b\\"),
        "\x1bP1+r436F=323536\x1b\\\x1bP0+r\x1b\\\x1bP1+r626365\x1b\\"
    );
    // Any hex is a name, also if it is no text.
    assert_eq!(answer("\x1bP+qff0d\x1b\\"), "\x1bP0+rFF0D\x1b\\");
}

#[test]
fn a_setting_that_is_not_known_is_not_repeated() {
    assert_eq!(answer("\x1bP$q\r\n\x1b\\"), "\x1bP0$r\x1b\\");
    assert_eq!(answer("\x1bP$q\r%\r\x1b\\"), "");
}

#[test]
fn a_title_is_not_told() {
    for title in ["\x1b]0;%\x07", "\x1b]2;%\x1b\\", "\x1b]2;%\x07\x1b[22t"] {
        assert_eq!(answer(&format!("{title}\x1b[21t")), "\x1b]l\x1b\\");
        assert_eq!(answer(&format!("{title}\x1b[20t")), "");
    }
}

#[test]
fn an_image_that_is_refused_is_refused_in_our_words() {
    for (command, refusal) in [
        ("a=$;", "unsupported action"),
        ("f=%;", "unsupported format"),
        ("f=32,o=%;", "unsupported compression"),
    ] {
        let answer = answer(&format!("\x1b_Gi=7,{command}\x1b\\"));
        assert_eq!(answer, format!("\x1b_Gi=7;EINVAL:{refusal}\x1b\\"));
    }
    let no_image = answer("\x1b_Gi=7,f=32,s=1,v=1;%\x1b\\");
    let refusal = "\x1b_Gi=7;EINVAL:invalid base64 payload: ";
    assert!(no_image.starts_with(refusal), "{no_image:?}");
    assert_eq!(answer("\x1b_Gi=7,a=%;\x1b\\"), "");
    assert_eq!(answer("\x1b_Gi=7,a=q,t=%;%\x1b\\"), "\x1b_Gi=7;OK\x1b\\");
}

#[test]
fn a_notification_is_named_by_letters_and_digits() {
    let answer = answer("\x1b]99;i=\r%\r:p=alive;\x1b\\");
    assert_eq!(answer, "\x1b]99;i=touchtmpx:p=alive;\x1b\\");
}

#[test]
fn a_color_is_answered_with_numbers() {
    let one = answer("\x1b]4;1;?\x07");
    assert!(one.starts_with("\x1b]4;1;rgb:"), "{one:?}");
    assert_eq!(answer("\x1b]4;%;?;1;?;2;%\x07"), one);
    assert_eq!(answer("\x1b]10;%;%\x07\x1b]7501;?%\x07"), "");
}

/// The host may let its own answer end a line.
#[test]
fn the_answerback_is_the_hosts_text() {
    let mut term = Terminal::new(80, 24);
    term.set_answerback("me\r");
    term.feed(b"\x05");
    assert_eq!(term.take_output(), b"me\r");
}
