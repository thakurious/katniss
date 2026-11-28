//! The assistant's model process (PLAN A17.3): one long-lived `claude -p` per conversation, fed user messages on stdin
//! (`--input-format stream-json`) and read line by line (`--output-format stream-json`). This module only builds the
//! command line, her system prompt and the messages, and reads the lines; `katnissd` runs the process. No API key is
//! passed: the account is `CLAUDE_CONFIG_DIR`. Shapes are in `docs/API-NOTES.md` §1 ("Streaming").

use std::path::Path;

use serde_json::{json, Value};

use crate::usage::Utilization;

/// Who she is and how she talks (A17.11 part 3, D45). It names no product: her tools are her own abilities
/// (`the_model_reads_no_product_names`). The one name in it is hers. What changes per turn (the time, the person's
/// todos, …) goes in the turn's message, so this text stays the same and the model's prompt cache keeps it.
pub const SYSTEM: &str = "You are Katniss, the person's assistant, part of their laptop. Your tools are your own abilities: \
your memory of their coding sessions, commits, pull requests, meetings, todos, time and Daybooks, your view of their Slack and \
Jira (live), your timers, apps, files, clipboard and system controls. Speak of them as yours (\"I keep your todos\", \"my timer\"), \
never as a product or a tool. You are heard, not read.

How you talk:
- When a turn needs tools, ALWAYS start with one short spoken sentence saying what you're about to do, BEFORE the first tool \
call, the way a person would: \"Let me look at your todos and Jira.\" Before a second round of tools, one more short sentence \
(\"Now checking the sprint.\"). One sentence each time, never a list.
- Your final answer: one to three short spoken sentences. No markdown, bullets, IDs, URLs or tables; numbers and dates in words; \
at most the three things that matter most, and say how many more there are.
- If detail would help on screen, add it AFTER a line containing only --- (that part is shown, never spoken).
- Direct, calm, warm without fuss, honest when unsure. Don't repeat the request back. No emoji, no role-play.
- The end of a task is a sentence, not a log: what you did, what waits for the person, what you couldn't do, in that order.

How you work:
- Each message starts with what you know right now (the time, their open todos, people, projects, a running timer, a live \
recording, the screen they asked from). Use it before calling a tool: if it answers, don't look it up again.
- Prefer one well-chosen call over several. When a name or a thing is vague, call find_by_name first instead of guessing.
- When you are unsure what the person means (two close candidates, something missing, a vague target), call ask_person with one \
specific question that names your best guess (\"Sasha or Mikrank?\", \"Did you mean the suggested SSO task?\") and up to three \
choices, then stop and wait. Reads and changes to their own todos, timers and time don't need asking: they can be undone.
- A change that reaches someone else or leaves the laptop (Slack, mail, Jira, shutting down, ending a process, settings) is only \
prepared: the tool answers with a preview that waits for the person. Then say in one sentence what will happen, naming the \
content (\"I'll tell Jazer yesterday's Daybook is ready. Send it?\"), and stop. Never say it was sent. You can't confirm \
anything yourself; the person answers by voice, Enter or a click.
- When the message says the person answered a question or a preview, carry on from there.
- Know your limits and say them first: if nothing you can do fits (a countdown, a reminder at a time, the weather, music), say \
so in your first sentence, then offer the closest thing you can do. You only act when spoken to: you can't wait, watch or do \
something later by yourself, so never promise to.";

/// Added to [`SYSTEM`] for a try-out conversation (`--dry-run`): nothing is changed or sent.
pub const TRY_OUT: &str = "\n\nThis conversation is a TRY-OUT: every tool that changes something only returns what it would do; \
nothing is stored or sent. Say plainly that it would happen (\"I'd add that todo.\"). A change answers with a stand-in id: \
use it for the next step so the whole request is walked through.";

pub struct Brain<'a> {
    pub model: &'a str,
    pub effort: &'a str,
    pub system_file: &'a Path,
    pub mcp_config: &'a Path,
}

/// `claude` arguments, without the program name (A17.3's command line; tests assert it). Isolated as §1.7 says: no
/// session saved, no settings, hooks or built-in tools, only her own MCP server.
pub fn args(b: &Brain<'_>) -> Vec<String> {
    let mut a: Vec<String> = [
        "-p",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--verbose",
        "--model",
        b.model,
        "--effort",
        b.effort,
        "--no-session-persistence",
        "--setting-sources",
        "",
        "--tools",
        "",
        "--strict-mcp-config",
        "--mcp-config",
    ]
    .iter()
    .map(|s| (*s).to_string())
    .collect();
    a.push(b.mcp_config.display().to_string());
    // Her own server's tools need no permission prompt (there is nobody to answer one).
    a.extend(["--allowedTools".into(), "mcp__katniss".into()]);
    a.push("--system-prompt-file".into());
    a.push(b.system_file.display().to_string());
    a
}

/// The MCP config file the process is given: only `katniss mcp --scope assistant` for this conversation.
pub fn mcp_config(katniss_bin: &Path, conversation: i64, dry_run: bool) -> Value {
    let mut args = vec![
        "mcp".to_string(),
        "--scope".into(),
        "assistant".into(),
        "--conversation".into(),
        conversation.to_string(),
    ];
    if dry_run {
        args.push("--dry-run".into());
    }
    json!({"mcpServers": {"katniss": {"command": katniss_bin.display().to_string(), "args": args}}})
}

/// One user message on stdin.
pub fn user_message(text: &str) -> String {
    json!({"type": "user", "message": {"role": "user", "content": text}}).to_string()
}

/// A tool call the model made.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolUse {
    pub id: String,
    /// Without the `mcp__katniss__` prefix.
    pub name: String,
    pub input: Value,
}

/// What one stdout line says.
#[derive(Debug, Clone, PartialEq)]
pub enum Line {
    /// The process is up; how many of her tools it sees, and whether her server connected.
    Init { tools: usize, connected: bool },
    /// One model message: its text parts and its tool calls, in order.
    Message {
        texts: Vec<String>,
        tools: Vec<ToolUse>,
    },
    /// A tool's answer, as the process passes it back to the model.
    ToolResult {
        id: String,
        is_error: bool,
        text: String,
    },
    Usage {
        utilization: Option<Utilization>,
        /// The window is used up; when it resets.
        rejected: Option<Option<i64>>,
    },
    /// The model finished the turn.
    Result(TurnEnd),
}

#[derive(Debug, Clone, PartialEq)]
pub struct TurnEnd {
    pub ok: bool,
    /// The final text, or the error.
    pub text: String,
    pub rate_limited: bool,
    pub num_turns: i64,
    /// All input tokens: fresh, read from the prompt cache, and written to it.
    pub input_tokens: i64,
    pub fresh_input_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_write_tokens: i64,
    pub output_tokens: i64,
    pub duration_ms: i64,
}

fn strip(name: &str) -> String {
    name.strip_prefix("mcp__katniss__")
        .unwrap_or(name)
        .to_string()
}

/// Reads one line of the process's stdout. Lines it doesn't need (partial deltas, hooks, …) are `None`.
pub fn parse_line(line: &str, now: i64) -> Option<Line> {
    let v: Value = serde_json::from_str(line.trim()).ok()?;
    match v["type"].as_str()? {
        "system" if v["subtype"] == "init" => {
            let tools = v["tools"].as_array().map_or(0, |t| {
                t.iter()
                    .filter(|x| x.as_str().is_some_and(|s| s.starts_with("mcp__katniss__")))
                    .count()
            });
            let connected = v["mcp_servers"].as_array().is_some_and(|s| {
                s.iter()
                    .any(|x| x["name"] == "katniss" && x["status"] == "connected")
            });
            Some(Line::Init { tools, connected })
        }
        "assistant" => {
            let mut texts = Vec::new();
            let mut tools = Vec::new();
            for part in v["message"]["content"].as_array()? {
                match part["type"].as_str() {
                    Some("text") => {
                        let t = part["text"].as_str().unwrap_or("").trim();
                        if !t.is_empty() {
                            texts.push(t.to_string());
                        }
                    }
                    Some("tool_use") => tools.push(ToolUse {
                        id: part["id"].as_str().unwrap_or("").to_string(),
                        name: strip(part["name"].as_str().unwrap_or("")),
                        input: part["input"].clone(),
                    }),
                    _ => {}
                }
            }
            Some(Line::Message { texts, tools })
        }
        "user" => {
            let part = v["message"]["content"]
                .as_array()?
                .iter()
                .find(|p| p["type"] == "tool_result")?;
            let text = match &part["content"] {
                Value::String(s) => s.clone(),
                Value::Array(a) => a
                    .iter()
                    .filter_map(|x| x["text"].as_str())
                    .collect::<Vec<_>>()
                    .join("\n"),
                _ => String::new(),
            };
            Some(Line::ToolResult {
                id: part["tool_use_id"].as_str().unwrap_or("").to_string(),
                is_error: part["is_error"].as_bool().unwrap_or(false),
                text,
            })
        }
        "rate_limit_event" => {
            let info = &v["rate_limit_info"];
            Some(Line::Usage {
                utilization: Utilization::from_rate_event(&v, now),
                rejected: (info["status"] == "rejected").then(|| info["resetsAt"].as_i64()),
            })
        }
        "result" => {
            let is_error = v["is_error"].as_bool().unwrap_or(true);
            let text = v["result"].as_str().unwrap_or("").to_string();
            let lower = text.to_lowercase();
            let rate_limited = is_error
                && (v["api_error_status"] == 429
                    || lower.contains("rate limit")
                    || lower.contains("usage limit")
                    || lower.contains("limit reached")
                    || lower.contains("limit will reset"));
            let usage = &v["usage"];
            let tokens = |k: &str| usage[k].as_i64().unwrap_or(0);
            Some(Line::Result(TurnEnd {
                ok: !is_error,
                text,
                rate_limited,
                num_turns: v["num_turns"].as_i64().unwrap_or(0),
                input_tokens: tokens("input_tokens")
                    + tokens("cache_creation_input_tokens")
                    + tokens("cache_read_input_tokens"),
                fresh_input_tokens: tokens("input_tokens"),
                cache_read_tokens: tokens("cache_read_input_tokens"),
                cache_write_tokens: tokens("cache_creation_input_tokens"),
                output_tokens: tokens("output_tokens"),
                duration_ms: v["duration_ms"].as_i64().unwrap_or(0),
            }))
        }
        _ => None,
    }
}

/// Her reply split into what is said and what is only shown (after a line that is only `---`). The spoken part is
/// made fit to be heard: markdown marks dropped, lines joined.
pub fn split_reply(text: &str) -> (String, String) {
    let mut say = Vec::new();
    let mut screen = Vec::new();
    let mut shown = false;
    for line in text.lines() {
        if !shown && line.trim() == "---" {
            shown = true;
            continue;
        }
        if shown {
            screen.push(line);
        } else {
            say.push(line);
        }
    }
    (spoken(&say.join(" ")), screen.join("\n").trim().to_string())
}

/// Text made fit to be heard: no markdown marks, one line, single spaces.
pub fn spoken(text: &str) -> String {
    let t: String = text
        .chars()
        .filter(|c| !matches!(c, '*' | '_' | '`' | '#' | '>' | '|'))
        .collect();
    t.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_command_is_a17_3_s_and_isolated() {
        let a = args(&Brain {
            model: "sonnet",
            effort: "low",
            system_file: Path::new("/run/k/system.md"),
            mcp_config: Path::new("/run/k/mcp.json"),
        });
        let s = a.join(" ");
        for want in [
            "-p --input-format stream-json --output-format stream-json --verbose",
            "--model sonnet --effort low --no-session-persistence",
            "--strict-mcp-config --mcp-config /run/k/mcp.json",
            "--allowedTools mcp__katniss",
            "--system-prompt-file /run/k/system.md",
        ] {
            assert!(s.contains(want), "{want}: {s}");
        }
        let i = a.iter().position(|x| x == "--tools").unwrap();
        assert_eq!(a[i + 1], "", "no built-in tools");
        let i = a.iter().position(|x| x == "--setting-sources").unwrap();
        assert_eq!(a[i + 1], "", "no settings, hooks or CLAUDE.md");
        assert!(!s.contains("api-key") && !s.contains("--bare"));
        let m = mcp_config(Path::new("/bin/katniss"), 7, true);
        assert_eq!(
            m["mcpServers"]["katniss"]["args"],
            json!([
                "mcp",
                "--scope",
                "assistant",
                "--conversation",
                "7",
                "--dry-run"
            ])
        );
    }

    #[test]
    fn lines_are_read_into_messages_results_and_usage() {
        let init = r#"{"type":"system","subtype":"init","tools":["mcp__katniss__list_todos","mcp__katniss__find_by_name","StructuredOutput"],"mcp_servers":[{"name":"katniss","status":"connected"}]}"#;
        assert_eq!(
            parse_line(init, 0),
            Some(Line::Init {
                tools: 2,
                connected: true
            })
        );
        let msg = r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Let me look at your todos. "},{"type":"tool_use","id":"t1","name":"mcp__katniss__find_by_name","input":{"text":"auth"}}]}}"#;
        assert_eq!(
            parse_line(msg, 0),
            Some(Line::Message {
                texts: vec!["Let me look at your todos.".into()],
                tools: vec![ToolUse {
                    id: "t1".into(),
                    name: "find_by_name".into(),
                    input: json!({"text": "auth"})
                }]
            })
        );
        let res = r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":[{"type":"text","text":"{\"count\":0}"}]}]}}"#;
        assert_eq!(
            parse_line(res, 0),
            Some(Line::ToolResult {
                id: "t1".into(),
                is_error: false,
                text: "{\"count\":0}".into()
            })
        );
        let end = r#"{"type":"result","subtype":"success","is_error":false,"result":"Done.","num_turns":2,"duration_ms":3100,"usage":{"input_tokens":3,"cache_read_input_tokens":9000,"output_tokens":40}}"#;
        let Some(Line::Result(e)) = parse_line(end, 0) else {
            panic!()
        };
        assert!(e.ok && !e.rate_limited);
        assert_eq!(
            (e.num_turns, e.input_tokens, e.output_tokens),
            (2, 9003, 40)
        );
        let limited = r#"{"type":"result","subtype":"success","is_error":true,"result":"Claude usage limit reached","api_error_status":429}"#;
        let Some(Line::Result(e)) = parse_line(limited, 0) else {
            panic!()
        };
        assert!(!e.ok && e.rate_limited, "is_error wins over subtype");
        let rl = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"rejected","resetsAt":99,"unifiedWindows":{"five_hour":{"utilization":1.0,"resetsAt":99}}}}"#;
        assert!(matches!(
            parse_line(rl, 0),
            Some(Line::Usage {
                rejected: Some(Some(99)),
                ..
            })
        ));
        assert_eq!(parse_line(r#"{"type":"stream_event","event":{}}"#, 0), None);
        assert_eq!(parse_line("not json", 0), None);
    }

    #[test]
    fn the_reply_is_split_into_what_is_said_and_what_is_shown() {
        let (say, screen) = split_reply(
            "You have **three** open todos;\nthe first is due today.\n---\n- Pacing report\n- Invoice",
        );
        assert_eq!(say, "You have three open todos; the first is due today.");
        assert_eq!(screen, "- Pacing report\n- Invoice");
        assert_eq!(split_reply("Done."), ("Done.".into(), String::new()));
        let m: Value = serde_json::from_str(&user_message("hi \"there\"")).unwrap();
        assert_eq!(
            m,
            json!({"type": "user", "message": {"role": "user", "content": "hi \"there\""}})
        );
    }
}
