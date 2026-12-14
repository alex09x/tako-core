// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

use crate::{Result, error};
use std::{
    fs,
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::{Path, PathBuf},
};
pub fn directory() -> Result<PathBuf> {
    let uid = unsafe { libc::geteuid() };
    let root = std::env::var_os("TAKO_SERVER_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(format!("/tmp/tako-remote-{uid}")));
    if !root.is_absolute() || root.as_os_str().len() > 52 {
        return Err("TAKO_SERVER_DIR must be absolute and at most 52 bytes".into());
    }
    for dir in [&root, &root.join("s")] {
        private_dir(dir)?;
    }
    Ok(root)
}

pub fn private_dir(dir: &Path) -> Result<()> {
    let uid = unsafe { libc::geteuid() };
    match fs::DirBuilder::new().mode(0o700).create(dir) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(error(e)),
    }
    let m = dir.symlink_metadata().map_err(error)?;
    if !m.is_dir() || m.uid() != uid || m.mode() & 0o077 != 0 {
        return Err(format!("not a private directory: {}", dir.display()));
    }
    Ok(())
}
