/*
 * tako-core — Terminal engine
 * Copyright (c) 2026 Alexander Panasenko
 *
 * Contact: alex@prod.codes
 * Author: https://prod.codes/about/
 * Project: https://github.com/alex09x/tako-core
 * SPDX-License-Identifier: MIT
 */

//! From the name of a host to a connection that is logged in.

use std::io::{Error, ErrorKind};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use russh::client::{self, AuthResult, DisconnectReason, Handle, KeyboardInteractiveAuthResponse};
use russh::keys::{HashAlg, PrivateKeyWithHashAlg, PublicKeyOrCertificate, decode_secret_key};
use russh::{MethodKind, MethodSet};
use tokio::io::Interest;
use tokio::net::TcpStream;
use tokio::sync::watch;
use tokio::task::JoinSet;
use tokio::time::{sleep, timeout};

use super::{SshAuth, SshEnd, SshPrompt, SshUnreachable};

/// How long one address of a host has before the next one is tried as well.
const HEAD_START: Duration = Duration::from_millis(250);

/// What a login asks the host about.
pub(super) trait Host: Send + Sync {
    fn on_host_key(&self, algorithm: String, fingerprint: String) -> bool;
    fn on_keyboard_interactive(
        &self,
        challenge_id: u64,
        name: String,
        instructions: String,
        prompts: Vec<SshPrompt>,
    );
}

/// Why there is no login: for a program, and in words.
#[derive(Debug)]
pub(super) struct Failure {
    pub(super) end: SshEnd,
    pub(super) reason: String,
}

impl Failure {
    /// The user has left, which is no failure to tell about.
    pub(super) fn left() -> Self {
        Self {
            end: SshEnd::Closed,
            reason: String::new(),
        }
    }

    pub(super) fn canceled(reason: impl Into<String>) -> Self {
        Self {
            end: SshEnd::Canceled,
            reason: reason.into(),
        }
    }

    fn unreachable(why: SshUnreachable, detail: impl ToString) -> Self {
        let detail = detail.to_string();
        Self {
            reason: format!("could not connect: {detail}"),
            end: SshEnd::Unreachable { why, detail },
        }
    }

    fn rejected(methods: &MethodSet) -> Self {
        let methods = methods.iter().map(String::from).collect();
        Self {
            end: SshEnd::Rejected { methods },
            reason: "authentication was rejected".to_string(),
        }
    }

    /// The server has ended the connection while the user was being asked.
    fn lost() -> Self {
        Self {
            end: SshEnd::Lost {
                detail: "the server did not wait for the answer".to_string(),
            },
            reason: "the connection was lost: the server did not wait for the answer".to_string(),
        }
    }

    fn broken(e: russh::Error) -> Self {
        Self {
            end: SshEnd::Lost {
                detail: e.to_string(),
            },
            reason: format!("authentication failed: {e}"),
        }
    }
}

/// Bridges russh's handler callbacks to the host's.
pub(super) struct Handler {
    host: Arc<dyn Host>,
    /// Set once the connection has ended without the client's doing.
    lost: watch::Sender<Option<String>>,
}

impl client::Handler for Handler {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        presented: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        let key = presented.public_key();
        // The `SHA256:...` form, so a user can compare it against what
        // `ssh-keygen -lf` prints for the host.
        let fingerprint = key.fingerprint(HashAlg::Sha256).to_string();
        let algorithm = key.algorithm().to_string();
        Ok(self.host.on_host_key(algorithm, fingerprint))
    }

    async fn disconnected(
        &mut self,
        reason: DisconnectReason<Self::Error>,
    ) -> Result<(), Self::Error> {
        let (said, end) = match reason {
            DisconnectReason::ReceivedDisconnect(info) => (info.message, Ok(())),
            DisconnectReason::Error(e) => (e.to_string(), Err(e)),
        };
        self.lost.send_replace(Some(said));
        end
    }
}

/// What we are willing to negotiate, and in what order.
///
/// russh's default list is deliberately narrow -- it calls it "safe" and
/// leaves the NIST curves out on principle. That is a defensible position
/// for a library and the wrong one for a terminal, because a server offering
/// only `ecdh-sha2-nistp*` is not reachable at all, and "cannot connect" is a
/// worse outcome than "negotiated a curve we would not have picked first".
/// OpenSSH offers them by default; older RHEL hosts and appliances sometimes
/// offer nothing else.
///
/// The larger Diffie-Hellman groups are here for the same reason. russh
/// stopped offering them because each exchange costs a server a good deal of
/// time, but a hardened server may offer nothing else.
///
/// They go on the end, so curve25519 -- and the post-quantum hybrid ahead of
/// it -- still win wherever the server knows them.
fn preferred_algorithms() -> russh::Preferred {
    let mut kex = russh::Preferred::DEFAULT.kex.to_vec();
    for name in [
        russh::kex::ECDH_SHA2_NISTP256,
        russh::kex::ECDH_SHA2_NISTP384,
        russh::kex::ECDH_SHA2_NISTP521,
        russh::kex::DH_G16_SHA512,
        russh::kex::DH_G18_SHA512,
        russh::kex::DH_G15_SHA512,
        russh::kex::DH_G17_SHA512,
    ] {
        if !kex.contains(&name) {
            kex.push(name);
        }
    }
    russh::Preferred {
        kex: std::borrow::Cow::Owned(kex),
        ..russh::Preferred::DEFAULT
    }
}

/// How a connection behaves and what it may negotiate.
fn client_config(keepalive: Option<Duration>) -> client::Config {
    let mut config = client::Config::default();
    // A shell can sit idle for hours; killing it because nobody typed
    // would be a bug, not a feature. Keepalives detect a dead peer
    // instead.
    config.inactivity_timeout = None;
    config.keepalive_interval = keepalive;
    config.preferred = preferred_algorithms();
    config
}

/// The first address that answers. A network can promise IPv6 and lose it, so
/// the next address does not wait until the system gives this one up.
async fn dial(host: &str, port: u16) -> Result<TcpStream, Failure> {
    let found = tokio::net::lookup_host((host, port)).await;
    let found = found.map_err(|e| Failure::unreachable(SshUnreachable::UnknownHost, e))?;
    let mut addresses: Vec<SocketAddr> = found.collect();
    addresses.reverse();
    let mut attempts = JoinSet::new();
    let mut last = None;
    loop {
        if let Some(address) = addresses.pop() {
            attempts.spawn(TcpStream::connect(address));
        }
        let ended = tokio::select! {
            ended = attempts.join_next() => ended,
            () = sleep(HEAD_START), if !addresses.is_empty() => continue,
        };
        match ended {
            Some(Ok(Ok(stream))) => return Ok(stream),
            Some(Ok(Err(e))) => last = Some(e),
            Some(Err(_)) => {}
            None => break,
        }
    }
    let Some(e) = last else {
        let detail = "the name has no address";
        return Err(Failure::unreachable(SshUnreachable::UnknownHost, detail));
    };
    let why = match e.kind() {
        ErrorKind::ConnectionRefused => SshUnreachable::Refused,
        ErrorKind::TimedOut => SshUnreachable::TimedOut,
        _ => SshUnreachable::Other,
    };
    Err(Failure::unreachable(why, e))
}

/// A connection that is still running, or how it ended.
pub(super) struct Line {
    pub(super) handle: Handle<Handler>,
    pub(super) lost: watch::Receiver<Option<String>>,
    /// The same socket once more, until the login is over: the server does not
    /// see the end of the connection as long as it is open.
    socket: Option<TcpStream>,
}

/// Returns when the server has closed the connection. russh does not read while
/// a question is open, and a server waits for the answer for two minutes or so.
async fn hung_up(socket: Option<&TcpStream>) {
    let Some(socket) = socket else {
        return std::future::pending().await;
    };
    while let Ok(ready) = socket.ready(Interest::READABLE).await {
        if ready.is_read_closed() {
            return;
        }
        // It has said something, which russh reads after the answer.
        sleep(Duration::from_secs(1)).await;
    }
}

/// Connects and checks the key of the host. Nothing secret has been sent then.
/// `limit` covers all of it.
pub(super) async fn connect(
    address: (&str, u16),
    keepalive: Option<Duration>,
    limit: Option<Duration>,
    host: Arc<dyn Host>,
) -> Result<Line, Failure> {
    let (sender, lost) = watch::channel(None);
    let handler = Handler { host, lost: sender };
    let opening = async {
        let stream = dial(address.0, address.1).await?;
        // A key goes out at once and does not wait for the next one.
        let _ = stream.set_nodelay(true);
        let twice = |stream: TcpStream| {
            let stream = stream.into_std()?;
            let twin = TcpStream::from_std(stream.try_clone()?)?;
            Ok((TcpStream::from_std(stream)?, twin))
        };
        let (stream, twin) =
            twice(stream).map_err(|e: Error| Failure::unreachable(SshUnreachable::Other, e))?;
        let config = Arc::new(client_config(keepalive));
        match client::connect_stream(config, stream, handler).await {
            Ok(handle) => Ok((handle, twin)),
            Err(e @ russh::Error::UnknownKey) => Err(Failure {
                end: SshEnd::HostKeyRefused,
                reason: format!("could not connect: {e}"),
            }),
            Err(e) => Err(Failure::unreachable(SshUnreachable::Other, e)),
        }
    };
    let opened = match limit {
        None => opening.await,
        Some(limit) => timeout(limit, opening).await.unwrap_or_else(|_| {
            let detail = "the host did not answer in time";
            Err(Failure::unreachable(SshUnreachable::TimedOut, detail))
        }),
    };
    let (handle, twin) = opened?;
    Ok(Line {
        handle,
        lost,
        socket: Some(twin),
    })
}

/// Proves who the user is. `answers` gets the number of a round of questions
/// and how many answers it needs.
pub(super) async fn authenticate(
    line: &mut Line,
    username: &str,
    auth: &SshAuth,
    host: &dyn Host,
    answers: impl AsyncFnMut(u64, usize) -> Result<Vec<String>, Failure>,
) -> Result<(), Failure> {
    let socket = line.socket.take();
    let handle = &mut line.handle;
    let authenticated = match auth {
        SshAuth::Password { password } => handle.authenticate_password(username, password).await,
        SshAuth::PrivateKey { pem, passphrase } => {
            let key = decode_secret_key(pem, passphrase.as_deref()).map_err(|e| Failure {
                reason: format!("could not read the private key: {e}"),
                end: SshEnd::BadKey {
                    encrypted: super::keys::is_encrypted(pem),
                    detail: e.to_string(),
                },
            })?;
            let hash = handle
                .best_supported_rsa_hash()
                .await
                .ok()
                .flatten()
                .flatten();
            let key = PrivateKeyWithHashAlg::new(Arc::new(key), hash);
            handle.authenticate_publickey(username, key).await
        }
    };
    match authenticated.map_err(Failure::broken)? {
        AuthResult::Success => Ok(()),
        // Not necessarily a no. A host with 2FA answers the password or the
        // key with "that was one factor, now do keyboard-interactive", which
        // is the same shape as a flat refusal apart from the method list --
        // and it is the same shape whether the first factor half-passed or
        // was never a factor the host wanted at all. Both continue here.
        AuthResult::Failure {
            remaining_methods, ..
        } if remaining_methods.contains(&MethodKind::KeyboardInteractive) => {
            keyboard_interactive(handle, username, host, socket.as_ref(), answers).await
        }
        AuthResult::Failure {
            remaining_methods, ..
        } => Err(Failure::rejected(&remaining_methods)),
    }
}

/// Runs the `keyboard-interactive` exchange to its end, asking the host each
/// question the server asks and feeding the answers back.
///
/// Nothing here is logged. The prompts are the server's text and safe, the
/// answers are one-time codes and passwords and are not, and the difference
/// is not worth trusting a log level with.
async fn keyboard_interactive(
    handle: &mut Handle<Handler>,
    username: &str,
    host: &dyn Host,
    socket: Option<&TcpStream>,
    mut answers: impl AsyncFnMut(u64, usize) -> Result<Vec<String>, Failure>,
) -> Result<(), Failure> {
    let mut reply = handle
        .authenticate_keyboard_interactive_start(username, None)
        .await
        .map_err(Failure::broken)?;

    // Servers may ask over and over -- password, then code, then a new
    // password because the old one expired. Each round gets its own id.
    let mut challenge_id = 0u64;
    loop {
        let (name, instructions, prompts) = match reply {
            KeyboardInteractiveAuthResponse::Success => return Ok(()),
            KeyboardInteractiveAuthResponse::Failure {
                remaining_methods, ..
            } => return Err(Failure::rejected(&remaining_methods)),
            KeyboardInteractiveAuthResponse::InfoRequest {
                name,
                instructions,
                prompts,
            } => (name, instructions, prompts),
        };

        challenge_id += 1;
        let asked: Vec<SshPrompt> = prompts
            .into_iter()
            .map(|p| SshPrompt {
                prompt: p.prompt,
                echo: p.echo,
            })
            .collect();
        let wanted = asked.len();
        host.on_keyboard_interactive(challenge_id, name, instructions, asked);

        let responses = if wanted == 0 {
            // RFC 4256 §3.3: a request with no prompts is the server talking,
            // not asking, and the client answers it at once rather than
            // waiting for a user who has nothing to type. The host still got
            // the event above, so it can show what was said.
            Vec::new()
        } else {
            // When the server has left, nobody needs the answer any more.
            let responses = tokio::select! {
                responses = answers(challenge_id, wanted) => responses?,
                () = hung_up(socket) => return Err(Failure::lost()),
            };
            if responses.len() != wanted {
                // Counts, never the responses themselves.
                let given = responses.len();
                let reason = format!("the host answered {given} of {wanted} prompts");
                return Err(Failure::canceled(reason));
            }
            responses
        };

        reply = handle
            .authenticate_keyboard_interactive_respond(responses)
            .await
            .map_err(Failure::broken)?;
    }
}

#[cfg(test)]
mod tests {
    use super::preferred_algorithms;

    /// Old and hardened servers may offer one of these and nothing else. The
    /// library's own list has lost some of them before.
    #[test]
    fn every_key_exchange_a_server_may_insist_on_is_offered() {
        let offered = preferred_algorithms().kex;
        let offered: Vec<&str> = offered.iter().map(AsRef::as_ref).collect();
        for name in [
            "mlkem768x25519-sha256",
            "curve25519-sha256",
            "curve25519-sha256@libssh.org",
            "ecdh-sha2-nistp256",
            "ecdh-sha2-nistp384",
            "ecdh-sha2-nistp521",
            "diffie-hellman-group-exchange-sha256",
            "diffie-hellman-group14-sha256",
            "diffie-hellman-group15-sha512",
            "diffie-hellman-group16-sha512",
            "diffie-hellman-group17-sha512",
            "diffie-hellman-group18-sha512",
        ] {
            assert!(
                offered.contains(&name),
                "{name} is not offered: {offered:?}"
            );
        }
    }
}
