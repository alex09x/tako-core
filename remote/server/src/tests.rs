// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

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
