//! Claude's other tools, used directly (D81, human 2026-12-03: "the claude it uses already has access to a lot of MCPs, which I
//! would like to use directly by command instead of routing through T3"). The servers named in `assistant.outside_mcp` are
//! copied from the account's Claude config into her session's tool list; **reads run at once and anything that changes
//! something waits for the person's yes**, the same preview as any other change. The gate is Claude's own `PreToolUse` hook
//! (`katniss outside-gate`): it asks `outside_gate`, which allows a read; a change is refused *for now* and put in front of the
//! person as a held preview (`outside_grant`), which she asks about like any preview. Their yes (her `answer_preview`, D57) runs
//! the grant, she is told to call the tool again, and the retry passes the hook once. Her turn never blocks on the person.
//!
//! What is *not* kept from the preview path: the results of these tools reach her unredacted (they don't pass the MCP
//! server that redacts), which is why the list is the person's choice and empty by default. Each listed server's tools
//! are found by search, not loaded (measured 2026-12-03 with her own flags: all nine servers add about 5 000 tokens to a
//! new session, a few cents).

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use katniss_core::capabilities::Target;
use serde_json::{json, Map, Value};

use crate::state::Daemon;

/// How long the person's yes lets the same call through (once).
const GRANT_FOR: Duration = Duration::from_secs(600);

/// What the person said yes to: a tool and its exact input, once.
static GRANTS: Mutex<Vec<(String, Instant)>> = Mutex::new(Vec::new());

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The first words of a tool's name that say it only looks: `jira_get_issue`, `slack_read_channel`, `whoami`.
const READ_VERBS: &[&str] = &[
    "get",
    "list",
    "search",
    "read",
    "find",
    "fetch",
    "query",
    "describe",
    "show",
    "view",
    "check",
    "whoami",
    "status",
    "count",
    "lookup",
    "info",
    "my",
    "myself",
    "one",
    "all",
    "templates",
    "validate",
    "preview",
    "analyze",
];

/// `mcp__figma__get_design_context` is `("figma", "get_design_context")`.
pub fn split_tool(name: &str) -> (String, String) {
    let rest = name.strip_prefix("mcp__").unwrap_or(name);
    match rest.split_once("__") {
        Some((s, t)) => (s.to_string(), t.to_string()),
        None => (String::new(), rest.to_string()),
    }
}

/// Words that make a tool a change wherever they stand in its name.
const WRITE_WORDS: &[&str] = &[
    "create",
    "delete",
    "update",
    "send",
    "post",
    "remove",
    "add",
    "move",
    "assign",
    "transition",
    "deploy",
    "redeploy",
    "start",
    "stop",
    "restart",
    "kill",
    "clear",
    "drop",
    "reload",
    "save",
    "set",
    "link",
    "import",
    "upload",
    "rename",
    "edit",
    "trash",
    "archive",
    "cancel",
    "approve",
    "respond",
    "reply",
    "forward",
    "share",
    "apply",
    "run",
    "execute",
    "connect",
    "disconnect",
    "release",
    "mark",
    "toggle",
    "refresh",
    "unmark",
    "label",
    "unlabel",
    "copy",
    "insert",
    "append",
    "complete",
    "reopen",
    "resolve",
    "publish",
    "write",
    "generate",
    "use",
    "build",
    "install",
    "setup",
    "dispatch",
    "schedule",
    "invite",
    "leave",
    "join",
    "kick",
    "ban",
    "pin",
    "unpin",
    "react",
    "draft",
    "compose",
    "certify",
    "uncertify",
    "enable",
    "disable",
];

/// Whether the tool only reads: no word of its name is a change, and a read verb is among its first two words
/// (`jira_get_issue`, `slack_read_channel`, Dokploy's `application-readLogs`). Anything else is a change, or unknown, and asks.
pub fn is_read(tool: &str) -> bool {
    let (_, t) = split_tool(tool);
    let mut words: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut prev_lower = false;
    for c in t.chars() {
        if (!c.is_alphanumeric() || (c.is_uppercase() && prev_lower)) && !cur.is_empty() {
            words.push(std::mem::take(&mut cur).to_lowercase());
        }
        if c.is_alphanumeric() {
            cur.push(c);
        }
        prev_lower = c.is_lowercase();
    }
    if !cur.is_empty() {
        words.push(cur.to_lowercase());
    }
    !words.iter().any(|w| WRITE_WORDS.contains(&w.as_str()))
        && words
            .iter()
            .take(2)
            .any(|w| READ_VERBS.contains(&w.as_str()))
}

/// The servers of the setting that the account's Claude config knows, as `{name: definition}` (never Katniss's own). `all`
/// (or `*`) is every server the config has; a server that can't start only shows as failed.
pub fn servers(config_dir: &Path, list: &str) -> Map<String, Value> {
    let want: Vec<&str> = list
        .split([',', '\n'])
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "katniss")
        .collect();
    let mut out = Map::new();
    if want.is_empty() {
        return out;
    }
    let text = std::fs::read_to_string(config_dir.join(".claude.json")).unwrap_or_default();
    let all: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    let Some(known) = all["mcpServers"].as_object() else {
        return out;
    };
    if want
        .iter()
        .any(|w| w.eq_ignore_ascii_case("all") || *w == "*")
    {
        for (k, v) in known {
            if k != "katniss" {
                out.insert(k.clone(), v.clone());
            }
        }
        return out;
    }
    for w in want {
        if let Some(def) = known.get(w) {
            out.insert(w.to_string(), def.clone());
        }
    }
    out
}

/// Claude's settings for her session: the gate on every tool of the listed servers.
pub fn settings(katniss_bin: &Path, names: &[String]) -> Value {
    let matcher = format!("mcp__({})__.*", names.join("|"));
    json!({"hooks": {"PreToolUse": [{
        "matcher": matcher,
        "hooks": [{"type": "command", "command": format!("{} outside-gate", katniss_bin.display()), "timeout": 85}]
    }]}})
}

/// A change in words for the person: "Create new file in figma".
fn words_of(tool: &str) -> String {
    let (server, t) = split_tool(tool);
    let t = t.replace(['_', '-'], " ");
    if server.is_empty() {
        t
    } else {
        format!("{t} in {server}")
    }
}

/// Keys sorted, so the same call is the same text however the input was ordered.
fn canonical(v: &Value) -> String {
    match v {
        Value::Object(m) => {
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort();
            let parts: Vec<String> = keys
                .into_iter()
                .map(|k| format!("{}:{}", Value::String(k.clone()), canonical(&m[k])))
                .collect();
            format!("{{{}}}", parts.join(","))
        }
        Value::Array(a) => format!(
            "[{}]",
            a.iter().map(canonical).collect::<Vec<_>>().join(",")
        ),
        other => other.to_string(),
    }
}

fn key_of(tool: &str, input: &Value) -> String {
    format!("{tool} {}", canonical(input))
}

/// The hook's question (`outside_gate`): `{tool, input}` in, `{decision: allow|deny, reason}` out. A read is allowed at
/// once, and so is a call the person said yes to. Any other change is held as a preview for their yes and refused for now,
/// with the way on told to her.
pub fn gate(d: &Arc<Daemon>, p: &Map<String, Value>) -> Result<Value, String> {
    let tool = p
        .get("tool")
        .and_then(Value::as_str)
        .ok_or("\"tool\" is required")?;
    if is_read(tool) {
        return Ok(json!({"decision": "allow", "reason": "a read"}));
    }
    let input = p.get("input").cloned().unwrap_or(Value::Null);
    let key = key_of(tool, &input);
    {
        let mut g = lock(&GRANTS);
        g.retain(|(_, at)| at.elapsed() < GRANT_FOR);
        if let Some(i) = g.iter().position(|(k, _)| *k == key) {
            g.remove(i);
            return Ok(
                json!({"decision": "allow", "reason": "the person said yes to exactly this"}),
            );
        }
    }
    let conv = super::director::running_stream().unwrap_or(0);
    let words = words_of(tool);
    let question = format!("Okay to {words}?");
    let mut params = Map::new();
    params.insert("tool".into(), json!(tool));
    params.insert("input".into(), input);
    let held = super::hold(
        conv,
        Target::Katniss,
        "outside_grant",
        params.clone(),
        question.clone(),
    );
    if let Some(id) = held["held"].as_u64() {
        super::engine::held(d, conv, id, &question, "outside_grant", &params);
    }
    super::engine::attention_changed();
    crate::trace::ev("outside", "gate_held", json!({"tool": tool}));
    Ok(json!({"decision": "deny", "reason": format!(
        "This changes something ({words}) and needs the person's yes. It is now in front of them as a preview. Say in one short \
    sentence what you would do and stop. If they say yes you will be told; then call this tool again with exactly the same arguments."
    )}))
}

/// The person's yes to a held change (the preview's run): the same call passes the gate once.
pub fn grant(p: &Map<String, Value>) -> Result<Value, String> {
    let tool = p
        .get("tool")
        .and_then(Value::as_str)
        .ok_or("\"tool\" is required")?;
    let input = p.get("input").cloned().unwrap_or(Value::Null);
    lock(&GRANTS).push((key_of(tool, &input), Instant::now()));
    Ok(json!({"said": format!("Approved: call {tool} again now, with the same arguments.")}))
}

/// What the system prompt says when outside tools are on.
pub const NOTE: &str = "\n\nOther tools from the person's connected services may be listed beside yours. Reading with them is free. Anything that \
changes something there waits for the person's yes, which only they give; if it is refused or no yes comes, say plainly that nothing was done.\n";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_read_runs_and_a_change_asks() {
        for t in [
            "mcp__figma__whoami",
            "mcp__figma__get_design_context",
            "mcp__jira__jira_get_issue",
            "mcp__jira__jira_list_sprints",
            "mcp__jira__jira_my_issues",
            "mcp__claude_ai_Slack__slack_read_channel",
            "mcp__claude_ai_Gmail__search_threads",
            "mcp__sentry__search_events",
            "mcp__dokploy-mcp__application-readLogs",
        ] {
            assert!(is_read(t), "{t}");
        }
        for t in [
            "mcp__figma__create_new_file",
            "mcp__jira__jira_create_issue",
            "mcp__jira__jira_transition",
            "mcp__jira__jira_delete_issue",
            "mcp__claude_ai_Slack__slack_send_message",
            "mcp__dokploy-mcp__application-deploy",
            "mcp__webflow__data_pages_tool",
            "mcp__figma__get_or_create_thing",
            "mcp__claude_ai_Gmail__trash_thread",
            "mcp__figma__use_figma",
        ] {
            assert!(!is_read(t), "{t}");
        }
    }

    #[test]
    fn the_listed_servers_come_from_the_accounts_config_and_never_include_her_own() {
        let dir = std::env::temp_dir().join(format!("katniss-outside-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join(".claude.json"),
            r#"{"mcpServers":{"figma":{"type":"http","url":"https://x"},"katniss":{"command":"k"},"jira":{"command":"j"}}}"#,
        )
        .unwrap();
        let s = servers(&dir, "figma, katniss, nothing");
        assert_eq!(s.keys().collect::<Vec<_>>(), vec!["figma"]);
        let mut every: Vec<String> = servers(&dir, "all").keys().cloned().collect();
        every.sort();
        assert_eq!(every, vec!["figma", "jira"], "all: everything but her own");
        assert!(servers(&dir, "").is_empty());
        let st = settings(Path::new("/bin/katniss"), &["figma".into(), "jira".into()]);
        assert_eq!(
            st["hooks"]["PreToolUse"][0]["matcher"],
            "mcp__(figma|jira)__.*"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_yes_lets_the_same_call_through_once() {
        let a = json!({"name": "Roadmap", "page": 1});
        let b = json!({"page": 1, "name": "Roadmap"});
        assert_eq!(
            key_of("mcp__figma__create_new_file", &a),
            key_of("mcp__figma__create_new_file", &b)
        );
        assert_ne!(
            key_of("mcp__figma__create_new_file", &a),
            key_of("mcp__figma__create_new_file", &json!({"name": "Other"}))
        );
        let mut p = Map::new();
        p.insert("tool".into(), json!("mcp__figma__use_figma"));
        p.insert("input".into(), json!({"x": 1}));
        grant(&p).unwrap();
        let k = key_of("mcp__figma__use_figma", &json!({"x": 1}));
        assert!(lock(&GRANTS).iter().any(|(g, _)| *g == k));
    }
}
