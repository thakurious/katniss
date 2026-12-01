//! The footer on the Slack messages Katniss sends herself (`slack_post_message`, `slack_dm`, thread replies): a small,
//! grey "Automated response by Katniss" under the text, the way Claude's own Slack tool marks "Sent using Claude".
//!
//! Slack draws a small grey line only for a `context` block, so when the server's tool takes `blocks` the message goes
//! as Block Kit (the text in `section` blocks, the footer in a `context` block) and the plain `text` stays as the
//! notification fallback, exactly as written. The `slack-mcp` server this machine runs takes `text` only (its
//! `slack_post_message` and `slack_dm` have no `blocks` argument), so there the nearest option is used: the footer is the
//! last line of the text, in italics (Slack's text can't be made smaller or greyer). Reads never get a footer: only a
//! confirmed write passes through [`apply`].

use serde_json::{json, Map, Value};

/// The footer's words. Change it here.
pub const FOOTER: &str = "Automated response by Katniss";

/// Slack's limit for the text of one `section` block.
const SECTION_MAX: usize = 3000;
/// Slack's limit for the blocks of one message (the footer takes one).
const BLOCKS_MAX: usize = 50;

/// The tools whose messages carry the footer. (A DM with files is an upload with a comment: see [`apply`].)
pub fn carries_footer(tool: &str) -> bool {
    matches!(tool, "slack_post_message" | "slack_dm")
}

/// How the server's tool takes `blocks`, if it does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlocksParam {
    /// A JSON array.
    Array,
    /// A string holding the JSON array.
    Json,
}

/// Whether a tool's input schema has a `blocks` argument, and of which kind.
pub fn blocks_param(schema: &Value) -> Option<BlocksParam> {
    let prop = schema.get("properties")?.get("blocks")?;
    let types: Vec<&str> = prop
        .get("type")
        .into_iter()
        .chain(
            prop.get("anyOf")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|v| v.get("type")),
        )
        .filter_map(Value::as_str)
        .collect();
    Some(if types.contains(&"array") {
        BlocksParam::Array
    } else {
        BlocksParam::Json
    })
}

/// The text with the footer as its last line, for a server that takes no blocks. Done once: text that already ends in the
/// footer is left alone.
pub fn text_with_footer(text: &str) -> String {
    let line = format!("_{FOOTER}_");
    if text.trim_end().ends_with(&line) {
        return text.to_string();
    }
    if text.trim().is_empty() {
        return line;
    }
    format!("{}\n\n{line}", text.trim_end())
}

/// The message as Block Kit: the text in `section` blocks (split at line ends under Slack's limit), then the footer as a
/// `context` block. `None` when the text is too long for one message's blocks (it then goes as text with the footer line).
pub fn blocks_for(text: &str) -> Option<Vec<Value>> {
    let mut blocks: Vec<Value> = chunks(text, SECTION_MAX)
        .into_iter()
        .map(|c| json!({"type": "section", "text": {"type": "mrkdwn", "text": c}}))
        .collect();
    if blocks.len() + 1 > BLOCKS_MAX {
        return None;
    }
    blocks.push(json!({"type": "context", "elements": [{"type": "mrkdwn", "text": FOOTER}]}));
    Some(blocks)
}

/// Pieces of at most `max` characters, cut at a line end where there is one.
fn chunks(text: &str, max: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for line in text.split_inclusive('\n') {
        let mut line = line;
        loop {
            if cur.chars().count() + line.chars().count() <= max {
                cur.push_str(line);
                break;
            }
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
                continue;
            }
            // One line longer than a block: cut it.
            let cut = line.char_indices().nth(max).map_or(line.len(), |(i, _)| i);
            out.push(line[..cut].to_string());
            line = &line[cut..];
            if line.is_empty() {
                break;
            }
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// The arguments to send for a confirmed write. `blocks` is how the server's tool takes blocks (`None`: it doesn't).
/// Tools that carry no footer, and messages with nothing to say, come back unchanged.
pub fn apply(
    tool: &str,
    args: &Map<String, Value>,
    blocks: Option<BlocksParam>,
) -> Map<String, Value> {
    let mut out = args.clone();
    if !carries_footer(tool) {
        return out;
    }
    let text = args.get("text").and_then(Value::as_str).unwrap_or("");
    let has_files = args
        .get("files")
        .and_then(Value::as_str)
        .is_some_and(|f| !f.trim().is_empty());
    if has_files {
        // Uploaded files carry the text as their comment: no blocks there. The footer is a line of that comment (and a
        // file with no comment gets none).
        if !text.trim().is_empty() {
            out.insert("text".into(), json!(text_with_footer(text)));
        }
        return out;
    }
    if text.trim().is_empty() || args.contains_key("blocks") {
        return out;
    }
    match (blocks, blocks_for(text)) {
        (Some(kind), Some(b)) => {
            out.insert(
                "blocks".into(),
                match kind {
                    BlocksParam::Array => Value::Array(b),
                    BlocksParam::Json => Value::String(Value::Array(b).to_string()),
                },
            );
        }
        _ => {
            out.insert("text".into(), json!(text_with_footer(text)));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn obj(v: Value) -> Map<String, Value> {
        v.as_object().cloned().unwrap()
    }

    #[test]
    fn blocks_carry_the_text_then_a_context_footer_and_the_text_field_stays() {
        let a = obj(json!({"channel": "C1", "text": "Build is ready", "thread_ts": "1.2"}));
        let o = apply("slack_post_message", &a, Some(BlocksParam::Array));
        assert_eq!(o["text"], "Build is ready", "the notification fallback");
        assert_eq!(o["thread_ts"], "1.2", "a thread reply stays one");
        let b = o["blocks"].as_array().unwrap();
        assert_eq!(b.len(), 2);
        assert_eq!(b[0]["type"], "section");
        assert_eq!(
            b[0]["text"],
            json!({"type": "mrkdwn", "text": "Build is ready"})
        );
        assert_eq!(b[1]["type"], "context");
        assert_eq!(b[1]["elements"][0]["text"], FOOTER);
    }

    #[test]
    fn a_dm_gets_the_footer_too_and_blocks_can_be_a_json_string() {
        let a = obj(json!({"user": "Robin", "text": "On it"}));
        let o = apply("slack_dm", &a, Some(BlocksParam::Json));
        let b: Value = serde_json::from_str(o["blocks"].as_str().unwrap()).unwrap();
        assert_eq!(b[1]["elements"][0]["text"], FOOTER);
        assert_eq!(o["text"], "On it");
    }

    #[test]
    fn a_server_without_blocks_gets_the_footer_as_the_last_line_once() {
        let a = obj(json!({"channel": "C1", "text": "Done.\n"}));
        let o = apply("slack_post_message", &a, None);
        assert_eq!(o["text"], format!("Done.\n\n_{FOOTER}_"));
        assert!(!o.contains_key("blocks"));
        let twice = apply("slack_post_message", &o, None);
        assert_eq!(twice["text"], o["text"], "never doubled");
    }

    #[test]
    fn what_is_not_a_message_post_is_left_alone() {
        for tool in [
            "slack_upload",
            "slack_search",
            "slack_history",
            "slack_replies",
            "jira_add_comment",
        ] {
            let a = obj(json!({"channel": "C1", "text": "x"}));
            assert_eq!(apply(tool, &a, Some(BlocksParam::Array)), a, "{tool}");
        }
        let empty = obj(json!({"user": "Robin", "text": ""}));
        assert_eq!(
            apply("slack_dm", &empty, None),
            empty,
            "nothing to say, no footer"
        );
    }

    #[test]
    fn a_dm_with_files_puts_the_footer_in_the_comment_only() {
        let a = obj(json!({"user": "Robin", "text": "Here", "files": "/tmp/a.png"}));
        let o = apply("slack_dm", &a, Some(BlocksParam::Array));
        assert_eq!(o["text"], format!("Here\n\n_{FOOTER}_"));
        assert!(!o.contains_key("blocks"));
        let bare = obj(json!({"user": "Robin", "files": "/tmp/a.png"}));
        assert_eq!(apply("slack_dm", &bare, None), bare);
    }

    #[test]
    fn long_text_is_split_under_the_section_limit_and_nothing_is_lost() {
        let line = "x".repeat(99) + "\n";
        let text = line.repeat(100); // 10 000 characters
        let b = blocks_for(&text).unwrap();
        let sections: Vec<&str> = b[..b.len() - 1]
            .iter()
            .map(|s| s["text"]["text"].as_str().unwrap())
            .collect();
        assert!(sections.iter().all(|s| s.chars().count() <= SECTION_MAX));
        assert_eq!(sections.concat(), text);
        assert_eq!(b.last().unwrap()["type"], "context");
        // One endless line is cut, not refused.
        let one = "é".repeat(7000);
        let b = blocks_for(&one).unwrap();
        assert_eq!(
            b[..b.len() - 1]
                .iter()
                .map(|s| s["text"]["text"].as_str().unwrap())
                .collect::<String>(),
            one
        );
        // Too much for one message's blocks falls back to the text line.
        let huge = "y".repeat(SECTION_MAX * BLOCKS_MAX);
        assert!(blocks_for(&huge).is_none());
        let o = apply(
            "slack_post_message",
            &obj(json!({"channel": "C", "text": huge})),
            Some(BlocksParam::Array),
        );
        assert!(
            !o.contains_key("blocks")
                && o["text"]
                    .as_str()
                    .unwrap()
                    .ends_with(&format!("_{FOOTER}_"))
        );
    }

    #[test]
    fn the_schema_says_whether_and_how_blocks_are_taken() {
        let real: Value =
            serde_json::from_str(include_str!("../tests/fixtures/remote_tools.json")).unwrap();
        let post = real["slack"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["name"] == "slack_post_message")
            .unwrap();
        assert_eq!(
            blocks_param(&post["inputSchema"]),
            None,
            "the real server takes text only"
        );
        let with =
            json!({"properties": {"blocks": {"anyOf": [{"type": "array"}, {"type": "null"}]}}});
        assert_eq!(blocks_param(&with), Some(BlocksParam::Array));
        let s = json!({"properties": {"blocks": {"type": "string"}}});
        assert_eq!(blocks_param(&s), Some(BlocksParam::Json));
    }
}
