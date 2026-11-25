//! The opencode agent, second branch (`docs/API-NOTES.md` §4): `opencode run --standalone --format json` for a
//! provider that is not OpenAI-compatible (Bedrock, …). An OpenAI-compatible provider is called directly
//! (`litellm::call`), which is faster and checks the JSON schema. Never opencode's background service: it ignores
//! this process's environment and would write Almanac's calls into the human's own opencode sessions.

use std::path::Path;
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use serde_json::Value;

use crate::litellm::Reply;

pub struct Run<'a> {
    pub bin: &'a str,
    /// Almanac's `llm-runs` directory: the working directory, and home of the private session database.
    pub dir: &'a Path,
    /// `provider/model`.
    pub model: &'a str,
    pub system: &'a str,
    pub input: &'a str,
    pub schema: &'a Value,
    pub timeout: Duration,
    pub stop: Option<&'a AtomicBool>,
}

pub enum Error {
    Interrupted,
    Failed(String),
}

/// `opencode` arguments, without the program name (tests assert them).
pub fn args(model: &str) -> Vec<String> {
    ["run", "--standalone", "-m", model, "--format", "json"]
        .iter()
        .map(|s| (*s).to_string())
        .collect()
}

/// The prompt: opencode has no system-prompt or schema option, so both go in the text it reads from stdin.
pub fn prompt(system: &str, input: &str, schema: &Value) -> String {
    format!(
        "{system}\n\nAnswer with one JSON object that matches this JSON Schema, and with nothing else (no Markdown, no commentary):\n{schema}\n\n--- INPUT ---\n{input}\n"
    )
}

pub fn run(r: &Run<'_>) -> Result<Reply, Error> {
    let mut cmd = Command::new(r.bin);
    cmd.args(args(r.model))
        .current_dir(r.dir)
        // A private session database: the human's own `opencode.db` never sees Almanac's calls.
        .env("OPENCODE_DB", r.dir.join("opencode.db"))
        .env("OPENCODE_DISABLE_AUTOUPDATE", "1")
        .env("OPENCODE_DISABLE_FILEWATCHER", "1")
        .env("OPENCODE_DISABLE_CLAUDE_CODE", "1")
        .env("OPENCODE_DISABLE_MODELS_FETCH", "1");
    let text = prompt(r.system, r.input, r.schema);
    let out = crate::proc::run(cmd, "opencode", &text, r.timeout, r.stop).map_err(|e| match e {
        crate::proc::Stopped::Interrupted => Error::Interrupted,
        crate::proc::Stopped::Failed(m) => Error::Failed(m),
    })?;
    let mut reply = parse(&out.stdout).map_err(|e| {
        let tail = out.stderr.trim();
        Error::Failed(if tail.is_empty() || !out.code.is_some_and(|c| c != 0) {
            e
        } else {
            format!("{e}: {}", tail.chars().take(300).collect::<String>())
        })
    })?;
    reply.duration_ms = out.elapsed.as_millis() as i64;
    Ok(reply)
}

/// The `--format json` lines of one run: the reply text (parsed as JSON), the tokens, or the error event.
pub fn parse(stdout: &str) -> Result<Reply, String> {
    let (mut text, mut input, mut output) = (String::new(), 0i64, 0i64);
    let mut saw_event = false;
    for line in stdout.lines() {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        saw_event = true;
        match v["type"].as_str() {
            Some("error") => {
                let e = &v["error"];
                let msg = e["message"]
                    .as_str()
                    .or_else(|| e["data"]["message"].as_str())
                    .unwrap_or("opencode reported an error");
                return Err(format!("opencode: {msg}"));
            }
            Some("text") => text.push_str(v["part"]["text"].as_str().unwrap_or("")),
            Some("step_finish") => {
                let t = &v["part"]["tokens"];
                input +=
                    t["input"].as_i64().unwrap_or(0) + t["cache"]["read"].as_i64().unwrap_or(0);
                output += t["output"].as_i64().unwrap_or(0);
            }
            _ => {}
        }
    }
    if !saw_event {
        return Err("opencode printed no events".into());
    }
    if text.trim().is_empty() {
        return Err("opencode answered with no text".into());
    }
    let value: Value = serde_json::from_str(strip_fence(&text))
        .map_err(|e| format!("opencode's answer isn't JSON: {e}"))?;
    Ok(Reply {
        value,
        input_tokens: input,
        output_tokens: output,
        duration_ms: 0,
    })
}

/// Some models wrap JSON in a Markdown fence even when told not to.
fn strip_fence(s: &str) -> &str {
    let t = s.trim();
    let Some(rest) = t.strip_prefix("```") else {
        return t;
    };
    let rest = rest.strip_prefix("json").unwrap_or(rest);
    rest.trim().strip_suffix("```").unwrap_or(rest).trim()
}

#[cfg(test)]
mod tests {
    use super::*;

    const OK: &str = r#"{"type":"step_start","part":{}}
{"type":"text","part":{"text":"```json\n{\"ok\":true}\n```"}}
{"type":"step_finish","part":{"tokens":{"input":108,"output":34,"reasoning":23,"cache":{"read":11857,"write":0}}}}
"#;

    #[test]
    fn a_reply_is_the_text_event_unfenced_with_the_tokens_summed() {
        let r = parse(OK).unwrap();
        assert_eq!(r.value["ok"], true);
        assert_eq!((r.input_tokens, r.output_tokens), (108 + 11857, 34));
    }

    #[test]
    fn an_error_event_fails_even_though_the_exit_code_is_zero() {
        let e = parse(
            r#"{"type":"error","error":{"type":"unknown","message":"Agent not found: \"x\""}}"#,
        )
        .unwrap_err();
        assert!(e.contains("Agent not found"), "{e}");
        assert!(parse("").unwrap_err().contains("no events"));
        assert!(parse(r#"{"type":"step_start"}"#)
            .unwrap_err()
            .contains("no text"));
        assert!(parse(r#"{"type":"text","part":{"text":"hello"}}"#)
            .unwrap_err()
            .contains("isn't JSON"));
    }

    #[test]
    fn the_service_is_never_used() {
        assert!(args("p/m").contains(&"--standalone".to_string()));
    }
}
