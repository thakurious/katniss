//! One `claude -p` run on the user's subscription (PLAN §1.7, `docs/API-NOTES.md` §1).
//!
//! Output is `stream-json` so the `rate_limit_event` comes with the answer for free. The result line
//! is keyed on `is_error`, never on `subtype` (it says "success" on errors). No API key is ever passed:
//! the account is chosen by `CLAUDE_CONFIG_DIR`, and key variables are removed from the environment.

use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::usage::Utilization;

pub struct Run<'a> {
    pub bin: &'a str,
    pub config_dir: &'a Path,
    /// Almanac's `llm-runs` directory: the Claude Code collector ignores sessions started there.
    pub cwd: &'a Path,
    pub model: &'a str,
    pub effort: &'a str,
    pub system_file: &'a Path,
    pub schema: &'a Value,
    pub input: &'a str,
    pub timeout: Duration,
    /// Set when the machine is about to sleep: the process is killed and the job requeued.
    pub stop: Option<&'a AtomicBool>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Done {
    pub value: Value,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub duration_ms: i64,
    pub cost_usd: f64,
    /// From the `rate_limit_event` of this very call.
    pub utilization: Option<Utilization>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Error {
    /// The subscription window is used up (or `claude` said so); `resets_at` is epoch seconds.
    RateLimited {
        resets_at: Option<i64>,
        detail: String,
        utilization: Option<Utilization>,
    },
    Failed(String),
    /// Killed because the machine is going to sleep.
    Interrupted,
}

/// `claude` arguments, without the program name (tests assert them).
pub fn args(r: &Run<'_>) -> Vec<String> {
    let mut a: Vec<String> = [
        "-p",
        "--no-session-persistence",
        "--output-format",
        "stream-json",
        "--verbose",
        "--model",
        r.model,
        "--effort",
        r.effort,
        "--system-prompt-file",
    ]
    .iter()
    .map(|s| (*s).to_string())
    .collect();
    a.push(r.system_file.display().to_string());
    a.push("--json-schema".into());
    a.push(r.schema.to_string());
    // Pure text in, JSON out: no tools, no MCP servers, no hooks or CLAUDE.md (API-NOTES §1).
    a.extend(
        [
            "--tools",
            "",
            "--strict-mcp-config",
            "--setting-sources",
            "",
        ]
        .iter()
        .map(|s| (*s).to_string()),
    );
    a
}

pub fn run(r: &Run<'_>, now: impl Fn() -> i64) -> Result<Done, Error> {
    let mut cmd = Command::new(r.bin);
    cmd.args(args(r))
        .current_dir(r.cwd)
        .env("CLAUDE_CONFIG_DIR", r.config_dir)
        // The subscription is the only credential Almanac uses (D5).
        .env_remove("ANTHROPIC_API_KEY")
        .env_remove("ANTHROPIC_AUTH_TOKEN")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd
        .spawn()
        .map_err(|e| Error::Failed(format!("can't run `{}`: {e}", r.bin)))?;
    let mut stdin = child.stdin.take().expect("piped");
    let input = r.input.to_owned();
    let writer = std::thread::spawn(move || {
        // A process that exits early closes the pipe; its output explains why.
        let _ = stdin.write_all(input.as_bytes());
    });
    let mut out = child.stdout.take().expect("piped");
    let mut err = child.stderr.take().expect("piped");
    let reader = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = out.read_to_string(&mut s);
        s
    });
    let err_reader = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = err.read_to_string(&mut s);
        s
    });
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) => {}
            Err(e) => return Err(Error::Failed(format!("waiting for claude failed: {e}"))),
        }
        if r.stop.is_some_and(|s| s.load(Ordering::Relaxed)) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(Error::Interrupted);
        }
        if started.elapsed() > r.timeout {
            let _ = child.kill();
            let _ = child.wait();
            return Err(Error::Failed(format!(
                "claude didn't answer within {} s",
                r.timeout.as_secs()
            )));
        }
        std::thread::sleep(Duration::from_millis(25));
    };
    let _ = writer.join();
    let stdout = reader.join().unwrap_or_default();
    let stderr = err_reader.join().unwrap_or_default();
    parse(&stdout, &stderr, status.code(), started.elapsed(), now())
}

/// Reads the `stream-json` lines of one run.
/// The `result` line of a run and the utilization its `rate_limit_event` carried, or why the run failed.
fn result_of(
    stdout: &str,
    stderr: &str,
    code: Option<i32>,
    now: i64,
) -> Result<(Value, Option<Utilization>), Error> {
    let mut result: Option<Value> = None;
    let mut util: Option<Utilization> = None;
    let mut rejected_reset: Option<i64> = None;
    let mut rejected = false;
    for line in stdout.lines() {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        match v["type"].as_str() {
            Some("rate_limit_event") => {
                if let Some(u) = Utilization::from_rate_event(&v, now) {
                    util = Some(u);
                }
                if v["rate_limit_info"]["status"] == "rejected" {
                    rejected = true;
                    rejected_reset = v["rate_limit_info"]["resetsAt"].as_i64();
                }
            }
            Some("result") => result = Some(v),
            _ => {}
        }
    }
    let Some(res) = result else {
        let tail: String = stderr
            .chars()
            .rev()
            .take(300)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        return Err(Error::Failed(format!(
            "claude exited ({}) without a result{}",
            code.map_or("signal".into(), |c| c.to_string()),
            if tail.trim().is_empty() {
                String::new()
            } else {
                format!(": {}", tail.trim())
            }
        )));
    };
    if res["is_error"].as_bool().unwrap_or(true) {
        let text = res["result"].as_str().unwrap_or("").to_string();
        let lower = text.to_lowercase();
        let limited = rejected
            || res["api_error_status"] == 429
            || lower.contains("rate limit")
            || lower.contains("usage limit")
            || lower.contains("limit reached")
            || lower.contains("limit will reset");
        if limited {
            return Err(Error::RateLimited {
                resets_at: rejected_reset.or_else(|| util.as_ref().and_then(|u| u.binding_reset())),
                detail: text,
                utilization: util,
            });
        }
        return Err(Error::Failed(if text.is_empty() {
            format!("claude reported an error (exit {code:?})")
        } else {
            text
        }));
    }
    Ok((res, util))
}

/// Reads the `stream-json` lines of one structured run.
pub fn parse(
    stdout: &str,
    stderr: &str,
    code: Option<i32>,
    elapsed: Duration,
    now: i64,
) -> Result<Done, Error> {
    let (res, util) = result_of(stdout, stderr, code, now)?;
    let value = match res.get("structured_output") {
        Some(v) if !v.is_null() => v.clone(),
        // Without a schema, or an older build, the JSON is in `result` as text.
        _ => res["result"]
            .as_str()
            .and_then(|t| serde_json::from_str(t).ok())
            .ok_or_else(|| Error::Failed("claude returned no structured output".into()))?,
    };
    let usage = &res["usage"];
    let tokens = |k: &str| usage[k].as_i64().unwrap_or(0);
    Ok(Done {
        value,
        input_tokens: tokens("input_tokens")
            + tokens("cache_creation_input_tokens")
            + tokens("cache_read_input_tokens"),
        output_tokens: tokens("output_tokens"),
        duration_ms: res["duration_ms"]
            .as_i64()
            .unwrap_or(elapsed.as_millis() as i64),
        cost_usd: res["total_cost_usd"].as_f64().unwrap_or(0.0),
        utilization: util,
    })
}

// ---- streamed text (Ask) ----

pub struct TextRun<'a> {
    pub bin: &'a str,
    pub config_dir: &'a Path,
    pub cwd: &'a Path,
    pub model: &'a str,
    pub effort: &'a str,
    pub system_file: &'a Path,
    pub input: &'a str,
    pub timeout: Duration,
    pub stop: Option<&'a AtomicBool>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TextDone {
    pub text: String,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub duration_ms: i64,
    pub utilization: Option<Utilization>,
}

pub fn text_args(r: &TextRun<'_>) -> Vec<String> {
    let mut a: Vec<String> = [
        "-p",
        "--no-session-persistence",
        "--output-format",
        "stream-json",
        "--include-partial-messages",
        "--verbose",
        "--model",
        r.model,
        "--effort",
        r.effort,
        "--system-prompt-file",
    ]
    .iter()
    .map(|s| (*s).to_string())
    .collect();
    a.push(r.system_file.display().to_string());
    a.extend(
        [
            "--tools",
            "",
            "--strict-mcp-config",
            "--setting-sources",
            "",
        ]
        .iter()
        .map(|s| (*s).to_string()),
    );
    a
}

/// The text of one `content_block_delta/text_delta` line (API-NOTES: Streaming), if it is one.
pub fn text_delta(line: &str) -> Option<String> {
    let v: Value = serde_json::from_str(line).ok()?;
    if v["type"] != "stream_event" || v["event"]["type"] != "content_block_delta" {
        return None;
    }
    let d = &v["event"]["delta"];
    (d["type"] == "text_delta")
        .then(|| d["text"].as_str().map(str::to_string))
        .flatten()
}

/// Runs `claude -p` for free text, calling `on_delta` for each piece as it arrives.
pub fn run_text(
    r: &TextRun<'_>,
    on_delta: &mut dyn FnMut(&str),
    now: impl Fn() -> i64,
) -> Result<TextDone, Error> {
    let mut cmd = Command::new(r.bin);
    cmd.args(text_args(r))
        .current_dir(r.cwd)
        .env("CLAUDE_CONFIG_DIR", r.config_dir)
        .env_remove("ANTHROPIC_API_KEY")
        .env_remove("ANTHROPIC_AUTH_TOKEN")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd
        .spawn()
        .map_err(|e| Error::Failed(format!("can't run `{}`: {e}", r.bin)))?;
    let mut stdin = child.stdin.take().expect("piped");
    let input = r.input.to_owned();
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(input.as_bytes());
    });
    let out = child.stdout.take().expect("piped");
    let mut err = child.stderr.take().expect("piped");
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    let reader = std::thread::spawn(move || {
        use std::io::BufRead;
        for line in std::io::BufReader::new(out).lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    let err_reader = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = err.read_to_string(&mut s);
        s
    });
    let started = Instant::now();
    let mut stdout = String::new();
    let mut streamed = String::new();
    let status = loop {
        match rx.recv_timeout(Duration::from_millis(25)) {
            Ok(line) => {
                if let Some(t) = text_delta(&line) {
                    streamed.push_str(&t);
                    on_delta(&t);
                }
                stdout.push_str(&line);
                stdout.push('\n');
                continue;
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            // The stream ended: the process is exiting.
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                break child
                    .wait()
                    .map_err(|e| Error::Failed(format!("waiting for claude failed: {e}")))?;
            }
        }
        if r.stop.is_some_and(|s| s.load(Ordering::Relaxed)) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(Error::Interrupted);
        }
        if started.elapsed() > r.timeout {
            let _ = child.kill();
            let _ = child.wait();
            return Err(Error::Failed(format!(
                "claude didn't answer within {} s",
                r.timeout.as_secs()
            )));
        }
    };
    let _ = writer.join();
    let _ = reader.join();
    let stderr = err_reader.join().unwrap_or_default();
    let (res, util) = result_of(&stdout, &stderr, status.code(), now())?;
    let usage = &res["usage"];
    let tokens = |k: &str| usage[k].as_i64().unwrap_or(0);
    let text = res["result"]
        .as_str()
        .map(str::to_string)
        .filter(|t| !t.is_empty())
        .unwrap_or(streamed);
    Ok(TextDone {
        text,
        input_tokens: tokens("input_tokens")
            + tokens("cache_creation_input_tokens")
            + tokens("cache_read_input_tokens"),
        output_tokens: tokens("output_tokens"),
        duration_ms: res["duration_ms"]
            .as_i64()
            .unwrap_or(started.elapsed().as_millis() as i64),
        utilization: util,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn lines(vals: &[Value]) -> String {
        vals.iter().map(|v| v.to_string() + "\n").collect()
    }

    fn event(status: &str, util: f64) -> Value {
        json!({"type":"rate_limit_event","rate_limit_info":{"status":status,"resetsAt":1_795_079_400,
          "unifiedWindows":{"five_hour":{"utilization":util,"resetsAt":1_795_079_400,"status":status},
                            "seven_day":{"utilization":0.16,"resetsAt":1_795_564_800,"status":"allowed"}}}})
    }

    #[test]
    fn a_success_gives_the_structured_output_tokens_and_utilization() {
        let out = lines(&[
            json!({"type":"system","subtype":"init"}),
            event("allowed", 0.17),
            json!({"type":"result","subtype":"success","is_error":false,"duration_ms":2200,
              "total_cost_usd":0.0004,"structured_output":{"a":1},
              "usage":{"input_tokens":2,"cache_creation_input_tokens":1163,"output_tokens":100}}),
        ]);
        let d = parse(&out, "", Some(0), Duration::from_secs(2), 5).unwrap();
        assert_eq!(d.value, json!({"a":1}));
        assert_eq!(
            (d.input_tokens, d.output_tokens, d.duration_ms),
            (1165, 100, 2200)
        );
        let u = d.utilization.unwrap();
        assert_eq!(u.five_hour, Some(0.17));
        assert_eq!(u.seven_day, Some(0.16));
    }

    #[test]
    fn is_error_wins_over_a_success_subtype() {
        let out = lines(
            &[json!({"type":"result","subtype":"success","is_error":true,
          "result":"Not logged in · Please run /login"})],
        );
        let e = parse(&out, "", Some(1), Duration::ZERO, 0).unwrap_err();
        assert_eq!(e, Error::Failed("Not logged in · Please run /login".into()));
    }

    #[test]
    fn a_rejected_window_is_a_rate_limit_with_its_reset() {
        let out = lines(&[
            event("rejected", 1.0),
            json!({"type":"result","is_error":true,"result":"5-hour limit reached"}),
        ]);
        match parse(&out, "", Some(1), Duration::ZERO, 0).unwrap_err() {
            Error::RateLimited {
                resets_at,
                utilization,
                ..
            } => {
                assert_eq!(resets_at, Some(1_795_079_400));
                assert_eq!(utilization.unwrap().five_hour, Some(1.0));
            }
            e => panic!("{e:?}"),
        }
        // Words alone also count, for builds that don't emit the event.
        let out = lines(&[
            json!({"type":"result","is_error":true,"result":"Claude usage limit reached"}),
        ]);
        assert!(matches!(
            parse(&out, "", Some(1), Duration::ZERO, 0).unwrap_err(),
            Error::RateLimited {
                resets_at: None,
                ..
            }
        ));
    }

    #[test]
    fn no_result_line_reports_stderr() {
        let e = parse("garbage\n", "boom: no network", Some(1), Duration::ZERO, 0).unwrap_err();
        assert_eq!(
            e,
            Error::Failed("claude exited (1) without a result: boom: no network".into())
        );
    }

    #[test]
    fn the_json_in_result_is_used_without_structured_output() {
        let out = lines(&[json!({"type":"result","is_error":false,"result":"{\"x\":2}"})]);
        assert_eq!(
            parse(&out, "", Some(0), Duration::ZERO, 0).unwrap().value,
            json!({"x":2})
        );
        let out = lines(&[json!({"type":"result","is_error":false,"result":"prose"})]);
        assert!(parse(&out, "", Some(0), Duration::ZERO, 0).is_err());
    }

    #[test]
    fn the_command_isolates_the_run() {
        let schema = json!({"type":"object"});
        let r = Run {
            bin: "claude",
            config_dir: Path::new("/c"),
            cwd: Path::new("/w"),
            model: "haiku",
            effort: "low",
            system_file: Path::new("/p.md"),
            schema: &schema,
            input: "",
            timeout: Duration::from_secs(1),
            stop: None,
        };
        let a = args(&r);
        let joined = a.join(" ");
        assert!(!joined.contains("--bare"));
        for needle in [
            "-p --no-session-persistence",
            "--output-format stream-json --verbose",
            "--model haiku --effort low",
            "--system-prompt-file /p.md",
            "--json-schema {\"type\":\"object\"}",
            "--tools  --strict-mcp-config --setting-sources ",
        ] {
            assert!(joined.contains(needle), "{joined} lacks {needle}");
        }
        // The empty strings are separate arguments, not dropped.
        let i = a.iter().position(|x| x == "--tools").unwrap();
        assert_eq!(a[i + 1], "");
        let i = a.iter().position(|x| x == "--setting-sources").unwrap();
        assert_eq!(a[i + 1], "");
    }
}
