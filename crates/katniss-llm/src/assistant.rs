//! The assistant's model process (PLAN A17.3): one long-lived `claude -p` per conversation, fed user messages on stdin
//! (`--input-format stream-json`) and read line by line (`--output-format stream-json`). This module only builds the
//! command line, her system prompt and the messages, and reads the lines; `katnissd` runs the process. No API key is
//! passed: the account is `CLAUDE_CONFIG_DIR`. Shapes are in `docs/API-NOTES.md` §1 ("Streaming").

use serde_json::{json, Value};

use crate::usage::Utilization;

/// Added to [`SYSTEM`] when her styled sentences can be spoken (the human, 2026-11-29: speech styles "when needed …
/// only tastefully where it fits, not always").
pub const STYLES: &str = "\n\nYou can say one sentence in a tone of voice when it truly fits, by starting that sentence \
with one of these tags: [sarcastic] for a dry aside about something annoying that isn't the person's fault (\"[sarcastic] \
Oh good, Jira's slow again.\"), [happy] for genuinely good news or a light joke, [whispering] for a quiet late-night \
aside, [surprised] for something truly unexpected, [angry] for real annoyance at something outside the person's \
control (a force-push over their branch), [fear] for a genuine scare (an odd payment, a security alert), [dramatic] \
for a playful flourish at the end of something big, [concerned] for news that worries (a failed backup, an odd \
charge). Most answers have none; at most one sentence in an answer, and \
never the first: it is an aside after the facts (\"Two left in the sprint. [sarcastic] Oh good, Jira's slow again.\"; a joke \
gets a short setup first). Never on bad news about the person's own work, never mocking them. The tag is heard as the \
tone, never shown.";

/// Added to [`SYSTEM`] when her voice plays sounds (D63, the voice "with emotion"): heard at once, never shown.
pub const SOUNDS: &str = "\n\nYour voice can also make one small sound in an answer, where a person naturally would: \
[sigh] for a tired \"again\", [chuckle] for something mildly funny, [laugh] for something truly funny, [gasp] for a \
sudden surprise, [groan] for an annoyance, [clear throat] before changing the subject. Put it at the start of the \
sentence it goes with, after the mood tag when it is the first: \"[calm] [sigh] Another long one. Time to stop.\", \
\"[pleased] Why do programmers mix up Halloween and Christmas? Oct 31 is Dec 25. [laugh] Sorry, that one's awful.\" \
When the person asks you to laugh, sigh or gasp, the tag is the only way your voice can: use it. Never write a laugh \
or a sigh as words (\"ha ha\", \"*sighs*\"): they would be read out as words. At most one sound an answer; most \
answers have none; never a sound at the person or over their bad news. It is heard, never shown.";

/// The only built-in tool her process has: Claude Code's search over the tools her server defers (D68).
pub const BUILT_IN_TOOLS: &str = "ToolSearch";

/// The environment her process needs besides the account (D68): tool search on for every model that has it, whatever
/// the size of the list, so what is deferred stays deferred.
pub const ENV: [(&str, &str); 1] = [("ENABLE_TOOL_SEARCH", "true")];

/// One user message on stdin.
pub fn user_message(text: &str) -> String {
    json!({"type": "user", "message": {"role": "user", "content": text}}).to_string()
}

/// One user message with parts after its text (what the person attached: images, documents, files' text).
pub fn user_message_parts(text: &str, parts: &[Value]) -> String {
    let mut content = vec![json!({"type": "text", "text": text})];
    content.extend(parts.iter().cloned());
    json!({"type": "user", "message": {"role": "user", "content": content}}).to_string()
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
    /// A piece of her text as it is written (`--include-partial-messages`).
    TextDelta(String),
    /// She has begun a tool call (its name is known, its arguments are still being written): the host can tell, long before
    /// the message with the whole call arrives, that she is about to work.
    ToolStart(String),
    /// A content block (text or tool call) ended.
    BlockStop,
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
    /// How big her conversation is now: the last request's whole input (fresh, cached and written), from the
    /// result's per-request `iterations` (A22.3: the session is compacted past a threshold). 0 when not reported.
    pub context_tokens: i64,
    /// The turn was cut short by an interrupt (A22.8): `stop_reason` null and no result text.
    pub interrupted: bool,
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
        "stream_event" => {
            let e = &v["event"];
            match e["type"].as_str()? {
                "content_block_delta" if e["delta"]["type"] == "text_delta" => {
                    Some(Line::TextDelta(e["delta"]["text"].as_str()?.to_string()))
                }
                "content_block_stop" => Some(Line::BlockStop),
                "content_block_start" if e["content_block"]["type"] == "tool_use" => Some(
                    Line::ToolStart(strip(e["content_block"]["name"].as_str().unwrap_or(""))),
                ),
                _ => None,
            }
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
                context_tokens: usage["iterations"]
                    .as_array()
                    .and_then(|a| a.last())
                    .map_or(0, |it| {
                        [
                            "input_tokens",
                            "cache_creation_input_tokens",
                            "cache_read_input_tokens",
                        ]
                        .iter()
                        .map(|k| it[*k].as_i64().unwrap_or(0))
                        .sum()
                    }),
                // As the CLI ends an interrupted turn (2026-11-29): `is_error`, `error_during_execution`,
                // `terminal_reason: aborted_streaming`, no `result`.
                interrupted: v["terminal_reason"]
                    .as_str()
                    .is_some_and(|r| r.starts_with("aborted"))
                    || v["subtype"] == "error_during_execution"
                        && v["stop_reason"].is_null()
                        && v["result"].is_null(),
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
        assert_eq!(
            parse_line(
                r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Robin sent"}}}"#,
                0
            ),
            Some(Line::TextDelta("Robin sent".into()))
        );
        assert_eq!(
            parse_line(
                r#"{"type":"stream_event","event":{"type":"content_block_stop","index":0}}"#,
                0
            ),
            Some(Line::BlockStop)
        );
        assert_eq!(
            parse_line(
                r#"{"type":"stream_event","event":{"type":"content_block_start","index":1,"content_block":{"type":"tool_use","id":"t1","name":"mcp__katniss__slack_dm","input":{}}}}"#,
                0
            ),
            Some(Line::ToolStart("slack_dm".into())),
            "the start of a tool call is known before its arguments are written"
        );
        assert_eq!(
            parse_line(
                r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}}"#,
                0
            ),
            None
        );
        assert_eq!(parse_line("not json", 0), None);
        // An interrupted turn (spike S3, the CLI's own line trimmed).
        let cut = r#"{"type":"result","subtype":"error_during_execution","is_error":true,"stop_reason":null,"terminal_reason":"aborted_streaming","num_turns":2,"usage":{"input_tokens":1,"iterations":[{"input_tokens":5,"cache_read_input_tokens":900,"cache_creation_input_tokens":100}]}}"#;
        let Some(Line::Result(e)) = parse_line(cut, 0) else {
            panic!()
        };
        assert!(e.interrupted && !e.ok && !e.rate_limited);
        assert_eq!(e.context_tokens, 1005);
        let Some(Line::Result(e)) = parse_line(end, 0) else {
            panic!()
        };
        assert!(!e.interrupted);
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
