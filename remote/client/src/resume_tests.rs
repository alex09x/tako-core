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
    assert!(p.due().is_empty() && !p.ready);
    p.drawn = true;
    p.shown(5000);
    p.start(&json!({"offset":"100"}));
    p.shown(10);
    p.typed(b"abcde");
    p.accept(&json!({"offset":"43"}));
    p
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
        p.typed(b"f");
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
    assert_eq!(p.due(), b"e");
    // Lost before it could be sent: still to be typed, still once.
    begin(&mut p, &reply("delta", "3", true, "44"), true);
    assert_eq!((p.due(), p.dropped), (b"e".to_vec(), 0));
    p.accept(&json!({"offset":"45"}));
    assert!(p.due().is_empty());

    let mut p = typing();
    begin(&mut p, &reply("delta", "2", true, "44"), false);
    assert_eq!((p.due(), p.dropped), (vec![], 1));
    // Somebody else typed meanwhile: their offsets say nothing about ours.
    let mut p = typing();
    begin(&mut p, &reply("full", "9", false, "45"), true);
    assert_eq!((p.due(), p.dropped), (vec![], 2));
}

#[test]
fn what_is_typed_too_early_is_due_at_the_start() {
    let first = reply("full", "1", false, "0");
    for (mut p, most, reported) in [
        (Place::new(&json!("id"), &json!({"inputWindow":8})), 8, true),
        // A session that does not report what it has accepted.
        (Place::default(), MOST_EARLY, false),
    ] {
        assert_eq!(p.room(), most);
        p.connect(false);
        p.typed(b"ear");
        p.begin(&first);
        p.typed(b"ly");
        assert_eq!(p.room(), most - 5);
        p.start(&json!({"offset":"0"}));
        assert_eq!(p.due(), b"early");
        assert_eq!(p.due().is_empty(), !reported);
        p.typed(b"now");
        assert_eq!(p.room(), if reported { 0 } else { usize::MAX });
    }
}

/// Nobody can have got it, whoever has typed into the session since.
#[test]
fn what_was_never_sent_goes_to_the_next_connection_or_is_lost() {
    for (resend, same) in [(true, true), (true, false), (false, true)] {
        let mut p = typing();
        p.connect(resend);
        // The two bytes that were sent count only if they will be again.
        assert_eq!(p.room(), if resend { 6 } else { 8 });
        p.typed(b"fg");
        p.connect(resend);
        p.typed(b"h");
        p.begin(&reply("full", "2", same, "43"));
        let (due, lost) = match (resend, same) {
            (true, true) => (&b"defgh"[..], 0),
            (true, false) => (&b"fgh"[..], 2),
            (false, _) => (&b"h"[..], 4),
        };
        p.start(&json!({"offset":"110"}));
        assert_eq!((&p.due()[..], p.dropped), (due, lost));
        assert_eq!(p.room(), 8 - due.len());
    }
}

#[test]
fn unaccepted_input_stays_within_the_window() {
    let mut p = typing();
    assert_eq!(p.room(), 6);
    p.accept(&json!({"offset":"45"}));
    assert_eq!(p.room(), 8);
    p.typed(&[0; 9]);
    assert_eq!(p.room(), 0);
    // An older session reports nothing, so nothing is held.
    let mut old = Place::new(&Value::Null, &json!({"inputWindow":8}));
    let plain = json!({"attached":"x","ready":false});
    assert_eq!(begin(&mut old, &plain, false), Start::Keep);
    assert!(old.ready && !old.known());
    old.typed(&[0; 100]);
    assert!(old.due().is_empty() && old.room() > 1 << 30);
}
