//! Claude's other tools, used directly (D81, human 2026-12-03: "the claude it uses already has access to a lot of MCPs, which I
//! would like to use directly by command instead of routing through T3"). The servers named in `assistant.outside_mcp` are
//! copied from the account's Claude config into her session's tool list; **reads run at once and anything that changes
//! something waits for the person's yes**, the same floor as a preview. The gate is Claude's own `PreToolUse` hook
//! (`katniss outside-gate`): it asks `outside_gate`, which allows a read, and for the rest puts a [`Kind::Gate`] item on the
//! floor, says what it would do, and waits for the person's yes or no (never for the model's).
//!
//! What is *not* kept from the preview path: the results of these tools reach her unredacted (they don't pass the MCP
//! server that redacts), which is why the list is the person's choice and empty by default. Each listed server's tools
//! enter her prompt on a new session (figma, jira, dokploy and webflow together were 329 000 tokens), so list the few used.

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use serde_json::{json, Map, Value};

use super::floor::{self, Kind};
use crate::state::Daemon;

/// How long a change waits for the person's yes before it is refused (under the 90 s her stream waits for any line).
const GATE_WAIT: Duration = Duration::from_secs(75);

static NEXT: AtomicU64 = AtomicU64::new(1);
static GATES: LazyLock<Mutex<HashMap<u64, Sender<bool>>>> = LazyLock::new(Default::default);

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

/// The servers of the setting that the account's Claude config knows, as `{name: definition}` (never Katniss's own).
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
    for w in want {
        if let Some(def) = all["mcpServers"].get(w) {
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

/// The hook's question (`outside_gate`): `{tool, input}` in, `{decision: allow|deny, reason}` out. A read is allowed at
/// once. A change puts an item on the floor, says it, and waits for the yes.
pub fn gate(d: &Arc<Daemon>, p: &Map<String, Value>) -> Result<Value, String> {
    let tool = p
        .get("tool")
        .and_then(Value::as_str)
        .ok_or("\"tool\" is required")?;
    if is_read(tool) {
        return Ok(json!({"decision": "allow", "reason": "a read"}));
    }
    let input = p.get("input").cloned().unwrap_or(Value::Null);
    let digest = super::engine::redacted(&input.to_string())
        .chars()
        .take(160)
        .collect::<String>();
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let (tx, rx) = channel();
    lock(&GATES).insert(id, tx);
    let stream = super::director::running_stream();
    let words = words_of(tool);
    let ask = format!("Okay to {words}?");
    let item = floor::put(
        stream,
        Kind::Gate { gate: id },
        &super::tasks::capital(&words),
        &ask,
    );
    crate::trace::ev(
        "outside",
        "gate_asked",
        json!({"tool": tool, "digest": digest}),
    );
    super::engine::say_news(d, &ask, stream, Some(item));
    super::engine::attention_changed();
    let said = rx.recv_timeout(GATE_WAIT);
    lock(&GATES).remove(&id);
    floor::remove(item);
    super::engine::attention_changed();
    Ok(match said {
        Ok(true) => json!({"decision": "allow", "reason": "the person said yes"}),
        Ok(false) => {
            json!({"decision": "deny", "reason": "the person said no: do not do it, and say that you didn't"})
        }
        Err(_) => {
            json!({"decision": "deny", "reason": "the person did not answer in time: nothing was done; say so and offer to ask again"})
        }
    })
}

/// The person's yes or no to a waiting change (the floor's answer).
pub fn answer(gate: u64, yes: bool) -> bool {
    lock(&GATES)
        .get(&gate)
        .is_some_and(|tx| tx.send(yes).is_ok())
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
        assert!(servers(&dir, "").is_empty());
        let st = settings(Path::new("/bin/katniss"), &["figma".into(), "jira".into()]);
        assert_eq!(
            st["hooks"]["PreToolUse"][0]["matcher"],
            "mcp__(figma|jira)__.*"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_waiting_change_is_answered_once() {
        let (tx, rx) = channel();
        lock(&GATES).insert(9_001, tx);
        assert!(answer(9_001, true));
        assert!(rx.recv().unwrap());
        lock(&GATES).remove(&9_001);
        assert!(!answer(9_001, true), "nobody waits any more");
    }
}
