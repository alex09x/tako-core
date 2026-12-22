// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

use super::*;

fn change(v: &Value) -> Change<'_> {
    parse_change(v).unwrap()
}

fn code(result: Result<impl Sized>) -> &'static str {
    result.err().expect("a refusal").code
}

#[test]
fn a_batch_applies_whole_or_not_at_all() {
    let mut store = Store::default();
    let a = json!({"key":"example.org/a","base":null,"value":"YQ==","type":"text/plain"});
    let b = json!({"key":"example.org/b","base":null,"value":"Yg=="});
    store.apply(vec![change(&a), change(&b)]).unwrap();
    assert_eq!(store.revision, 1);

    let good = json!({"key":"example.org/a","base":"1","value":"Yw=="});
    let stale = json!({"key":"example.org/b","base":"9","value":"Yw=="});
    let failure = store
        .apply(vec![change(&good), change(&stale)])
        .unwrap_err();
    assert_eq!(failure.code, "conflict");
    let expected = json!([{"key":"example.org/b","revision":"1"}]);
    assert_eq!(failure.data()["current"], expected);
    assert_eq!(
        (store.revision, &*store.entries["example.org/a"].value),
        (1, "YQ==")
    );
    let twice = vec![change(&good), change(&good)];
    assert_eq!(code(store.apply(twice)), "invalid_request");
}

#[test]
fn a_revision_is_never_reused_after_a_delete() {
    let mut store = Store::default();
    let create = json!({"key":"example.org/a","base":null,"value":""});
    store.apply(vec![change(&create)]).unwrap();
    let delete = json!({"key":"example.org/a","base":"1","delete":true});
    store.apply(vec![change(&delete)]).unwrap();
    store.apply(vec![change(&create)]).unwrap();
    assert_eq!(store.entries["example.org/a"].revision, 3);
    // A client still holding the first value cannot touch the new one.
    assert_eq!(code(store.apply(vec![change(&delete)])), "conflict");
}

#[test]
fn a_cursor_sees_deletions_until_they_are_forgotten() {
    let mut store = Store::default();
    let key = |n: usize| format!("example.org/k{n:03}");
    for n in 0..=MAX_MARKERS {
        let create = json!({"key":key(n),"base":null,"value":""});
        store.apply(vec![change(&create)]).unwrap();
        let base = store.revision.to_string();
        let delete = json!({"key":key(n),"base":base,"delete":true});
        store.apply(vec![change(&delete)]).unwrap();
    }
    assert_eq!(code(store.since("", 0)), "cursor_expired");
    assert_eq!(code(store.since("", store.revision + 1)), "cursor_expired");
    let seen = store.since("example.org/", store.floor).unwrap();
    assert_eq!(seen.len(), MAX_MARKERS);
    assert_eq!(seen[0]["deleted"], true);
    assert!(store.since("other.org/", store.floor).unwrap().is_empty());
}

#[test]
fn limits_and_names_are_checked() {
    for key in [
        "a",
        "a/b",
        "example.org",
        "example.org/",
        ".org/a",
        "a..b/c",
        "Example.org/a",
        "example.org/a b",
    ] {
        assert!(!valid_key(key), "{key}");
    }
    assert!(valid_key("prod.codes/pane/title"));
    let big = base64::encode(&vec![0; MAX_VALUE + 1]);
    for (v, expected) in [
        (json!({"key":"example.org/a","value":""}), "invalid_request"),
        (
            json!({"key":"example.org/a","base":null,"value":"YQ"}),
            "invalid_request",
        ),
        (
            json!({"key":"example.org/a","base":null,"delete":true}),
            "invalid_request",
        ),
        (
            json!({"key":"example.org/a","base":null,"value":"","type":"a\nb"}),
            "invalid_request",
        ),
        (
            json!({"key":"example.org/a","base":null,"value":big}),
            "limit_exceeded",
        ),
    ] {
        assert_eq!(code(parse_change(&v)), expected);
    }
    let full = base64::encode(&vec![0; MAX_VALUE]);
    let mut store = Store::default();
    for n in 0..MAX_SCOPE / MAX_VALUE - 1 {
        let v = json!({"key":format!("example.org/{n}"),"base":null,"value":full});
        store.apply(vec![change(&v)]).unwrap();
    }
    let last = json!({"key":"example.org/last","base":null,"value":full});
    assert_eq!(code(store.apply(vec![change(&last)])), "limit_exceeded");
}
