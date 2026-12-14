// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

#[test]
fn later_arrivals_do_not_block_confirmed_closure() {
    use super::runtime::confirm_exit;
    use std::io::Write;
    use std::os::unix::net::UnixStream;
    let (mut client, original) = UnixStream::pair().unwrap();
    let (mut other, mut replacement) = UnixStream::pair().unwrap();
    drop(original);
    replacement.write_all(b"live").unwrap();
    assert!(confirm_exit(&mut client).is_ok());
    assert!(confirm_exit(&mut other).is_err());
}

#[test]
fn attach_and_status_updates_share_a_gate_only_within_a_session() {
    let attach = super::signals::gate("a");
    let _guard = attach.lock().unwrap();
    assert!(super::signals::gate("a").try_lock().is_err());
    assert!(super::signals::gate("b").try_lock().is_ok());
}

#[test]
fn only_supported_status_and_progress_are_mirrored() {
    assert_eq!(
        super::signals::labels(b"tako=remote status=working progress=42"),
        serde_json::json!({"status":"working","progress":"42"})
    );
    assert_eq!(
        super::signals::labels(b"status=unknown progress=255 target=active"),
        serde_json::json!({})
    );
}
