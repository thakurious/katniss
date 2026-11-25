//! Primary and backup agents (A12.1): any agent can be primary, a failing primary hands the call to the backup,
//! and each agent is reached the way the config says. Fakes only: no model is called.

mod common;

use std::sync::atomic::AtomicBool;

use almanac_llm::{Call, Class, Error, TextCall};
use common::{fake, install_opencode, set_usage};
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

/// `(provider, ok)` of every attempt, in order.
fn rows(conn: &Connection) -> Vec<(String, bool)> {
    let mut s = conn
        .prepare("SELECT provider, ok FROM llm_usage ORDER BY id")
        .unwrap();
    s.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn claude_runs(f: &common::Fake) -> i64 {
    std::fs::read_to_string(f.root.join("count"))
        .ok()
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(0)
}

#[test]
fn a_failing_primary_hands_the_call_to_the_backup() {
    let (f, client, conn) = fake("agents-backup");
    std::fs::write(f.root.join("mode"), "error").unwrap();
    let schema = schema();
    let r = client
        .call(
            &conn,
            &call(Class::Synth, &schema, "x"),
            &AtomicBool::new(false),
            100,
        )
        .unwrap();
    assert_eq!(
        (r.provider, r.value),
        ("litellm", json!({"title":"from grok"}))
    );
    assert_eq!(
        rows(&conn),
        vec![("claude".into(), false), ("litellm".into(), true)]
    );
}

#[test]
fn with_both_failing_the_call_fails_and_both_attempts_are_recorded() {
    let (f, mut client, conn) = fake("agents-both");
    std::fs::write(f.root.join("mode"), "error").unwrap();
    // The opencode agent reached through `opencode run`, which fails too.
    std::fs::write(
        f.paths.home.join(".config/opencode/opencode.json"),
        json!({"provider":{"bedrock":{"models":{}}}}).to_string(),
    )
    .unwrap();
    client.cfg.fallback.opencode_provider = "bedrock".into();
    install_opencode(&f, &mut client, "error");
    let schema = schema();
    let e = client
        .call(
            &conn,
            &call(Class::Bulk, &schema, "x"),
            &AtomicBool::new(false),
            100,
        )
        .unwrap_err();
    match e {
        Error::Failed(m) => assert!(m.contains("Agent not found"), "the backup's reason: {m}"),
        e => panic!("{e:?}"),
    }
    assert_eq!(
        rows(&conn),
        vec![("claude".into(), false), ("opencode".into(), false)]
    );
}

#[test]
fn an_unavailable_backup_leaves_the_primarys_own_error() {
    let (f, mut client, conn) = fake("agents-nobackup");
    std::fs::write(f.root.join("mode"), "error").unwrap();
    client.cfg.fallback.opencode_provider = "no-such-provider".into();
    let schema = schema();
    let e = client
        .call(
            &conn,
            &call(Class::Bulk, &schema, "x"),
            &AtomicBool::new(false),
            100,
        )
        .unwrap_err();
    assert_eq!(e, Error::Failed("Not logged in".into()));
    assert_eq!(rows(&conn), vec![("claude".into(), false)]);
}

#[test]
fn opencode_as_primary_is_called_directly_and_claude_is_not_asked() {
    let (f, mut client, conn) = fake("agents-oc-primary");
    client.cfg.primary = "opencode".into();
    client.cfg.backup = "claude-code".into();
    let schema = schema();
    let r = client
        .call(
            &conn,
            &call(Class::Synth, &schema, "x"),
            &AtomicBool::new(false),
            100,
        )
        .unwrap();
    assert_eq!((r.provider, r.model.as_str()), ("litellm", "grok-4.7"));
    assert_eq!(claude_runs(&f), 0, "Claude was never run");
    assert_eq!(rows(&conn), vec![("litellm".into(), true)]);
}

#[test]
fn opencode_failing_as_primary_falls_back_to_claude_under_its_usage_guard() {
    let (f, mut client, conn) = fake("agents-oc-fails");
    client.cfg.primary = "opencode".into();
    client.cfg.backup = "claude-code".into();
    client.cfg.fallback.opencode_provider = "no-such-provider".into();
    let schema = schema();
    set_usage(&f, 20.0);
    let r = client
        .call(
            &conn,
            &call(Class::Bulk, &schema, "x"),
            &AtomicBool::new(false),
            100,
        )
        .unwrap();
    assert_eq!((r.provider, r.model.as_str()), ("claude", "haiku"));
    // Claude above its bulk threshold: the backup waits for the window like any Claude call.
    set_usage(&f, 75.0);
    let later = 100 + 120;
    match client.call(
        &conn,
        &call(Class::Bulk, &schema, "x"),
        &AtomicBool::new(false),
        later,
    ) {
        Err(Error::Wait { why, .. }) => assert!(why.contains("75 %"), "{why}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_provider_without_an_endpoint_runs_through_opencode_run_with_a_private_database() {
    let (f, mut client, conn) = fake("agents-oc-cli");
    std::fs::write(
        f.paths.home.join(".config/opencode/opencode.json"),
        json!({"provider":{"bedrock":{"models":{}}}}).to_string(),
    )
    .unwrap();
    client.cfg.primary = "opencode".into();
    client.cfg.backup = "none".into();
    client.cfg.fallback.opencode_provider = "bedrock".into();
    client.cfg.fallback.model = "nova-pro".into();
    install_opencode(&f, &mut client, "ok");
    let schema = schema();
    let secret = "AKIAIOSFODNN7EXAMPLE";
    let r = client
        .call(
            &conn,
            &call(Class::Synth, &schema, &format!("key {secret} then text")),
            &AtomicBool::new(false),
            100,
        )
        .unwrap();
    assert_eq!(
        (r.provider, r.value),
        ("opencode", json!({"title":"from opencode"}))
    );
    let args = std::fs::read_to_string(f.root.join("oargs")).unwrap();
    assert!(
        args.contains("run --standalone -m bedrock/nova-pro --format json"),
        "never opencode's service: {args}"
    );
    let db = std::fs::read_to_string(f.root.join("oenv")).unwrap();
    assert!(
        db.trim()
            .starts_with(&*f.paths.llm_runs_dir().display().to_string())
            && db.contains("opencode.db"),
        "private session database: {db}"
    );
    let cwd = std::fs::read_to_string(f.root.join("ocwd")).unwrap();
    assert_eq!(cwd.trim(), f.paths.llm_runs_dir().display().to_string());
    let stdin = std::fs::read_to_string(f.root.join("ostdin")).unwrap();
    assert!(
        stdin.contains("then text") && stdin.contains("JSON Schema"),
        "{stdin}"
    );
    assert!(
        !stdin.contains(secret),
        "redacted before it leaves: {stdin}"
    );
    assert_eq!(rows(&conn), vec![("opencode".into(), true)]);
    let tokens: (i64, i64) = conn
        .query_row("SELECT input, output FROM llm_usage", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .unwrap();
    assert_eq!(tokens, (100, 6));
}

#[test]
fn a_text_answer_from_the_opencode_agent_arrives_whole_and_a_down_claude_is_skipped() {
    let (f, mut client, conn) = fake("agents-text");
    client.cfg.primary = "opencode".into();
    client.cfg.backup = "none".into();
    let mut got = String::new();
    let r = client
        .stream_text(
            &conn,
            &TextCall {
                purpose: "ask",
                system: "s",
                input: "q",
                effort: "low",
            },
            &mut |d| got.push_str(d),
            &AtomicBool::new(false),
            100,
        )
        .unwrap();
    // The fake server answers every request with the schema-less title JSON, so `answer` is empty:
    // what matters is the route.
    assert_eq!(r.provider, "litellm");
    assert_eq!(claude_runs(&f), 0);
    assert_eq!(got, r.text);
}

/// The Inbox's "Job failed 5 times: understand · $.summaries[0]: missing "project_hint"": the backup (grok through
/// LiteLLM) left out a key the schema allows to be null, both attempts were refused, and the job died. Such a key
/// now means null; a missing key that may not be null is still refused.
#[test]
fn the_backup_leaving_out_a_nullable_key_is_answered_not_refused() {
    let (_f, mut client, conn) = fake("agents-nullable");
    client.cfg.primary = "opencode".into();
    client.cfg.backup = "none".into();
    // The fake LiteLLM answers `{"title":"from grok"}`: no `hint`.
    let schema = json!({"type":"object","required":["title","hint"],"additionalProperties":false,
                        "properties":{"title":{"type":"string"},"hint":{"type":["string","null"]}}});
    let r = client
        .call(
            &conn,
            &call(Class::Bulk, &schema, "x"),
            &AtomicBool::new(false),
            100,
        )
        .unwrap();
    assert_eq!(r.value, json!({"title":"from grok","hint":null}));
    assert_eq!(
        rows(&conn),
        vec![("litellm".into(), true)],
        "one attempt, not a retry"
    );

    let strict = json!({"type":"object","required":["title","hint"],"additionalProperties":false,
                        "properties":{"title":{"type":"string"},"hint":{"type":"string"}}});
    let e = client
        .call(
            &conn,
            &call(Class::Bulk, &strict, "x"),
            &AtomicBool::new(false),
            100,
        )
        .unwrap_err();
    assert!(
        matches!(&e, Error::Failed(m) if m.contains("missing \"hint\"")),
        "{e:?}"
    );
}
