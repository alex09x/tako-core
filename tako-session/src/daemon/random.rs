/*
 * tako-core — persistent terminal sessions
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako-core
 * SPDX-License-Identifier: MIT
 */

//! The random numbers of the system, for the id of a session and the epochs of
//! its writers.
use std::fs::File;
use std::io::{Error, Read, Result};
use std::os::fd::{AsRawFd, RawFd};

/// Where they come from. A source stays open as long as the daemon: a writer
/// can come when no descriptor is left, and that must not end the session.
pub enum Random {
    Call,
    /// Linux before 3.17 has no call for them.
    File(File),
}

impl Random {
    pub fn open() -> Result<Random> {
        match fill(&mut [0]) {
            Ok(()) => Ok(Random::Call),
            Err(_) => File::open("/dev/urandom").map(Random::File),
        }
    }

    /// The daemon closes everything else that the client had open.
    pub fn raw_fd(&self) -> Option<RawFd> {
        match self {
            Random::Call => None,
            Random::File(file) => Some(file.as_raw_fd()),
        }
    }

    pub fn bytes<const N: usize>(&self) -> Result<[u8; N]> {
        let mut bytes = [0; N];
        match self {
            Random::Call => fill(&mut bytes)?,
            Random::File(file) => (&mut &*file).read_exact(&mut bytes)?,
        }
        Ok(bytes)
    }
}

/// Up to 256 bytes, which come all at once.
#[cfg(target_os = "linux")]
fn fill(bytes: &mut [u8]) -> Result<()> {
    loop {
        // The call itself: the standard library knows the function `getrandom`
        // by a weak symbol, and a static program that is optimized as a whole
        // can end up without it.
        // SAFETY: bytes is valid for its length.
        let got = unsafe { libc::syscall(libc::SYS_getrandom, bytes.as_mut_ptr(), bytes.len(), 0) };
        if got == bytes.len() as libc::c_long {
            return Ok(());
        }
        let e = Error::last_os_error();
        if got >= 0 || e.kind() != std::io::ErrorKind::Interrupted {
            return Err(e);
        }
    }
}

#[cfg(not(target_os = "linux"))]
fn fill(bytes: &mut [u8]) -> Result<()> {
    // SAFETY: bytes is valid for its length.
    match unsafe { libc::getentropy(bytes.as_mut_ptr().cast(), bytes.len()) } {
        0 => Ok(()),
        _ => Err(Error::last_os_error()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn from_a_file() -> Random {
        Random::File(File::open("/dev/urandom").unwrap())
    }

    #[test]
    fn both_sources_give_new_numbers_each_time() {
        // The first is the call, unless the kernel has none.
        for random in [Random::open().unwrap(), from_a_file()] {
            let next = || random.bytes::<16>().unwrap();
            assert!(next() != next() && next() != [0; 16]);
        }
    }

    /// The part for a process of its own, where every other descriptor is in use.
    #[test]
    #[ignore = "the_file_is_there_when_no_descriptor_is_left runs it"]
    fn without_descriptors() {
        let random = from_a_file();
        let others: Vec<_> = std::iter::from_fn(|| File::open("/dev/null").ok()).collect();
        let refused = File::open("/dev/urandom").is_err();
        let bytes = random.bytes::<8>();
        drop(others);
        assert!(refused && bytes.unwrap() != [0; 8]);
    }

    #[test]
    fn the_file_is_there_when_no_descriptor_is_left() {
        let test = std::env::current_exe().unwrap();
        let run = "ulimit -n 64 && exec \"$0\" --ignored --exact daemon::random::tests::without_descriptors";
        let shell = Command::new("/bin/sh").args(["-c", run]).arg(test).output();
        let said = String::from_utf8(shell.unwrap().stdout).unwrap();
        assert!(said.contains("1 passed"), "{said}");
    }
}
