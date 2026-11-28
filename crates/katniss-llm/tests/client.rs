//! The client against a fake `claude` (a shell script) and a fake HTTP server standing in for the
//! usage endpoint and LiteLLM. No network, no Claude subscription (CLAUDE.md: no LLM calls in tests).

mod common;

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use common::{fake, set_usage};
use katniss_llm::{Call, Class, Error};
use rusqlite::Connection;
use serde_json::{json, Value};

fn schema() -> Value {
    json!({"type":"object","required":["title"],"additionalProperties":false,
           "properties":{"title":{"type":"string"}}})
}

fn call<'a>(class: Class, schema: &'a Value, input: &'a str) -> Call<'a> {
    Call {
        purpose: "test",
        class,
        system: "You are a test.",
        input,
        schema,
        effort: "low",
        age_secs: 0,
    }
}

fn read(root: &Path, f: &str) -> String {
    std::fs::read_to_string(root.join(f)).unwrap_or_default()
}

fn usage_rows(conn: &Connection) -> Vec<(String, String, i64, i64, bool)> {
    let mut s = conn
        .prepare("SELECT provider, model, input, output, ok FROM llm_usage ORDER BY id")
        .unwrap();
    s.query_map([], |r| {
        Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
    })
    .unwrap()
    .map(Result::unwrap)
    .collect()
}

#[test]
fn a_call_runs_claude_isolated_with_redacted_input_and_records_usage() {
    let (f, client, conn) = fake("ok");
    let schema = schema();
    let stop = AtomicBool::new(false);
    let secret = "AKIAIOSFODNN7EXAMPLE";
    let r = client
        .call(
            &conn,
            &call(Class::Bulk, &schema, &format!("key {secret} then text")),
            &stop,
            100,
        )
        .unwrap();
    assert_eq!((r.provider, r.model.as_str()), ("claude", "haiku"));
    assert_eq!(r.value, json!({"title":"hello"}));

    let args = read(&f.root, "args");
    assert!(
        args.contains("--setting-sources") && args.contains("--no-session-persistence"),
        "{args}"
    );
    assert!(!args.contains("--bare"));
    // Redaction ran before the process saw the text.
    let stdin = read(&f.root, "stdin");
    assert!(
        !stdin.contains(secret) && stdin.contains("then text"),
        "{stdin}"
    );
    // Own working directory (the Claude Code collector ignores it) and no API key, account dir set.
    assert_eq!(
        read(&f.root, "cwd").trim(),
        f.paths.llm_runs_dir().display().to_string()
    );
    let env = read(&f.root, "env");
    assert!(
        env.starts_with("unset|") && env.contains("claude-account"),
        "{env}"
    );
    // The system prompt is a file named by hash and written once.
    let prompts: Vec<_> = std::fs::read_dir(f.paths.llm_runs_dir()).unwrap().collect();
    assert_eq!(prompts.len(), 1);
    // 10 + 90 input tokens, 20 output; the call's own utilization (0.2) is stored.
    assert_eq!(
        usage_rows(&conn),
        vec![("claude".to_string(), "haiku".to_string(), 100, 20, true)]
    );
    let util: f64 = conn
        .query_row("SELECT utilization FROM llm_usage", [], |r| r.get(0))
        .unwrap();
    assert!((util - 0.2).abs() < 1e-9);
    // The token for the usage endpoint was sent as a header and never stored or returned.
    assert!(f
        .seen
        .lock()
        .unwrap()
        .iter()
        .any(|(l, _)| l.contains("/usage") && l.contains("auth=true")));
}

#[test]
fn synthesis_uses_the_synth_model() {
    let (_f, client, conn) = fake("synth");
    let schema = schema();
    let r = client
        .call(
            &conn,
            &call(Class::Synth, &schema, "x"),
            &AtomicBool::new(false),
            100,
        )
        .unwrap();
    assert_eq!(r.model, "sonnet");
}

#[test]
fn an_answer_that_fails_the_schema_is_retried_once_then_fails() {
    let (f, client, conn) = fake("schema");
    let schema = schema();
    std::fs::write(f.root.join("mode"), "bad_then_ok").unwrap();
    let r = client
        .call(
            &conn,
            &call(Class::Bulk, &schema, "x"),
            &AtomicBool::new(false),
            100,
        )
        .unwrap();
    assert_eq!(r.value, json!({"title":"second try"}));
    assert_eq!(read(&f.root, "count").trim(), "2");
    assert_eq!(usage_rows(&conn).len(), 2);

    std::fs::write(f.root.join("mode"), "always_bad").unwrap();
    std::fs::write(f.root.join("count"), "0").unwrap();
    let e = client
        .call(
            &conn,
            &call(Class::Bulk, &schema, "x"),
            &AtomicBool::new(false),
            100,
        )
        .unwrap_err();
    assert!(
        matches!(&e, Error::Failed(m) if m.contains("schema") && m.contains("title")),
        "{e:?}"
    );
    assert_eq!(read(&f.root, "count").trim(), "2", "one retry, not a loop");
}

#[test]
fn usage_decides_the_provider_per_the_policy_table() {
    let (f, client, conn) = fake("policy");
    let schema = schema();
    let stop = AtomicBool::new(false);
    // 30 %: Claude.
    set_usage(&f, 30.0);
    assert_eq!(
        client
            .call(&conn, &call(Class::Bulk, &schema, "x"), &stop, 1_000)
            .unwrap()
            .provider,
        "claude"
    );
    // 75 % (cache expired): bulk waits for the reset, synthesis still runs on Claude.
    set_usage(&f, 75.0);
    let later = 1_000 + 120;
    let e = client
        .call(&conn, &call(Class::Bulk, &schema, "x"), &stop, later)
        .unwrap_err();
    match e {
        Error::Wait { until, why } => {
            assert!(until > later, "waits for the reset: {until}");
            assert!(why.contains("75 %"), "{why}");
        }
        e => panic!("{e:?}"),
    }
    assert_eq!(
        client
            .call(&conn, &call(Class::Synth, &schema, "x"), &stop, later)
            .unwrap()
            .provider,
        "claude"
    );
    // Bulk work that has waited 13 h goes to the fallback instead.
    let mut old = call(Class::Bulk, &schema, "x");
    old.age_secs = 13 * 3600;
    let r = client.call(&conn, &old, &stop, later).unwrap();
    assert_eq!(
        (r.provider, r.model.as_str(), r.value),
        ("litellm", "grok-4.7", json!({"title":"from grok"}))
    );
    // 95 %: everything goes to the fallback.
    set_usage(&f, 95.0);
    let later = later + 120;
    assert_eq!(
        client
            .call(&conn, &call(Class::Interactive, &schema, "x"), &stop, later)
            .unwrap()
            .provider,
        "litellm"
    );
    // The key travelled as a bearer header (the server saw auth), the strict schema in the body.
    let seen = f.seen.lock().unwrap();
    let chat = seen
        .iter()
        .find(|(l, _)| l.contains("/chat/completions"))
        .unwrap();
    assert!(
        chat.0.contains("auth=true") && chat.1.contains("\"strict\":true"),
        "{chat:?}"
    );
    drop(seen);
    let rows = usage_rows(&conn);
    assert_eq!(rows.iter().filter(|r| r.0 == "litellm" && r.4).count(), 2);
    assert_eq!((rows.last().unwrap().2, rows.last().unwrap().3), (7, 3));
}

#[test]
fn a_rate_limited_call_moves_to_the_fallback_or_waits_when_it_is_off() {
    let (f, mut client, conn) = fake("limited");
    let schema = schema();
    let stop = AtomicBool::new(false);
    std::fs::write(f.root.join("mode"), "limited").unwrap();
    let r = client
        .call(&conn, &call(Class::Synth, &schema, "x"), &stop, 100)
        .unwrap();
    assert_eq!(r.provider, "litellm");
    let rows = usage_rows(&conn);
    assert_eq!(
        (rows[0].0.as_str(), rows[0].4, rows[1].0.as_str(), rows[1].4),
        ("claude", false, "litellm", true)
    );
    // The refusal is remembered: the next call within the minute doesn't try Claude again.
    let before = read(&f.root, "count");
    assert_eq!(
        client
            .call(&conn, &call(Class::Synth, &schema, "x"), &stop, 110)
            .unwrap()
            .provider,
        "litellm"
    );
    assert_eq!(read(&f.root, "count"), before);

    // Fallback off: wait for the reset the refusal named (year 2100).
    client.cfg.fallback.enabled = false;
    client.guard = Arc::new(katniss_llm::usage::Guard::default());
    std::fs::write(f.root.join("count"), "0").unwrap();
    let e = client
        .call(&conn, &call(Class::Synth, &schema, "x"), &stop, 100)
        .unwrap_err();
    match e {
        Error::Wait { until, why } => {
            assert_eq!(until, 4_102_444_800);
            assert!(
                why.contains("rate limited") || why.contains("refused"),
                "{why}"
            );
        }
        e => panic!("{e:?}"),
    }
}

#[test]
fn a_failed_call_is_recorded_and_reported_with_claudes_message() {
    // With no backup the failure is Claude's own message (with one, the backup answers: tests/agents.rs).
    let (f, mut client, conn) = fake("error");
    client.cfg.backup = "none".into();
    let schema = schema();
    std::fs::write(f.root.join("mode"), "error").unwrap();
    let e = client
        .call(
            &conn,
            &call(Class::Bulk, &schema, "x"),
            &AtomicBool::new(false),
            100,
        )
        .unwrap_err();
    assert_eq!(e, Error::Failed("Not logged in".into()));
    assert_eq!(
        usage_rows(&conn),
        vec![("claude".into(), "haiku".into(), 0, 0, false)]
    );
}

#[test]
fn sleep_kills_the_process_and_leaves_the_job_unharmed() {
    let (f, client, conn) = fake("sleep");
    let schema = schema();
    std::fs::write(f.root.join("mode"), "slow").unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let s2 = stop.clone();
    let t = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        s2.store(true, Ordering::Relaxed);
    });
    let started = std::time::Instant::now();
    let e = client
        .call(&conn, &call(Class::Bulk, &schema, "x"), &stop, 100)
        .unwrap_err();
    t.join().unwrap();
    assert_eq!(e, Error::Interrupted);
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "killed, not waited out"
    );
    assert!(
        usage_rows(&conn).is_empty(),
        "an interrupted call isn't a failure"
    );
}

#[test]
fn the_strict_schema_is_dropped_when_the_proxy_refuses_it() {
    let (f, client, conn) = fake("strict");
    let schema = schema();
    let stop = AtomicBool::new(false);
    set_usage(&f, 95.0);
    let mut c = call(Class::Bulk, &schema, "x");
    c.system = "REJECT-STRICT";
    let r = client.call(&conn, &c, &stop, 100).unwrap();
    assert_eq!(r.provider, "litellm");
    let seen = f.seen.lock().unwrap();
    let bodies: Vec<_> = seen
        .iter()
        .filter(|(l, _)| l.contains("chat/completions"))
        .collect();
    assert_eq!(bodies.len(), 2, "strict first, then json_object");
    assert!(
        bodies[1].1.contains("json_object") && bodies[1].1.contains("matches this JSON Schema")
    );
    let _ = &f.base;
}
