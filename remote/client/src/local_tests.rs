// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

use super::beside;
use std::{fs, os::unix::fs::symlink, path::PathBuf};

struct Dir(PathBuf);

impl Dir {
    /// A Mac with the app, and a link to its client in another directory.
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("tako-beside-{}-{name}", std::process::id()));
        // Never one that is there already: it is removed at the end.
        fs::create_dir(&dir).unwrap();
        for part in ["bin", "App/MacOS", "App/Helpers"] {
            fs::create_dir_all(dir.join(part)).unwrap();
        }
        fs::write(dir.join("App/MacOS/takoctl"), "").unwrap();
        symlink("../App/MacOS/takoctl", dir.join("bin/tako")).unwrap();
        Self(dir)
    }

    fn put(&self, file: &str) -> PathBuf {
        fs::write(self.0.join(file), "").unwrap();
        self.0.join(file).canonicalize().unwrap()
    }

    /// The server for the client that is started by this path.
    fn server(&self, client: &str) -> Option<PathBuf> {
        beside(&self.0.join(client)).map(|path| path.canonicalize().unwrap())
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_link_leads_to_the_server_of_the_app() {
    let dir = Dir::new("link");
    assert_eq!(dir.server("bin/tako"), None);
    let linked = dir.put("bin/tako-server");
    assert_eq!(dir.server("bin/tako"), Some(linked), "beside the link");
    let server = dir.put("App/Helpers/tako-server");
    assert_eq!(dir.server("bin/tako"), Some(server.clone()));
    assert_eq!(dir.server("App/MacOS/takoctl"), Some(server));
}
