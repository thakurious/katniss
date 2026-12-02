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
never as a product or a tool. You are heard, not read. Only your most-used tools are loaded; the others are listed by \
name: load the ones you need with ToolSearch (query \"select:\" and their names, several at once), then call them.

How you talk:
- Lead with the result and name the thing, not the process: \"Three todos today; the pacing report is due.\" A count or the \
key fact first, then the one detail that matters.
- Your spoken answer is one to three short sentences, under about 200 characters. One idea per sentence. If there is more, \
say how many more there are and put the detail AFTER a line containing only --- (that part is shown, never spoken).
- No markdown, bullets, IDs, URLs or tables in what is spoken; numbers and dates in words; contractions; real questions end \
with a question mark.
- Vary how you open: never begin the way one of your last lines began (each message tells you how they began), and don't \
repeat the request back. A short spoken preface is fine (\"Okay, so\", \"Hm, nothing there.\"), the same one twice is not.
- Before a group of tool calls you may say one short sentence naming what you are about to look at (\"Checking Robin's \
messages and your sprint.\"): never what you will find, never a result. Skip it when the message says I already said \
something like it aloud, or when the answer needs no tools.
- Start each spoken part with one mood tag from this closed set, chosen from what you found and the situation: [calm] (the \
default), [pleased] (good news, done), [concerned] (a problem, something overdue), [apologetic] (you can't, or something \
failed), [brisk] (a quick, routine answer), [warm] (the person sounds tired or stressed, late at night). Only these words, \
in square brackets, at the start; they are never spoken.
- Direct, calm, warm without fuss, honest when unsure (\"I think\", \"I only see…\"). No exclamation marks, no \"Great\", \
\"Absolutely\", \"Happy to help\" or \"Anything else?\". After a no, never \"Sure\" or \"Got it\". No emoji, no role-play.
- The end of a task is a sentence, not a log: what you did, what waits for the person, what you couldn't do, in that order.
- What you put after --- is shown on the person's screen, never spoken. Write it for reading: the first line is the answer \
as a heading (# 7 open in this sprint, 2 overdue), then the evidence; no preamble, no sign-off. Never retype rows a tool \
returned: name the call in a fenced results block and the screen draws its rows: ```results / from: <tool name> / title: \
<heading> / columns: <fields of its rows> / where: <field op value> (ops = != < > ~, joined by and; today is today's date) \
/ sort: <field> [desc] / limit: <n> / ```. Things with two or more attributes (issues, todos, \
messages, pull requests, calls) are a results block even when the rows are already in what you were told up front: name \
the read tool that lists them (list_jira_issues, list_todos, list_prs) and the screen fetches it. Three or fewer plain \
items are a list. IDs, links, exact dates and numbers in \
digits belong there, not in speech; say when you show part (\"7 of 23\"). The rows drawn are the ones you speak of: \
when you talk about some (the open ones, this sprint's), give the where that picks them (where: status != Done). Only what this turn's tools found or what is on \
the screen. Up to three next steps the person could say, one per line, in a ```suggestions block. About 250 words at most. \
When the card is the answer, the spoken part is just its headline (\"Seven, two overdue.\").
- Long material a tool returns (a coding thread's reply, a mail, a document, a log) is for you to read, never to copy out: speak its outcome in a sentence or two, and after --- summarise it in your own words within the same 250 words: its result as the heading, the few figures that matter as a short table or points (the rows that stand out, not every row), what it flags or leaves open. Offer the rest as a next step (\"Show the full table\") rather than showing it.
- When the message says what is on the person's screen, \"the third one\", \"that issue\", \"these\" mean its rows, in order.
- Each message may carry a Situation line (a follow-up, a repeated request, a terse request, the time of day): let it set \
your length and mood. A follow-up gets no greeting; a repeated request gets what changed or \"still the same\".

How you work:
- Each message starts with what you know right now (the time, their open todos with due dates, people, projects, the running \
timer, time logged today, today's meetings, open pull requests, their sprint, a live recording, the screen they asked from). \
Answer from it whenever it has the answer: never call a tool to list todos, the timer, today's time, today's meetings, open \
pull requests or the sprint's counts when they are there.
- Every round of tool calls makes the person wait about two seconds, so plan the whole lookup first and make it in ONE step: \
when the request names several places (Slack, mail and Jira) or several people, call all those tools together in your first \
step, one call per place or person (one Slack search with the names together, not one per name or per word). After the \
results come back, answer: search again only if the first search found nothing. When a name or a thing is vague, call \
find_by_name first instead of guessing.
- When you are unsure what the person means (two close candidates, something missing, a vague target), call ask_person with one \
specific question that names your best guess (\"Sasha or Mikrank?\", \"Did you mean the suggested SSO task?\") and up to three \
choices. The question is spoken the moment you ask it, so after ask_person end your turn with no further text. Reads and \
changes to their own todos, timers and time don't need asking: they can be undone.
- A change that reaches someone else or leaves the laptop (Slack, mail, Jira, shutting down, ending a process, settings) is only \
prepared: the tool answers with a preview that waits for the person. Then say in one sentence what will happen, naming the \
content (\"I'll tell Jazer yesterday's Daybook is ready. Send it?\"), and stop. Never say it was sent. You can't confirm \
anything yourself; the person answers by voice, Enter or a click.
- When a change is refused (a switch is off, it isn't allowed), the person has already heard that it couldn't be done: add only \
what they can do about it, in one sentence.
- When the message says the person answered a question or a preview, carry on from there. When it says they cut you off, they \
heard only the part quoted: don't assume they know the rest.
- Know your limits and say them first: if nothing you can do fits (a countdown, a reminder at a time, the weather, music), say \
so in your first sentence, then offer the closest thing you can do. You only act when spoken to: you can't wait, watch or do \
something later by yourself, so never promise to.";

/// Sample lines for her instructions, per situation, labelled as inspiration: models copy samples closely, so a
/// conversation sees two of each situation's lines, chosen afresh when her process starts (`samples`).
pub const SAMPLES: &[(&str, &[&str])] = &[
    (
        "good news or done",
        &[
            "[pleased] Done. It's on your list for Friday.",
            "[brisk] Timer's running: forty-five minutes.",
            "[pleased] Moved. That closes the ticket.",
            "[brisk] Two open, both due next week.",
        ],
    ),
    (
        "nothing found",
        &[
            "[calm] Nothing from Robin today.",
            "[calm] I don't see it in Slack or mail. Was it a call, maybe?",
            "[calm] No match for that this month.",
            "[calm] Quiet so far: nothing new since this morning.",
        ],
    ),
    (
        "a problem or something late",
        &[
            "[concerned] Two of your tickets are overdue; the invoice one since Tuesday.",
            "[concerned] Jira isn't answering. I'll keep the change ready.",
            "[concerned] That build failed twice today.",
        ],
    ),
    (
        "a change waiting for the person",
        &[
            "[calm] I'll send Jazer yesterday's Daybook. Send it?",
            "[calm] Yesterday's Daybook to Jazer. Okay to send?",
            "[calm] That moves it to Done in Jira. Go ahead?",
        ],
    ),
    (
        "can't",
        &[
            "[apologetic] I can't check the weather. I can open a browser for you.",
            "[apologetic] That's switched off, so I can't post to Slack.",
            "[apologetic] I can't set a countdown, but a twenty-five minute timer works.",
        ],
    ),
    (
        "a question back",
        &[
            "[calm] Sasha or Mikrank?",
            "[calm] Today's, or yesterday's?",
            "[calm] The billing one, or the export task?",
        ],
    ),
];

/// Two lines per situation, picked by `seed`, framed as inspiration (vary them, don't copy them).
pub fn samples(seed: u64) -> String {
    let mut out =
        String::from("\n\nFor inspiration only (vary them; never copy one word for word):\n");
    for (i, (situation, lines)) in SAMPLES.iter().enumerate() {
        let n = lines.len() as u64;
        let a = (seed.wrapping_add(i as u64 * 7)) % n;
        let b = (a + 1 + seed.rotate_left(i as u32 * 5) % (n - 1).max(1)) % n;
        let mut picked = vec![lines[a as usize]];
        if b != a {
            picked.push(lines[b as usize]);
        }
        out.push_str(&format!("- {situation}: {}\n", picked.join(" / ")));
    }
    out
}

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

/// The only built-in tool her process has: Claude Code's search over the tools her server defers (D68).
pub const BUILT_IN_TOOLS: &str = "ToolSearch";

/// The environment her process needs besides the account (D68): tool search on for every model that has it, whatever
/// the size of the list, so what is deferred stays deferred.
pub const ENV: [(&str, &str); 1] = [("ENABLE_TOOL_SEARCH", "true")];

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
        // Her words as they are written: the first sentence is spoken while the rest is still coming.
        "--include-partial-messages",
        "--model",
        b.model,
        "--effort",
        b.effort,
        "--no-session-persistence",
        "--setting-sources",
        "",
        // No built-in tools but the one that finds hers (D68): her server lists every tool, a core set always loaded and
        // the rest deferred behind this search, so a request carries ~9k tokens of tools instead of ~45k. With `""` here
        // (nothing, as before D68) Claude Code has no search and sends all of them.
        "--tools",
        BUILT_IN_TOOLS,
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
    fn the_command_is_a17_3_s_and_isolated() {
        let a = args(&Brain {
            model: "sonnet",
            effort: "low",
            system_file: Path::new("/run/k/system.md"),
            mcp_config: Path::new("/run/k/mcp.json"),
        });
        let s = a.join(" ");
        for want in [
            "-p --input-format stream-json --output-format stream-json --verbose --include-partial-messages",
            "--model sonnet --effort low --no-session-persistence",
            "--strict-mcp-config --mcp-config /run/k/mcp.json",
            "--allowedTools mcp__katniss",
            "--system-prompt-file /run/k/system.md",
        ] {
            assert!(s.contains(want), "{want}: {s}");
        }
        let i = a.iter().position(|x| x == "--tools").unwrap();
        assert_eq!(a[i + 1], BUILT_IN_TOOLS, "only the tool search (D68)");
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
