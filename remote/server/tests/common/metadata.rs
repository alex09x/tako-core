// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

//! Values kept with a session or the server, over real brokers.
use super::peer::*;
use super::*;
use std::time::Instant;

#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn metadata_is_shared_watched_and_outlives_the_broker() {
    let f = Fixture::new();
    let id = echo(&f, "one");
    let (mut a, mut b) = (Peer::new(&f), Peer::new(&f));
    let scope = json!({"name":"one","sessionId":id});
    let since = json!({"scope":scope,"prefix":"example.org/","since":"0"});
    let watch = b.ok(0, "metadata.watch", since);
    assert_eq!(
        (&watch["revision"], &watch["changes"]),
        (&json!("0"), &json!([]))
    );
    let create =
        |key: &str, value: &str| json!({"key":key,"base":null,"value":value,"type":"text/plain"});
    let changes = json!([
        create("example.org/title", "YnVpbGQ="),
        create("other.org/x", "")
    ]);
    let apply = json!({"scope":scope,"changes":changes});
    assert_eq!(a.ok(0, "metadata.apply", apply.clone())["revision"], "1");
    let told = b.event(0, "metadata.changed");
    assert_eq!(
        (&told["watch"], &told["revision"]),
        (&watch["watch"], &json!("1"))
    );
    let expected = json!([{"key":"example.org/title","revision":"1","type":"text/plain"}]);
    assert_eq!(told["changes"], expected);
    let conflict = b.refused(0, "metadata.apply", apply);
    assert_eq!(conflict["code"], "conflict");
    assert_eq!(conflict["current"][0]["revision"], "1");

    let delete = json!([{"key":"example.org/title","base":"1","delete":true}]);
    b.ok(0, "metadata.apply", json!({"scope":scope,"changes":delete}));
    let gone = b.event(0, "metadata.changed")["changes"].take();
    assert_eq!(
        gone,
        json!([{"key":"example.org/title","revision":"2","deleted":true}])
    );
    b.ok(0, "metadata.unwatch", json!({"watch":watch["watch"]}));

    let on_server = json!([
        create("example.org/a", "MQ=="),
        create("example.org/b", "Mg==")
    ]);
    a.ok(
        0,
        "metadata.apply",
        json!({"scope":"server","changes":on_server}),
    );
    drop((a, b));
    f.ok(&["server", "stop"]);
    let until = Instant::now() + Duration::from_secs(5);
    while f.0.join("run/broker.sock").exists() {
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(10));
    }
    f.ok(&["server", "start"]);
    let mut p = Peer::new(&f);
    let page = p.ok(0, "metadata.list", json!({"scope":"server","limit":1}));
    assert_eq!(
        (&page["entries"][0]["key"], &page["next"]),
        (&json!("example.org/a"), &json!("example.org/a"))
    );
    let page = p.ok(
        0,
        "metadata.list",
        json!({"scope":"server","after":"example.org/a","values":true}),
    );
    assert_eq!(
        (&page["entries"][0]["value"], &page["next"]),
        (&json!("Mg=="), &Value::Null)
    );
    let keys = json!({"scope":scope,"keys":["other.org/x","example.org/title"]});
    let kept = p.ok(0, "metadata.get", keys);
    assert_eq!(
        (&kept["revision"], kept["entries"].as_array().unwrap().len()),
        (&json!("2"), 1)
    );
}

#[test]
#[ignore = "requires the pinned tako-session binary in TAKO_TEST_SESSION"]
fn metadata_of_an_ended_session_goes_only_after_the_grace_period() {
    let f = Fixture::new();
    let serve = |grace: &str| {
        let status = Command::new(f.0.join("tako"))
            .env("TAKO_SERVER_DIR", f.0.join("run"))
            .env("TAKO_TEST_METADATA_GRACE", grace)
            .args(["server", "serve"])
            .spawn();
        status.unwrap()
    };
    let wait = |ok: &mut dyn FnMut() -> bool| {
        let until = Instant::now() + Duration::from_secs(5);
        while !ok() {
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    let sock = f.0.join("run/broker.sock");
    let restart = |mut broker: std::process::Child, grace: &str| {
        f.ok(&["server", "stop"]);
        broker.wait().unwrap();
        serve(grace)
    };
    std::fs::create_dir(f.0.join("run")).unwrap();
    fs::set_permissions(f.0.join("run"), fs::Permissions::from_mode(0o700)).unwrap();
    let broker = serve("0");
    wait(&mut || UnixStream::connect(&sock).is_ok());
    let (one, two) = (echo(&f, "one"), echo(&f, "two"));
    let mut p = Peer::new(&f);
    let change = json!([{"key":"example.org/a","base":null,"value":""}]);
    for (name, id) in [("one", &one), ("two", &two)] {
        let scope = json!({"name":name,"sessionId":id});
        p.ok(0, "metadata.apply", json!({"scope":scope,"changes":change}));
    }
    p.ok(0, "session.close", json!({"name":"one","sessionId":one}));
    wait(&mut || UnixStream::connect(f.0.join("run/s/one")).is_err());
    drop(p);
    let file = |id: &str| f.0.join(format!("run/metadata/s-{id}.json"));
    // The first sweep that misses a session only notes the time.
    let broker = restart(broker, "0");
    wait(&mut || {
        fs::read_to_string(file(&one)).is_ok_and(|t| !t.contains("\"missingSince\":null"))
    });
    assert!(
        fs::read_to_string(file(&two))
            .unwrap()
            .contains("\"missingSince\":null")
    );
    let broker = restart(broker, "3600");
    wait(&mut || UnixStream::connect(&sock).is_ok());
    std::thread::sleep(Duration::from_millis(300));
    assert!(file(&one).exists(), "still within the grace period");
    let mut broker = restart(broker, "0");
    wait(&mut || !file(&one).exists());
    assert!(file(&two).exists());
    f.ok(&["session", "close", "two"]);
    f.ok(&["server", "stop"]);
    broker.wait().unwrap();
}
