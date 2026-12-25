// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

use super::*;

fn reply(restore: &str, epoch: &str, same: bool, input: &str) -> Value {
    json!({"ready":true,"restore":restore,"epoch":epoch,"sameWriter":same,"inputOffset":input})
}

fn shape(columns: u8, changes: usize) -> Shape {
    Shape {
        size: [24, 0, columns, 0, 0, 0, 0, 0],
        changes,
    }
}

fn begin(p: &mut Place, reply: &Value, resend: bool) -> Start {
    p.connect(resend);
    p.begin(reply)
}

/// A place that has shown everything up to 110 and typed five bytes, three
/// of them accepted.
fn typing() -> Place {
    let mut p = Place::new(&json!("id"), &json!({"inputWindow":8}));
    assert!(!p.look(shape(80, 0), false));
    let first = reply("full", "1", false, "40");
    // Until something was drawn there is nothing to throw away.
    assert_eq!(begin(&mut p, &first, true), Start::Clear);
    assert_eq!(begin(&mut p, &first, true), Start::Clear);
    assert!(due(&mut p).is_empty() && !p.ready);
    p.drawn = true;
    p.shown(5000);
    p.start(&json!({"offset":"100"}));
    p.shown(10);
    p.input(b"abcde");
    assert_eq!(due(&mut p), "abcde");
    p.accept(&json!({"offset":"43"}));
    p
}

/// What goes out now.
fn due(p: &mut Place) -> String {
    String::from_utf8(p.due(usize::MAX)).unwrap()
}

/// The next connection is ready after this `reply`. Returns what goes out then,
/// and how much is lost.
fn next(p: &mut Place, reply: &Value, resend: bool) -> (String, usize) {
    begin(p, reply, resend);
    assert!(due(p).is_empty(), "too early");
    p.start(&json!({"offset":"110"}));
    (due(p), p.dropped)
}

#[test]
fn a_takeover_is_asked_for_once() {
    let mut p = Place::default();
    assert!(!p.take_over(false));
    assert!(p.take_over(true));
    assert!(!p.take_over(true), "the reply was lost, not the request");
}

#[test]
fn a_delta_continues_the_screen_and_a_full_restore_replaces_it() {
    let mut p = typing();
    assert_eq!(p.resume(), json!({"epoch":"1","outputOffset":"110"}));
    assert_eq!(
        begin(&mut p, &reply("delta", "2", true, "43"), false),
        Start::Keep
    );
    // Lost again halfway through the missed output: still exact.
    p.shown(7);
    assert_eq!(p.resume(), json!({"epoch":"2","outputOffset":"117"}));
    // Lost halfway through a full screen: what is there cannot be continued.
    assert_eq!(
        begin(&mut p, &reply("full", "3", true, "43"), false),
        Start::Reset
    );
    p.shown(7);
    assert_eq!(p.resume()["outputOffset"], u64::MAX.to_string());
    p.start(&json!({"offset":"300"}));
    assert_eq!(p.resume(), json!({"epoch":"3","outputOffset":"300"}));
}

/// The user was told while the server had the question for the exact place.
#[test]
fn a_picture_with_more_in_it_is_not_continued() {
    let mut p = typing();
    p.connect(true);
    assert_eq!(p.resume()["outputOffset"], "110");
    p.tell();
    p.disturb("lost");
    assert_eq!(p.begin(&reply("delta", "2", true, "43")), Start::Again);
    let whole = json!({"epoch":"2","outputOffset":u64::MAX.to_string()});
    assert!(p.resume() == whole && !p.ready && p.told);
    let sent = next(&mut p, &reply("full", "3", true, "43"), true);
    assert_eq!((sent, p.told), (("de".into(), 0), false));
    assert_eq!(p.resume(), json!({"epoch":"3","outputOffset":"110"}));
}

#[test]
fn a_terminal_that_changed_its_size_asks_for_a_whole_screen() {
    let mut p = typing();
    let exact = json!({"epoch":"1","outputOffset":"110"});
    let whole = json!({"epoch":"1","outputOffset":u64::MAX.to_string()});
    assert!(!p.look(shape(80, 0), true) && p.resume() == exact);
    for (now, connected, told) in [
        (shape(90, 1), true, true),
        // Smaller for a moment: there is no new size to tell.
        (shape(90, 3), true, false),
        (shape(70, 4), false, false),
        (shape(70, 6), false, false),
    ] {
        assert_eq!(p.look(now, connected), told, "{now:?}");
        // Neither more output nor accepted input makes it exact again, and
        // nor does a try to connect that fails.
        p.shown(5);
        p.input(b"f");
        p.accept(&json!({"offset":"46"}));
        assert!(!p.look(now, false) && p.resume() == whole, "{now:?}");
        begin(&mut p, &reply("full", "1", true, "46"), false);
        p.start(&json!({"offset":"110"}));
        assert!(!p.look(now, true) && p.resume() == exact, "{now:?}");
    }
}

#[test]
fn only_input_the_program_did_not_get_is_typed_again() {
    // One more byte went in before the connection broke.
    let mut p = typing();
    begin(&mut p, &reply("delta", "2", true, "44"), true);
    // Lost before it could be sent: still to be typed, still once.
    let again = next(&mut p, &reply("delta", "3", true, "44"), true);
    assert_eq!(again, ("e".into(), 0));
    assert!(due(&mut p).is_empty());
    p.accept(&json!({"offset":"45"}));
    let again = next(&mut p, &reply("delta", "4", true, "45"), true);
    assert_eq!(again, ("".into(), 0));

    let mut p = typing();
    let lost = next(&mut p, &reply("delta", "2", true, "44"), false);
    assert_eq!(lost, ("".into(), 1));
    // Somebody else typed meanwhile: their offsets say nothing about ours.
    let mut p = typing();
    let lost = next(&mut p, &reply("full", "9", false, "45"), true);
    assert_eq!(lost, ("".into(), 2));
}

/// It is less than was reported, more than was sent, or no number. A script does
/// not go on after that, as after somebody else's input.
#[test]
fn after_a_count_that_cannot_be_true_nothing_is_typed_again() {
    let no_count = ["", "-43", "+43", "043", "43.0", " 43"];
    let other = ["0", "42", "46", "18446744073709551615"];
    for at in other.into_iter().chain(no_count) {
        let mut p = typing();
        p.input(b"f");
        let lost = next(&mut p, &reply("delta", "2", true, at), true);
        assert_eq!((lost, p.others), (("".into(), 3), true), "{at}");
    }
    for (at, rest) in [("43", "def"), ("44", "ef"), ("45", "f")] {
        let mut p = typing();
        p.input(b"f");
        let again = next(&mut p, &reply("delta", "2", true, at), true);
        assert_eq!((again, p.others), ((rest.into(), 0), false), "{at}");
    }
    let mut p = typing();
    let none = json!({"ready":true,"restore":"delta","epoch":"2","sameWriter":true});
    assert_eq!(next(&mut p, &none, true), ("".into(), 2));
}

#[test]
fn what_is_typed_too_early_is_due_at_the_start() {
    let first = reply("full", "1", false, "0");
    for (mut p, now) in [
        (Place::new(&json!("id"), &json!({"inputWindow":8})), "now"),
        // A session that does not report what it has accepted.
        (Place::default(), "now, and more"),
    ] {
        assert_eq!(p.room(), MOST_HELD);
        p.connect(false);
        p.input(b"ear");
        p.begin(&first);
        p.input(b"ly");
        assert_eq!(p.room(), MOST_HELD - 5);
        assert_eq!((due(&mut p), p.held()), ("".into(), 5));
        p.start(&json!({"offset":"0"}));
        assert_eq!((due(&mut p), p.held()), ("early".into(), 0));
        p.input(b"now, and more");
        assert_eq!(due(&mut p), now);
        assert_eq!(p.held(), 13 - now.len());
    }
}

/// If somebody else has typed into the session since, it is the end of a text
/// that nobody knows there.
#[test]
fn what_was_never_sent_goes_to_the_next_connection_or_is_lost() {
    for (resend, same, sent, lost) in [
        (true, true, "defgh", 0),
        (true, false, "", 5),
        (false, true, "h", 4),
        (false, false, "", 5),
    ] {
        let mut p = typing();
        p.connect(resend);
        p.input(b"fg");
        p.connect(resend);
        p.input(b"h");
        p.begin(&reply("full", "2", same, "43"));
        p.start(&json!({"offset":"110"}));
        assert_eq!((due(&mut p), p.dropped), (sent.into(), lost));
        assert_eq!(p.held(), 0);
    }
    // Everything before it has arrived.
    for (same, sent, lost) in [(true, "fg", 0), (false, "", 2)] {
        let mut p = typing();
        p.accept(&json!({"offset":"45"}));
        p.input(b"fg");
        let next = next(&mut p, &reply("full", "2", same, "45"), true);
        assert_eq!(next, (sent.into(), lost));
    }
}

/// A part of it was typed when the user had been told of the break already.
#[test]
fn a_text_that_is_too_long_is_lost_as_a_whole() {
    let mut p = typing();
    p.connect(true);
    p.input(b"fg");
    p.word = Some(Instant::now());
    p.tell();
    p.connect(true);
    assert!(p.told && p.word.is_none(), "until there is an answer");
    let sent = next(&mut p, &reply("delta", "2", true, "43"), true);
    assert_eq!((sent, p.told), (("defg".into(), 0), false));
    let much = MOST_HELD - 1;
    p.typed(&vec![b'x'; much], Fate::Kept);
    assert_eq!((p.room(), p.dropped), (1, 0));
    p.tear();
    assert_eq!((p.room(), p.dropped), (MOST_HELD, much));
    p.typed(b"y", p.text.fate(Fate::Dropped));
    let much = much + 1;
    let lost = next(&mut p, &reply("delta", "3", true, "43"), true);
    assert_eq!(lost, ("".into(), much + 4));
    // That was the last one of it.
    p.input(b"new");
    assert_eq!(due(&mut p), "new");
    let sent = next(&mut p, &reply("delta", "4", true, "43"), true);
    assert_eq!(sent, ("new".into(), much + 4));
}

/// The connection breaks while it is being pasted, and comes back before it is at
/// its end.
#[test]
fn the_rest_of_a_text_goes_where_its_beginning_has_gone() {
    for (resend, same, sent, lost) in [
        (true, true, "defghij", 0),
        (true, false, "", 7),
        // The program has had the beginning, and gets no end without a middle.
        (false, true, "", 7),
        (false, false, "", 7),
    ] {
        let mut p = typing();
        let part = |p: &mut Place, keys, new| p.typed(keys, p.text.fate(new));
        part(&mut p, b"f", Fate::Kept);
        part(&mut p, b"g", Fate::Dropped);
        p.connect(resend);
        part(&mut p, b"h", Fate::Kept);
        p.begin(&reply("full", "2", same, "43"));
        part(&mut p, b"i", Fate::Kept);
        p.start(&json!({"offset":"110"}));
        part(&mut p, b"j", Fate::Kept);
        assert_eq!((due(&mut p), p.dropped), (sent.into(), lost));
    }
    // Nobody has promised anything for this one.
    let mut p = typing();
    p.typed(b"f", Fate::Dropped);
    p.connect(true);
    p.typed(b"g", p.text.fate(Fate::Kept));
    let next = next(&mut p, &reply("full", "2", true, "45"), true);
    assert_eq!(next, ("".into(), 0));
}

#[test]
fn unaccepted_input_stays_within_the_window() {
    // Two bytes are on their way.
    let mut p = typing();
    p.input(b"123456789");
    assert_eq!(p.due(4), b"1234");
    assert_eq!(due(&mut p), "56");
    p.accept(&json!({"offset":"45"}));
    assert_eq!(due(&mut p), "78");
    p.accept(&json!({"offset":"53"}));
    assert_eq!(due(&mut p), "9");
    // An older session reports nothing, so nothing is kept.
    let mut old = Place::new(&Value::Null, &json!({"inputWindow":8}));
    let plain = json!({"attached":"x","ready":false});
    assert_eq!(begin(&mut old, &plain, false), Start::Keep);
    assert!(old.ready && !old.known());
    old.input(&[0; 100]);
    assert_eq!((old.due(60).len(), old.due(60).len()), (60, 40));
    assert!(old.held() == 0 && old.waiting.is_empty());
    // After a break nobody knows what has become of it.
    assert!(!old.others);
    old.input(b"more");
    begin(&mut old, &plain, true);
    assert_eq!((old.others, old.held(), old.dropped), (true, 0, 4));
}
