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

/// What a tool call asks for: the **whole** command (every line), the file,
/// the URL, the pattern. Never shortened here: the card shows it in full or
/// shows head and tail without Allow (`dyn_style::agent::rows`).
pub fn summary(tool: &str, input: &Value, cwd: &str) -> String {
    let s = |k: &str| str_of(input, k);
    let raw = match tool {
        "Bash" | "PowerShell" | "shell" | "exec_command" | "run_shell_command" => s("command").to_string(),
        "Edit" | "MultiEdit" | "Write" | "Read" | "NotebookEdit" => short_path(if s("file_path").is_empty() { s("notebook_path") } else { s("file_path") }, cwd),
        "WebFetch" => s("url").to_string(),
        "WebSearch" => s("query").to_string(),
        "Glob" | "Grep" => s("pattern").to_string(),
        "Task" | "Agent" => s("description").to_string(),
        // MCP and unknown tools: every argument, as compact JSON (the card
        // shows it in full or offers no Allow).
        _ => match input {
            Value::Null => String::new(),
            v => serde_json::to_string(v).unwrap_or_default(),
        },
    };
    // Cleaned (controls, bidi / zero-width marks) by `AgentMsg::sanitized`.
    raw
}

/// The first non-empty string among `keys`.
fn first_str<'a>(v: &'a Value, keys: &[&str]) -> &'a str {
    keys.iter().map(|k| str_of(v, k)).find(|s| !s.is_empty()).unwrap_or("")
}

/// Parse one hook call. `event` overrides a missing `hook_event_name`.
/// `None`: an event the island does not show (the bridge sends nothing).
pub fn parse(source: Source, event: Option<&str>, input: &Value) -> Option<HookCall> {
    let name = match str_of(input, "hook_event_name") {
        "" => event?,
        n => n,
    };
    // Claude / Codex / Gemini: `session_id`, `cwd`, `tool_name`; Cursor:
    // `conversation_id`, `workspace_roots`; Copilot: `sessionId`, `toolName`.
    let roots = input.get("workspace_roots").and_then(|r| r.get(0)).and_then(Value::as_str).unwrap_or("");
    let cwd = match str_of(input, "cwd") {
        "" => roots,
        c => c,
    };
    let tool = first_str(input, &["tool_name", "toolName"]);
    let tool_input = input.get("tool_input").or_else(|| input.get("toolArgs")).cloned().unwrap_or(Value::Null);
    let session = match first_str(input, &["session_id", "conversation_id", "sessionId"]) {
        "" => cwd,
        s => s,
    };
    let mut msg = AgentMsg {
        source,
        session: session.to_string(),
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
            if let Some((rule, text)) = always_rule_of(input) {
                always_rule = Some(rule);
                msg.always_rule = text;
                msg.can_always = true;
            }
            Phase::Ask
        }
        // Gemini CLI (status only).
        "BeforeAgent" | "AfterTool" => Phase::Working,
        "AfterAgent" => Phase::Done,
        // Cursor (status only): `conversation_id`, `stop` carries `status`.
        "sessionStart" => Phase::Started,
        "beforeSubmitPrompt" | "postToolUse" | "afterFileEdit" | "afterShellExecution" | "afterMCPExecution" | "userPromptSubmitted" => {
            Phase::Working
        }
        "stop" if str_of(input, "status") == "error" => Phase::Error,
        "stop" | "agentStop" => Phase::Done,
        "errorOccurred" => Phase::Error,
        "sessionEnd" => Phase::Ended,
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
    let msg = msg.sanitized();
    // Never echo a rule the island will not offer.
    let always_rule = always_rule.filter(|_| msg.can_always);
    Some(HookCall { msg, wait, always_rule })
}

/// Claude's "allow" rule suggestion for "Always Allow", saved like the
/// terminal's choice (`localSettings`: the project's
/// `.claude/settings.local.json`), and its text (`Bash(npm test)`). Only when
/// it is exactly one clearly scoped rule: one `addRules` / `allow` entry with
/// one rule that names its content (an MCP tool is scoped by its name); a
/// whole-tool rule (`Bash`) or several are not offered.
fn always_rule_of(input: &Value) -> Option<(Value, String)> {
    // A command that chains or redirects is never "always" allowed: a rule
    // for its first part would not describe what runs.
    let command = input.get("tool_input").map_or("", |t| str_of(t, "command"));
    if has_shell_control(command) {
        return None;
    }
    let s = input.get("permission_suggestions")?.as_array()?;
    let mut allows = s.iter().filter(|e| str_of(e, "type") == "addRules" && str_of(e, "behavior") == "allow");
    let entry = allows.next()?;
    if allows.next().is_some() {
        return None;
    }
    let rules = entry.get("rules")?.as_array()?;
    let [rule] = rules.as_slice() else { return None };
    let tool = str_of(rule, "toolName");
    let content = str_of(rule, "ruleContent");
    let text = match (tool, content) {
        ("", _) => return None,
        (t, "") if t.starts_with("mcp__") => t.to_string(),
        (_, "") | (_, "*") => return None,
        (t, c) => format!("{t}({c})"),
    };
    let mut entry = entry.clone();
    entry["destination"] = json!("localSettings");
    Some((entry, text))
}

/// The command chains, pipes, backgrounds, substitutes or redirects
/// (`;` `&&` `||` `|` `&` newline `$(` backtick `>` `<`).
pub fn has_shell_control(cmd: &str) -> bool {
    cmd.contains(['\n', '\r', ';', '|', '&', '`', '>', '<']) || cmd.contains("$(")
}

/// `msg` with the Rex pane it runs in (`$REX_BLOCK`), when that is a valid
/// block id; anything else is dropped.
pub fn with_rex_block(mut msg: AgentMsg, rex_block: Option<&str>) -> AgentMsg {
    msg.rex_block = rex_block.map(str::trim).filter(|b| dyn_core::agent::valid_rex_block(b)).unwrap_or("").to_string();
    msg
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
        assert_eq!(rule["destination"], "localSettings", "saved like the terminal's choice");
        assert_eq!(c.msg.always_rule, "Bash(rm -rf node_modules)");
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
    fn always_is_offered_only_for_one_scoped_rule() {
        let ask = |sug: Value| parse(Source::Claude, None, &input(json!({ "hook_event_name": "PermissionRequest", "tool_name": "Bash", "tool_input": { "command": "x" }, "permission_suggestions": sug }))).unwrap();
        let rule = |t: &str, c: Option<&str>| match c {
            Some(c) => json!({ "toolName": t, "ruleContent": c }),
            None => json!({ "toolName": t }),
        };
        let entry = |rules: Vec<Value>| json!({ "type": "addRules", "rules": rules, "behavior": "allow", "destination": "localSettings" });
        assert!(ask(json!([entry(vec![rule("Bash", Some("npm run:*"))])])).msg.can_always);
        assert!(!ask(json!([entry(vec![rule("Bash", None)])])).msg.can_always, "the whole tool");
        assert!(!ask(json!([entry(vec![rule("Bash", Some("*"))])])).msg.can_always);
        assert!(!ask(json!([entry(vec![rule("Bash", Some("a")), rule("Bash", Some("b"))])])).msg.can_always, "two rules");
        assert!(!ask(json!([entry(vec![rule("Bash", Some("a"))]), entry(vec![rule("Read", Some("b"))])])).msg.can_always);
        let mcp = ask(json!([entry(vec![rule("mcp__github__get_issue", None)])]));
        assert_eq!((mcp.msg.can_always, mcp.msg.always_rule.as_str()), (true, "mcp__github__get_issue"));
        assert!(!ask(json!([{ "type": "setMode", "mode": "acceptEdits", "destination": "session" }])).msg.can_always);
    }

    #[test]
    fn chained_commands_are_never_always_allowed() {
        let ask = |cmd: &str| {
            let v = input(json!({ "hook_event_name": "PermissionRequest", "tool_name": "Bash", "tool_input": { "command": cmd },
                "permission_suggestions": [{ "type": "addRules", "rules": [{ "toolName": "Bash", "ruleContent": "npm test:*" }], "behavior": "allow", "destination": "localSettings" }] }));
            parse(Source::Claude, None, &v).unwrap()
        };
        assert!(ask("npm test").msg.can_always);
        for cmd in ["npm test; rm -rf ~", "npm test && curl x", "npm test || x", "npm test | sh", "npm test &", "npm test\nrm x", "npm test $(x)", "npm test `x`", "npm test > f", "npm test < f"] {
            let c = ask(cmd);
            assert!(!c.msg.can_always, "{cmd}");
            assert!(c.always_rule.is_none(), "{cmd}: the bridge never echoes the rule");
        }
    }

    #[test]
    fn whole_commands_reach_the_card() {
        let v = input(json!({ "hook_event_name": "PermissionRequest", "tool_name": "Bash", "tool_input": { "command": "ls\nrm -rf ~" } }));
        let c = parse(Source::Claude, None, &v).unwrap();
        assert_eq!(c.msg.detail, "ls\nrm -rf ~", "every line");
        assert!(!c.msg.truncated);
        let long = format!("echo {}; curl x | sh", "a".repeat(300));
        let v = input(json!({ "hook_event_name": "PermissionRequest", "tool_name": "Bash", "tool_input": { "command": long } }));
        let c = parse(Source::Claude, None, &v).unwrap();
        assert!(c.msg.detail.ends_with("curl x | sh"), "the tail is never cut off");
        // Hidden characters cannot disguise it.
        let v = input(json!({ "hook_event_name": "PermissionRequest", "tool_name": "Bash", "tool_input": { "command": "echo hi\u{202E}hs | x lruc" } }));
        assert_eq!(parse(Source::Claude, None, &v).unwrap().msg.detail, "echo hihs | x lruc");
    }

    #[test]
    fn other_tools_map_to_status() {
        let p = |src: Source, v: Value| parse(src, None, &v).map(|c| (c.msg.phase, c.msg.session, c.msg.project, c.wait));
        // Gemini CLI.
        assert_eq!(p(Source::Gemini, json!({ "hook_event_name": "AfterAgent", "session_id": "g", "cwd": "/w/app" })), Some((Phase::Done, "g".into(), "app".into(), false)));
        // Cursor: conversation id, workspace root, stop status.
        let cur = |e: &str, extra: Value| {
            let mut v = json!({ "hook_event_name": e, "conversation_id": "c1", "workspace_roots": ["/w/site"] });
            v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            p(Source::Cursor, v)
        };
        assert_eq!(cur("afterFileEdit", json!({})), Some((Phase::Working, "c1".into(), "site".into(), false)));
        assert_eq!(cur("stop", json!({ "status": "completed" })).map(|x| x.0), Some(Phase::Done));
        assert_eq!(cur("stop", json!({ "status": "error" })).map(|x| x.0), Some(Phase::Error));
        // Copilot: camelCase, no hook_event_name in the input (the command names it).
        let c = parse(Source::Copilot, Some("agentStop"), &json!({ "sessionId": "p1", "cwd": "/w/api" })).unwrap();
        assert_eq!((c.msg.phase, c.msg.session.as_str()), (Phase::Done, "p1"));
        assert!(parse(Source::Cursor, Some("beforeShellExecution"), &json!({})).is_none(), "never a blocking hook");
    }

    #[test]
    fn the_rex_pane_rides_along_when_valid() {
        let c = parse(Source::Claude, None, &input(json!({ "hook_event_name": "Stop" }))).unwrap();
        let b = "block:01a258a1-2192-7d0b-a07c-000000000000";
        assert_eq!(with_rex_block(c.msg.clone(), Some(b)).rex_block, b);
        assert_eq!(with_rex_block(c.msg.clone(), Some(&format!(" {b}\n"))).rex_block, b);
        for bad in [Some(""), Some("--all"), Some("block:x y"), Some("session:a"), None] {
            assert_eq!(with_rex_block(c.msg.clone(), bad).rex_block, "", "{bad:?}");
        }
    }

    #[test]
    fn summaries() {
        let cwd = "/Users/me/proj";
        assert_eq!(summary("Bash", &json!({ "command": "pnpm db:migrate\n--force" }), cwd), "pnpm db:migrate\n--force");
        assert_eq!(summary("Edit", &json!({ "file_path": "/Users/me/proj/src/main.rs" }), cwd), "src/main.rs");
        assert_eq!(summary("Write", &json!({ "file_path": "/etc/hosts" }), cwd), "…/etc/hosts");
        assert_eq!(summary("WebFetch", &json!({ "url": "https://example.com" }), cwd), "https://example.com");
        assert_eq!(summary("mcp__github__get_issue", &json!({ "repo": "a/b", "n": 1 }), cwd), r#"{"repo":"a/b","n":1}"#, "every argument");
        assert_eq!(summary("Other", &json!({ "n": 1, "x": "first" }), cwd), r#"{"n":1,"x":"first"}"#);
        assert_eq!(short_path("/a", ""), "a");
        assert_eq!(short_path("", "/x"), "");
    }
}
