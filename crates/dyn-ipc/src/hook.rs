//! Claude Code / Codex hook input → [`AgentMsg`], and the JSON a
//! `PermissionRequest` hook prints for a decision.
//!
//! Hook schema checked against the Claude Code hooks reference
//! (code.claude.com/docs/en/hooks, 2026-12-10) and Codex
//! `codex-rs/hooks` (same event names and stdin fields; `PermissionRequest`
//! input has no `permission_suggestions`):
//! - stdin: `session_id`, `cwd`, `hook_event_name`, `tool_name`, `tool_input`,
//!   `permission_suggestions` (Claude), `notification_type` / `message`
//!   (Notification).
//! - `PermissionRequest` output:
//!   `{"hookSpecificOutput":{"hookEventName":"PermissionRequest","decision":{"behavior":"allow"|"deny",…}}}`;
//!   exit 0 with nothing on stdout = no decision (the terminal prompt shows).

use dyn_core::agent::{clean, AgentMsg, Decision, Phase, Source, TEXT_MAX};
use serde_json::{json, Value};

/// Tools whose request needs an answer the island cannot give (their
/// `updatedInput` carries the user's reply): shown as "waiting", never answered.
pub const ANSWER_IN_TERMINAL: [&str; 2] = ["AskUserQuestion", "ExitPlanMode"];

/// What the bridge does with one hook call.
#[derive(Clone, Debug, PartialEq)]
pub struct HookCall {
    pub msg: AgentMsg,
    /// Wait for the island's decision (a `PermissionRequest` it can answer).
    pub wait: bool,
    /// Claude's suggested "always allow" rule, echoed for [`Decision::AllowAlways`].
    pub always_rule: Option<Value>,
}

fn str_of<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

/// Last component of a path ("/a/b/proj" → "proj").
fn base_name(p: &str) -> &str {
    p.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or("")
}

/// A file path as the card shows it: relative to the project when inside it,
/// else its last two parts.
pub fn short_path(path: &str, cwd: &str) -> String {
    let cwd = cwd.trim_end_matches(['/', '\\']);
    if !cwd.is_empty() {
        if let Some(rest) = path.strip_prefix(cwd) {
            if let Some(rest) = rest.strip_prefix(['/', '\\']) {
                if !rest.is_empty() {
                    return rest.to_string();
                }
            }
        }
    }
    let parts: Vec<&str> = path.split(['/', '\\']).filter(|s| !s.is_empty()).collect();
    match parts.len() {
        0 => String::new(),
        1 => parts[0].to_string(),
        n => format!("…/{}/{}", parts[n - 2], parts[n - 1]),
    }
}

/// One-line summary of a tool call: the command, the file, the URL, the pattern.
pub fn summary(tool: &str, input: &Value, cwd: &str) -> String {
    let s = |k: &str| str_of(input, k);
    let raw = match tool {
        "Bash" | "PowerShell" | "shell" | "exec_command" => s("command").to_string(),
        "Edit" | "MultiEdit" | "Write" | "Read" | "NotebookEdit" => short_path(if s("file_path").is_empty() { s("notebook_path") } else { s("file_path") }, cwd),
        "WebFetch" => s("url").to_string(),
        "WebSearch" => s("query").to_string(),
        "Glob" | "Grep" => s("pattern").to_string(),
        "Task" | "Agent" => s("description").to_string(),
        t if t.starts_with("mcp__") => t.trim_start_matches("mcp__").replace("__", " · "),
        _ => {
            // First short string value of the input, if any.
            input.as_object().and_then(|o| o.values().find_map(|v| v.as_str().filter(|s| !s.is_empty()))).unwrap_or("").to_string()
        }
    };
    // Commands: the first line carries it.
    let first = raw.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
    let more = raw.lines().filter(|l| !l.trim().is_empty()).count() > 1;
    let line = if more { format!("{first} …") } else { first.to_string() };
    clean(&line, TEXT_MAX)
}

/// Parse one hook call. `event` overrides a missing `hook_event_name`.
/// `None`: an event the island does not show (the bridge sends nothing).
pub fn parse(source: Source, event: Option<&str>, input: &Value) -> Option<HookCall> {
    let name = match str_of(input, "hook_event_name") {
        "" => event?,
        n => n,
    };
    let cwd = str_of(input, "cwd");
    let tool = str_of(input, "tool_name");
    let tool_input = input.get("tool_input").cloned().unwrap_or(Value::Null);
    let mut msg = AgentMsg {
        source,
        session: str_of(input, "session_id").to_string(),
        project: base_name(cwd).to_string(),
        tool: tool.to_string(),
        detail: if tool.is_empty() { String::new() } else { summary(tool, &tool_input, cwd) },
        ..Default::default()
    };
    let mut wait = false;
    let mut always_rule = None;
    msg.phase = match name {
        "SessionStart" => Phase::Started,
        "UserPromptSubmit" | "PreToolUse" | "PostToolUse" | "PostToolUseFailure" | "SubagentStart" | "SubagentStop" | "PreCompact"
        | "PostCompact" => Phase::Working,
        "PermissionRequest" if ANSWER_IN_TERMINAL.contains(&tool) => Phase::Waiting,
        "PermissionRequest" => {
            wait = true;
            always_rule = always_rule_of(input);
            msg.can_always = always_rule.is_some();
            Phase::Ask
        }
        "Notification" => {
            let kind = str_of(input, "notification_type");
            match kind {
                "permission_prompt" | "idle_prompt" | "agent_needs_input" | "elicitation_dialog" | "elicitation_url_dialog" => {
                    msg.detail = clean(str_of(input, "message"), TEXT_MAX);
                    Phase::Waiting
                }
                // Older builds send no type: the message says it.
                "" if !str_of(input, "message").is_empty() => {
                    msg.detail = clean(str_of(input, "message"), TEXT_MAX);
                    Phase::Waiting
                }
                _ => return None,
            }
        }
        "Stop" => Phase::Done,
        "StopFailure" => {
            msg.detail = clean(str_of(input, "error_type"), TEXT_MAX);
            Phase::Error
        }
        "SessionEnd" => Phase::Ended,
        _ => return None,
    };
    Some(HookCall { msg: msg.sanitized(), wait, always_rule })
}

/// Claude's first "allow" rule suggestion, kept for the session only.
fn always_rule_of(input: &Value) -> Option<Value> {
    let s = input.get("permission_suggestions")?.as_array()?;
    let rule = s.iter().find(|e| str_of(e, "type") == "addRules" && str_of(e, "behavior") == "allow")?;
    let mut rule = rule.clone();
    // In memory only: never write the user's settings from the island.
    rule["destination"] = json!("session");
    Some(rule)
}

/// What the hook prints for `decision` (`None`: print nothing — no decision).
pub fn decision_output(d: Decision, always_rule: Option<&Value>) -> Option<String> {
    let decision = match d {
        Decision::Pass => return None,
        Decision::Allow => json!({ "behavior": "allow" }),
        Decision::AllowAlways => match always_rule {
            Some(rule) => json!({ "behavior": "allow", "updatedPermissions": [rule] }),
            None => json!({ "behavior": "allow" }),
        },
        Decision::Deny => json!({ "behavior": "deny", "message": "Denied from 22nd Dynamic." }),
    };
    Some(json!({ "hookSpecificOutput": { "hookEventName": "PermissionRequest", "decision": decision } }).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(v: Value) -> Value {
        let mut base = json!({ "session_id": "abc", "cwd": "/Users/me/proj", "transcript_path": "/x.jsonl" });
        base.as_object_mut().unwrap().extend(v.as_object().unwrap().clone());
        base
    }

    #[test]
    fn permission_request_from_the_docs_example() {
        let v = input(json!({
            "hook_event_name": "PermissionRequest",
            "permission_mode": "default",
            "tool_name": "Bash",
            "tool_input": { "command": "rm -rf node_modules", "description": "Remove node_modules directory" },
            "permission_suggestions": [
                { "type": "addRules", "rules": [{ "toolName": "Bash", "ruleContent": "rm -rf node_modules" }], "behavior": "allow", "destination": "localSettings" }
            ]
        }));
        let c = parse(Source::Claude, None, &v).unwrap();
        assert!(c.wait && c.msg.can_always);
        assert_eq!((c.msg.phase, c.msg.tool.as_str(), c.msg.detail.as_str()), (Phase::Ask, "Bash", "rm -rf node_modules"));
        assert_eq!((c.msg.session.as_str(), c.msg.project.as_str()), ("abc", "proj"));
        let rule = c.always_rule.clone().unwrap();
        assert_eq!(rule["destination"], "session", "never persisted from the island");
        let out: Value = serde_json::from_str(&decision_output(Decision::AllowAlways, c.always_rule.as_ref()).unwrap()).unwrap();
        assert_eq!(out["hookSpecificOutput"]["hookEventName"], "PermissionRequest");
        assert_eq!(out["hookSpecificOutput"]["decision"]["behavior"], "allow");
        assert_eq!(out["hookSpecificOutput"]["decision"]["updatedPermissions"][0]["rules"][0]["ruleContent"], "rm -rf node_modules");
    }

    #[test]
    fn decisions_print_the_documented_shape() {
        let allow: Value = serde_json::from_str(&decision_output(Decision::Allow, None).unwrap()).unwrap();
        assert_eq!(allow, json!({ "hookSpecificOutput": { "hookEventName": "PermissionRequest", "decision": { "behavior": "allow" } } }));
        let deny: Value = serde_json::from_str(&decision_output(Decision::Deny, None).unwrap()).unwrap();
        assert_eq!(deny["hookSpecificOutput"]["decision"]["behavior"], "deny");
        assert!(deny["hookSpecificOutput"]["decision"]["message"].is_string());
        assert_eq!(decision_output(Decision::Pass, None), None, "no decision: print nothing");
        // "Always" without a suggestion is a plain allow.
        let a: Value = serde_json::from_str(&decision_output(Decision::AllowAlways, None).unwrap()).unwrap();
        assert_eq!(a, allow);
    }

    #[test]
    fn question_tools_are_never_answered() {
        for t in ANSWER_IN_TERMINAL {
            let v = input(json!({ "hook_event_name": "PermissionRequest", "tool_name": t, "tool_input": {} }));
            let c = parse(Source::Claude, None, &v).unwrap();
            assert!(!c.wait);
            assert_eq!(c.msg.phase, Phase::Waiting);
        }
    }

    #[test]
    fn events_map_to_phases() {
        let p = |e: &str, extra: Value| {
            let mut v = input(extra);
            v["hook_event_name"] = json!(e);
            parse(Source::Claude, None, &v).map(|c| c.msg.phase)
        };
        assert_eq!(p("SessionStart", json!({ "source": "startup" })), Some(Phase::Started));
        assert_eq!(p("UserPromptSubmit", json!({ "prompt": "hi" })), Some(Phase::Working));
        assert_eq!(p("PreToolUse", json!({ "tool_name": "Read", "tool_input": { "file_path": "/Users/me/proj/src/a.rs" } })), Some(Phase::Working));
        assert_eq!(p("PostToolUse", json!({})), Some(Phase::Working));
        assert_eq!(p("Notification", json!({ "notification_type": "idle_prompt", "message": "Claude is waiting for your input" })), Some(Phase::Waiting));
        assert_eq!(p("Notification", json!({ "notification_type": "auth_success" })), None);
        assert_eq!(p("Stop", json!({})), Some(Phase::Done));
        assert_eq!(p("StopFailure", json!({ "error_type": "rate_limit" })), Some(Phase::Error));
        assert_eq!(p("SessionEnd", json!({ "reason": "other" })), Some(Phase::Ended));
        assert_eq!(p("FileChanged", json!({})), None);
        // The event name may come from the command line instead.
        assert_eq!(parse(Source::Codex, Some("Stop"), &json!({ "session_id": "x" })).map(|c| c.msg.phase), Some(Phase::Done));
        assert_eq!(parse(Source::Codex, None, &json!({ "session_id": "x" })), None);
    }

    #[test]
    fn summaries() {
        let cwd = "/Users/me/proj";
        assert_eq!(summary("Bash", &json!({ "command": "pnpm db:migrate\n--force" }), cwd), "pnpm db:migrate …");
        assert_eq!(summary("Edit", &json!({ "file_path": "/Users/me/proj/src/main.rs" }), cwd), "src/main.rs");
        assert_eq!(summary("Write", &json!({ "file_path": "/etc/hosts" }), cwd), "…/etc/hosts");
        assert_eq!(summary("WebFetch", &json!({ "url": "https://example.com" }), cwd), "https://example.com");
        assert_eq!(summary("mcp__github__get_issue", &json!({}), cwd), "github · get_issue");
        assert_eq!(summary("Other", &json!({ "n": 1, "x": "first" }), cwd), "first");
        assert_eq!(summary("Bash", &json!({ "command": "a".repeat(400) }), cwd).chars().count(), TEXT_MAX);
        assert_eq!(short_path("/a", ""), "a");
        assert_eq!(short_path("", "/x"), "");
    }
}
