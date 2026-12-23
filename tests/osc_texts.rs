/*
 * tako — Terminal emulator
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako
 * SPDX-License-Identifier: MIT
 */

// The text of a command (a title, a directory, a link, a notification) goes on
// to the end of the command. A semicolon in it is part of it.

use tako_core::terminal::{Terminal, TerminalEvent};

fn terminal() -> Terminal {
    Terminal::new(20, 2)
}

/// What the host is told of one command.
fn event(command: &str) -> TerminalEvent {
    let mut t = terminal();
    t.feed(format!("\x1b]{command}\x07").as_bytes());
    let mut events = t.take_events();
    assert_eq!(events.len(), 1, "{command:?}: {events:?}");
    events.remove(0)
}

fn notification(title: &str, body: &str) -> TerminalEvent {
    TerminalEvent::Notification {
        title: title.into(),
        body: body.into(),
    }
}

#[test]
fn a_text_keeps_its_semicolons() {
    for command in ["0;make; make test", "2;make; make test"] {
        let title = TerminalEvent::TitleChanged("make; make test".into());
        assert_eq!(event(command), title);
    }
    let directory = "file:///tmp/a;b;";
    assert_eq!(
        event(&format!("7;{directory}")),
        TerminalEvent::PwdChanged(directory.into())
    );
    assert_eq!(
        event("9;done; 2 failed"),
        notification("", "done; 2 failed")
    );
    // The first one ends the title here.
    assert_eq!(
        event("777;notify;tests;done; 2 failed"),
        notification("tests", "done; 2 failed")
    );
}

#[test]
fn a_link_leads_to_all_of_its_target() {
    let mut t = terminal();
    t.feed(b"\x1b]8;id=1;http://a/?b;c=d;\x07x\x1b]8;;\x07y");
    let link = |col| t.active_grid().get(0, col).unwrap().hyperlink;
    let target = link(0).and_then(|link| t.hyperlink_uri(link));
    assert_eq!((target, link(1)), (Some("http://a/?b;c=d;"), None));
}

/// A part of a directory is another directory. And a checkpoint takes none that
/// is longer: a terminal with such a one could not be brought back.
#[test]
fn a_directory_that_is_too_long_is_none() {
    let longest = "a".repeat(1024);
    for (directory, fits) in [
        (longest.clone().into_bytes(), true),
        (format!("{longest}a").into_bytes(), false),
        (format!("{};", &longest[1..]).into_bytes(), true),
        (format!("{longest};").into_bytes(), false),
        // Each of these bytes becomes a character of three.
        (vec![0xff; 341], true),
        (vec![0xff; 342], false),
    ] {
        let mut t = terminal();
        t.feed(&[b"\x1b]7;", &directory[..], b"\x07"].concat());
        let text = String::from_utf8_lossy(&directory);
        assert_eq!(t.working_directory(), fits.then_some(&*text));
        let checkpoint = t.export_checkpoint().unwrap();
        terminal().import_checkpoint(&checkpoint).unwrap();
    }
}
