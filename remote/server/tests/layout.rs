// tako-core — shared terminal layouts
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

use serde_json::{Value, json};
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::process::{Command, Stdio};

#[test]
fn independent_clients_and_restart_preserve_shelf_and_splits() {
    let root = std::env::temp_dir().join(format!("trp-layout-{}", std::process::id()));
    let root = std::path::Path::new("/tmp").join(root.file_name().unwrap());
    std::fs::create_dir(&root).unwrap();
    std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();
    let run = |args: &[&str], data: Value| {
        let mut child = Command::new(env!("CARGO_BIN_EXE_tako-server"))
            .env("TAKO_SERVER_DIR", &root)
            .args(["--json", "server"])
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        if !data.is_null() {
            child
                .stdin
                .take()
                .unwrap()
                .write_all(data.to_string().as_bytes())
                .unwrap();
        }
        let out = child.wait_with_output().unwrap();
        serde_json::from_slice::<Value>(&out.stdout).unwrap()
    };
    let pane = |id: &str, mode: &str| {
        json!({
            "id":id,"rect":[10,20,300,200],"mode":mode,"restoreMode":"normal","zOrder":1
        })
    };
    let layout = json!({"version":1,"windows":[{
        "frame":[12,20,1280,720],"selectedTab":0,"tabs":[{
            "id":"work","focus":"a","tiled":["a","b"],
            "root":{"split":{"direction":"horizontal","ratio":0.37,
                "left":{"view":{"id":"a","session":"alpha"}},
                "right":{"view":{"id":"b","session":"beta"}}}},
            "panes":[pane("b","minimized"),pane("a","normal")]
        }]
    }],"workspaces":[{"id":"w","name":"Work","tabs":["work"],
        "appearance":{"theme":"Night","background":"101418","fontSize":14}}]});
    assert_eq!(
        run(&["layout", "get"], Value::Null)["result"]["revision"],
        0
    );
    assert_eq!(
        run(&["layout", "set", "0"], layout.clone())["result"]["revision"],
        1
    );
    assert_eq!(
        run(&["layout", "get"], Value::Null)["result"]["layout"],
        layout
    );
    assert_eq!(run(&["layout", "set", "0"], layout.clone())["ok"], false);
    use std::os::fd::AsRawFd;
    let lock = std::fs::File::open(root.join("layout.lock")).unwrap();
    assert_eq!(unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX) }, 0);
    assert_eq!(run(&["layout", "set", "1"], layout.clone())["ok"], false);
    drop(lock);
    let mut bad = layout.clone();
    bad["windows"][0]["tabs"][0]["root"]["split"]["ratio"] = json!(2);
    assert_eq!(run(&["layout", "set", "1"], bad)["ok"], false);
    run(&["stop"], Value::Null);
    for _ in 0..100 {
        if !root.join("broker.sock").exists() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(!root.join("broker.sock").exists());
    let restored = run(&["layout", "get"], Value::Null);
    assert_eq!(restored["result"]["revision"], 1);
    assert_eq!(restored["result"]["layout"], layout);
    run(&["stop"], Value::Null);
    std::fs::remove_dir_all(root).unwrap();
}
