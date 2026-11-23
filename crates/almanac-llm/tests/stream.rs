//! Free-text streaming (Ask) against the fake `claude`: deltas arrive in order, the call is made without a
//! schema and without tools, usage is recorded, and a refusal with no fallback waits instead of failing.

mod common;

use std::sync::atomic::AtomicBool;

use almanac_llm::{Error, TextCall};
use common::fake;

const NOW: i64 = 1_800_000_000;

fn call() -> TextCall<'static> {
    TextCall {
        purpose: "ask",
        system: "Answer from the documents.",
        input: "Q: when did I build mandates?",
        effort: "low",
    }
}

#[test]
fn deltas_arrive_in_order_and_the_call_is_recorded() {
    let (f, client, conn) = fake("stream-ok");
    std::fs::write(f.root.join("mode"), "text").unwrap();
    let mut got: Vec<String> = Vec::new();
    let reply = client
        .stream_text(
            &conn,
            &call(),
            &mut |d| got.push(d.to_string()),
            &AtomicBool::new(false),
            NOW,
        )
        .unwrap();
    assert_eq!(
        got,
        vec!["The mandate work landed ", "on 12 Nov [1]. Also [9]."]
    );
    assert_eq!(
        reply.text,
        "The mandate work landed on 12 Nov [1]. Also [9]."
    );
    assert_eq!((reply.provider, reply.model.as_str()), ("claude", "sonnet"));
    let args = std::fs::read_to_string(f.root.join("args")).unwrap();
    assert!(args.contains("--include-partial-messages"), "{args}");
    assert!(!args.contains("--json-schema"), "{args}");
    assert!(args.contains("--tools"), "{args}");
    let (purpose, ok): (String, i64) = conn
        .query_row("SELECT purpose, ok FROM llm_usage", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .unwrap();
    assert_eq!((purpose.as_str(), ok), ("ask", 1));
    // The question is redacted like every other call.
    let stdin = std::fs::read_to_string(f.root.join("stdin")).unwrap();
    assert!(stdin.contains("when did I build mandates"));
}

#[test]
fn a_refusal_without_a_fallback_waits_for_the_window() {
    let (f, mut client, conn) = fake("stream-limited");
    client.cfg.fallback.enabled = false;
    std::fs::write(f.root.join("mode"), "limited").unwrap();
    let err = client
        .stream_text(&conn, &call(), &mut |_| {}, &AtomicBool::new(false), NOW)
        .unwrap_err();
    assert!(matches!(err, Error::Wait { .. }), "{err:?}");
}

#[test]
fn secrets_in_the_question_never_reach_claude() {
    let (f, client, conn) = fake("stream-redact");
    std::fs::write(f.root.join("mode"), "text").unwrap();
    let c = TextCall {
        input: "key sk-ant-api03-abcdefghijklmnopqrstuvwxyz0123456789 please",
        ..call()
    };
    client
        .stream_text(&conn, &c, &mut |_| {}, &AtomicBool::new(false), NOW)
        .unwrap();
    let stdin = std::fs::read_to_string(f.root.join("stdin")).unwrap();
    assert!(!stdin.contains("abcdefghijklmnop"), "{stdin}");
}
