/*
 * tako-core — Terminal engine
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako-core
 * SPDX-License-Identifier: MIT
 */

//! Private keys for a login: a new one for this device, or one that the user
//! brings along.

use russh::keys::ssh_key::LineEnding;
use russh::keys::{Algorithm, HashAlg, PrivateKey, decode_secret_key};

/// A private key and what a server gets to see of it.
#[derive(Clone, PartialEq, uniffi::Record)]
pub struct SshKey {
    /// The private key without a passphrase, as `SshAuth::PrivateKey` takes it.
    /// Keep it where the system keeps secrets.
    pub pem: String,
    /// The line for `~/.ssh/authorized_keys` on the server.
    pub public_line: String,
    /// The name of the algorithm, such as `ssh-ed25519`.
    pub algorithm: String,
    /// The `SHA256:...` form of `ssh-keygen -l`.
    pub fingerprint: String,
}

/// Only what a server sees: the private part does not belong into a log.
impl std::fmt::Debug for SshKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "SshKey({} {})", self.algorithm, self.fingerprint)
    }
}

/// Why a private key cannot be used.
#[derive(Debug, Clone, PartialEq, uniffi::Error)]
pub enum SshKeyError {
    /// It needs a passphrase, or another one than this.
    Encrypted,
    Unreadable {
        detail: String,
    },
}

impl std::fmt::Display for SshKeyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Encrypted => f.write_str("the key needs its passphrase"),
            Self::Unreadable { detail } => f.write_str(detail),
        }
    }
}

impl std::error::Error for SshKeyError {}

fn unreadable(e: impl ToString) -> SshKeyError {
    SshKeyError::Unreadable {
        detail: e.to_string(),
    }
}

fn describe(key: &PrivateKey) -> Result<SshKey, SshKeyError> {
    let public = key.public_key();
    Ok(SshKey {
        pem: key
            .to_openssh(LineEnding::LF)
            .map_err(unreadable)?
            .to_string(),
        public_line: public.to_openssh().map_err(unreadable)?,
        algorithm: key.algorithm().to_string(),
        fingerprint: key.fingerprint(HashAlg::Sha256).to_string(),
    })
}

/// Whether the text is a private key under a passphrase. False if it is not
/// a private key at all.
pub(super) fn is_encrypted(pem: &str) -> bool {
    match PrivateKey::from_openssh(pem) {
        Ok(key) => key.is_encrypted(),
        // The older forms say so in their first lines.
        Err(_) => pem.contains("PRIVATE KEY-----") && pem.contains("ENCRYPTED"),
    }
}

/// Makes an Ed25519 key. `comment` is the end of its public line, by which
/// the owner of the server recognizes it.
#[uniffi::export]
pub fn ssh_new_key(comment: String) -> Result<SshKey, SshKeyError> {
    let mut rng = russh::keys::key::safe_rng();
    let mut key = PrivateKey::random(&mut rng, Algorithm::Ed25519).map_err(unreadable)?;
    // A line break would start another line of the server's file.
    let comment: String = comment.chars().filter(|c| !c.is_control()).collect();
    key.set_comment(comment);
    describe(&key)
}

/// Reads a private key in any form that `SshAuth::PrivateKey` takes, and
/// returns it without its passphrase.
#[uniffi::export]
pub fn ssh_read_key(pem: String, passphrase: Option<String>) -> Result<SshKey, SshKeyError> {
    let passphrase = passphrase.filter(|p| !p.is_empty());
    match decode_secret_key(&pem, passphrase.as_deref()) {
        Ok(key) => describe(&key),
        Err(_) if is_encrypted(&pem) => Err(SshKeyError::Encrypted),
        Err(e) => Err(unreadable(e)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    #[test]
    fn a_new_key_can_be_read_again() {
        let key = ssh_new_key("my phone\nssh-rsa AAAA".to_string()).unwrap();
        assert_eq!(key.algorithm, "ssh-ed25519");
        assert!(key.public_line.starts_with("ssh-ed25519 AAAA"));
        assert!(key.public_line.ends_with(" my phonessh-rsa AAAA"));
        assert_eq!(key.public_line.lines().count(), 1);
        assert_eq!(ssh_read_key(key.pem.clone(), None), Ok(key.clone()));
        assert_ne!(ssh_new_key(String::new()).unwrap().pem, key.pem);
    }

    /// OpenSSH has to see the same key.
    #[test]
    fn a_key_has_the_public_line_and_the_fingerprint_of_ssh_keygen() {
        let dir = std::env::temp_dir().join(format!("tako-key-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("key");
        let key = ssh_new_key("phone".to_string()).unwrap();
        std::fs::write(&path, &key.pem).unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        let ssh_keygen = |args: &[&str]| {
            let mut command = Command::new("ssh-keygen");
            let output = command.args(args).arg("-f").arg(&path).output();
            String::from_utf8(output.unwrap().stdout).unwrap()
        };
        assert_eq!(ssh_keygen(&["-y"]).trim(), key.public_line);
        assert!(ssh_keygen(&["-l"]).contains(&key.fingerprint));

        ssh_keygen(&["-p", "-P", "", "-N", "secret", "-q"]);
        let locked = std::fs::read_to_string(&path).unwrap();
        for wrong in [None, Some(String::new()), Some("other".to_string())] {
            let read = ssh_read_key(locked.clone(), wrong);
            assert_eq!(read, Err(SshKeyError::Encrypted));
        }
        let read = ssh_read_key(locked, Some("secret".to_string())).unwrap();
        assert_eq!(read.public_line, key.public_line);
        assert_eq!(
            ssh_read_key(read.pem, None).unwrap().fingerprint,
            key.fingerprint
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_log_gets_no_secrets() {
        use crate::ssh::{SshAuth, SshHost};
        let key = ssh_new_key("phone".to_string()).unwrap();
        let hidden = key.pem.lines().nth(1).unwrap().to_string();
        assert!(format!("{key:?}").contains(&key.fingerprint));
        let host = |auth| SshHost {
            host: "example.org".to_string(),
            port: 22,
            username: "somebody".to_string(),
            auth,
            timeout: 0,
            keepalive: 0,
        };
        let password = "correct horse".to_string();
        let logs = [
            format!("{key:?}"),
            format!(
                "{:?}",
                host(SshAuth::Password {
                    password: password.clone()
                })
            ),
            format!(
                "{:#?}",
                host(SshAuth::PrivateKey {
                    pem: key.pem.clone(),
                    passphrase: Some(password.clone()),
                })
            ),
        ];
        for log in logs {
            assert!(!log.contains(&hidden) && !log.contains(&password), "{log}");
        }
    }

    #[test]
    fn other_text_is_no_key() {
        for text in ["", "hello", "ssh-ed25519 AAAA phone"] {
            let read = ssh_read_key(text.to_string(), None);
            assert!(
                matches!(read, Err(SshKeyError::Unreadable { .. })),
                "{text}"
            );
        }
    }
}
