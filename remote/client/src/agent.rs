// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

//! Session-bound hooks. Only event names cross the boundary, never prompt
//! bodies, tool arguments, answers, credentials or approval decisions.
use super::wire::Result;
use serde_json::{Value, json};

pub fn transition(key: &str) -> Result<(&'static str, &'static str, &'static str)> {
    match key {
        "user_prompt_submit" | "pre_invocation" | "question_answered" => {
            Ok(("working", "indeterminate", "Thinking..."))
        }
        "permission_request" => Ok(("needs_approval", "pause", "Approval requested")),
        "question" => Ok(("waiting_for_input", "pause", "Question")),
        "stop" => Ok(("done", "clear", "")),
        "error" => Ok(("error", "clear", "")),
        "interrupt" | "session_end" => Ok(("idle", "clear", "")),
        _ => Err("unknown agent event".into()),
    }
}

pub fn hooks(provider: &str) -> Result<Value> {
    let source = match provider {
        "claude" => include_str!("../adapters/claude.json"),
        "codex" => include_str!("../adapters/codex.json"),
        "agy" | "antigravity" => include_str!("../adapters/antigravity.json"),
        "gemini" => include_str!("../adapters/gemini.json"),
        _ => return Err("expected claude, codex, gemini or antigravity".into()),
    };
    let mut adapter: Value = serde_json::from_str(source).map_err(super::wire::error)?;
    let field = adapter["hook_field"]
        .as_str()
        .ok_or("missing hook field")?
        .to_owned();
    let events = adapter["hooks"].as_object_mut().ok_or("missing hook map")?;
    events.remove("Notification");
    for (name, groups) in events {
        let event = match name.as_str() {
            "UserPromptSubmit" | "BeforeAgent" => "user_prompt_submit",
            "PreInvocation" => "pre_invocation",
            "PermissionRequest" => "permission_request",
            "Elicitation" | "PreToolUse" => "question",
            "PostToolUse" => "question_answered",
            "Stop" | "AfterAgent" => "stop",
            "Interrupt" => "interrupt",
            "SessionEnd" => "session_end",
            _ => return Err(format!("unsupported hook {name}")),
        };
        let command = format!(
            r#"if [ -n "$TAKO_REMOTE_SESSION" ] && [ -x "$TAKO_REMOTE_CLI" ]; then "$TAKO_REMOTE_CLI" agent event {event} </dev/null >/dev/null 2>&1; fi; :"#
        );
        for group in groups.as_array_mut().ok_or("expected hook groups")? {
            if group["command"].is_string() {
                group["command"] = json!(command);
            } else {
                for hook in group["hooks"].as_array_mut().ok_or("expected hooks")? {
                    hook["command"] = json!(command);
                }
            }
        }
    }
    Ok(json!({(field):adapter["hooks"]}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_hooks_use_only_the_session_cli() {
        for id in ["codex", "claude", "gemini", "antigravity"] {
            let config = hooks(id).unwrap().to_string();
            assert!(config.contains("TAKO_REMOTE_CLI") && config.contains("agent event stop"));
            assert!(!config.contains("tako-hook") && !config.contains("takoctl"));
            assert!(!config.contains("/Users/") && !config.contains("TAKO_SOCKET"));
        }
        assert!(hooks("other").is_err());
        assert!(transition("permission_granted").is_err());
        assert_eq!(transition("question").unwrap().0, "waiting_for_input");
        assert_eq!(transition("question_answered").unwrap().1, "indeterminate");
    }
}
