//! A fake `claude` and a fake HTTP server (usage endpoint + LiteLLM), shared by the integration tests.
#![allow(dead_code)]

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use almanac_core::config::Llm;
use almanac_core::paths::Paths;
use almanac_llm::Client;
use rusqlite::Connection;
use serde_json::json;

pub struct Fake {
    pub root: PathBuf,
    pub paths: Paths,
    /// Requests the fake server saw: `(method path, body)`.
    pub seen: Arc<Mutex<Vec<(String, String)>>>,
    /// What the fake usage endpoint answers: five-hour percent.
    pub usage_pct: Arc<Mutex<f64>>,
    pub base: String,
}

pub fn temp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("almanac-llm-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

pub const CLAUDE: &str = r#"#!/bin/bash
# fake claude: records its arguments, stdin, cwd and whether an API key leaked in; behaves per $DIR/mode
DIR="$(dirname "$0")"
echo "$@" > "$DIR/args"; pwd > "$DIR/cwd"; echo "${ANTHROPIC_API_KEY:-unset}|$CLAUDE_CONFIG_DIR" > "$DIR/env"
cat > "$DIR/stdin"
n=$(cat "$DIR/count" 2>/dev/null || echo 0); echo $((n+1)) > "$DIR/count"
mode="$(cat "$DIR/mode")"
event() { echo '{"type":"rate_limit_event","rate_limit_info":{"status":"'"$1"'","resetsAt":4102444800,"unifiedWindows":{"five_hour":{"utilization":'"$2"',"resetsAt":4102444800},"seven_day":{"utilization":0.1,"resetsAt":4102444900}}}}'; }
ok() { echo '{"type":"result","subtype":"success","is_error":false,"duration_ms":1500,"total_cost_usd":0.001,"structured_output":'"$1"',"usage":{"input_tokens":10,"cache_creation_input_tokens":90,"output_tokens":20}}'; }
case "$mode" in
  ok) event allowed "$(cat "$DIR/util" 2>/dev/null || echo 0.2)"; ok '{"title":"hello"}';;
  bad_then_ok) if [ "$n" = 0 ]; then ok '{"nope":1}'; else ok '{"title":"second try"}'; fi;;
  always_bad) ok '{"nope":1}';;
  limited) event rejected 1.0; echo '{"type":"result","subtype":"success","is_error":true,"result":"5-hour limit reached"}'; exit 1;;
  error) echo '{"type":"result","subtype":"success","is_error":true,"result":"Not logged in"}'; exit 1;;
  slow) sleep 30;;
  group)
    event allowed "$(cat "$DIR/util" 2>/dev/null || echo 0.2)"
    fid=$(grep -o '^- id [0-9]*' "$DIR/stdin" | head -1 | grep -o '[0-9]*$')
    items=""
    for r in $(grep -o '^=== session s[0-9]* ===' "$DIR/stdin" | sed 's/=== session \(s[0-9]*\) ===/\1/'); do
      case $r in
        s1) items="$items{\"ref\":\"s1\",\"feature_id\":${fid:-null},\"new_feature\":null,\"confidence\":0.9},";;
        s2) items="$items{\"ref\":\"s2\",\"feature_id\":null,\"new_feature\":{\"slug\":\"New Thing!\",\"title\":\"A new thing\"},\"confidence\":0.8},";;
        s3) items="$items{\"ref\":\"s3\",\"feature_id\":null,\"new_feature\":{\"slug\":\"unsure\",\"title\":\"Unsure\"},\"confidence\":0.4},";;
        *) items="$items{\"ref\":\"$r\",\"feature_id\":null,\"new_feature\":null,\"confidence\":0.9},";;
      esac
    done
    ok "{\"assignments\":[${items%,}]}";;
  text)
    event allowed "$(cat "$DIR/util" 2>/dev/null || echo 0.2)"
    echo '{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"The mandate work landed "}}}'
    echo '{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"on 12 Nov [1]. Also [9]."}}}'
    echo '{"type":"result","subtype":"success","is_error":false,"duration_ms":900,"total_cost_usd":0.001,"result":"The mandate work landed on 12 Nov [1]. Also [9].","usage":{"input_tokens":10,"cache_creation_input_tokens":90,"output_tokens":20}}';;
  summaries|omit_second)
    event allowed "$(cat "$DIR/util" 2>/dev/null || echo 0.2)"
    items=""
    for r in $(grep -o '^=== session s[0-9]* ===' "$DIR/stdin" | sed 's/=== session \(s[0-9]*\) ===/\1/'); do
      if [ "$mode" = omit_second ] && [ "$r" = s2 ]; then continue; fi
      items="$items{\"ref\":\"$r\",\"title\":\"Summary of $r\",\"goal\":\"g\",\"outcome\":\"done\",\"what_changed\":[\"c\"],\"decisions\":[],\"follow_ups\":[],\"files\":[],\"feature_hint\":\"feat\",\"project_hint\":null,\"people\":[],\"tickets\":[]},"
    done
    ok "{\"summaries\":[${items%,}]}";;
esac
"#;

/// A fake `opencode`: records its arguments, working directory, private-database variable and stdin;
/// answers per `$DIR/omode` (`ok`, `error`).
pub const OPENCODE: &str = r#"#!/bin/bash
DIR="$(dirname "$0")"
echo "$@" > "$DIR/oargs"; pwd > "$DIR/ocwd"; echo "${OPENCODE_DB:-unset}" > "$DIR/oenv"
cat > "$DIR/ostdin"
case "$(cat "$DIR/omode")" in
  ok)
    echo '{"type":"step_start","part":{}}'
    echo '{"type":"text","part":{"text":"{\"title\":\"from opencode\"}"}}'
    echo '{"type":"step_finish","part":{"tokens":{"input":40,"output":6,"cache":{"read":60,"write":0}}}}';;
  error) echo '{"type":"error","error":{"type":"unknown","message":"Agent not found"}}';;
esac
"#;

pub fn install_opencode(f: &Fake, client: &mut Client, mode: &str) {
    let bin = f.root.join("opencode");
    std::fs::write(&bin, OPENCODE).unwrap();
    std::process::Command::new("chmod")
        .arg("755")
        .arg(&bin)
        .status()
        .unwrap();
    std::fs::write(f.root.join("omode"), mode).unwrap();
    client.opencode_bin = bin.display().to_string();
}

pub fn fake(name: &str) -> (Fake, Client, Connection) {
    let root = temp(name);
    let paths = Paths::under(&root);
    std::fs::create_dir_all(paths.home.join(".config/opencode")).unwrap();
    let cfgdir = root.join("claude-account");
    std::fs::create_dir_all(&cfgdir).unwrap();
    std::fs::write(
        cfgdir.join(".credentials.json"),
        r#"{"claudeAiOauth":{"accessToken":"TOKEN-NOT-FOR-LOGS","expiresAt":4102444800000}}"#,
    )
    .unwrap();
    let bin = root.join("claude");
    std::fs::write(&bin, CLAUDE).unwrap();
    std::process::Command::new("chmod")
        .arg("755")
        .arg(&bin)
        .status()
        .unwrap();
    std::fs::write(root.join("mode"), "ok").unwrap();

    let seen = Arc::new(Mutex::new(Vec::new()));
    let usage_pct = Arc::new(Mutex::new(20.0));
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    {
        let (seen, usage_pct) = (seen.clone(), usage_pct.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut s) = stream else { continue };
                let mut buf = Vec::new();
                let mut chunk = [0u8; 4096];
                let (head, body) = loop {
                    let n = s.read(&mut chunk).unwrap_or(0);
                    buf.extend_from_slice(&chunk[..n]);
                    if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        let head = String::from_utf8_lossy(&buf[..i]).to_string();
                        let len = head
                            .lines()
                            .find_map(|l| {
                                l.to_lowercase()
                                    .strip_prefix("content-length:")
                                    .map(|v| v.trim().parse::<usize>().unwrap())
                            })
                            .unwrap_or(0);
                        while buf.len() < i + 4 + len {
                            let n = s.read(&mut chunk).unwrap_or(0);
                            if n == 0 {
                                break;
                            }
                            buf.extend_from_slice(&chunk[..n]);
                        }
                        break (head, String::from_utf8_lossy(&buf[i + 4..]).to_string());
                    }
                    if n == 0 {
                        break (String::new(), String::new());
                    }
                };
                let line = head.lines().next().unwrap_or("").to_string();
                seen.lock().unwrap().push((
                    format!("{line} auth={}", head.contains("Bearer")),
                    body.clone(),
                ));
                let (status, reply) = if line.contains("/usage") {
                    let p = *usage_pct.lock().unwrap();
                    (
                        "200 OK",
                        json!({"five_hour":{"utilization":p,"resets_at":"2100-01-01T00:00:00+00:00"},
                                      "seven_day":{"utilization":10.0,"resets_at":"2100-01-02T00:00:00+00:00"}}),
                    )
                } else if body.contains("json_schema")
                    && body.contains("\"strict\":true")
                    && body.contains("REJECT-STRICT")
                {
                    (
                        "400 Bad Request",
                        json!({"error":{"message":"strict not supported"}}),
                    )
                } else {
                    (
                        "200 OK",
                        json!({"choices":[{"message":{"content":"{\"title\":\"from grok\"}"}}],
                                      "usage":{"prompt_tokens":7,"completion_tokens":3}}),
                    )
                };
                let text = reply.to_string();
                let _ = write!(s, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}", text.len());
            }
        });
    }
    std::fs::write(
        paths.home.join(".config/opencode/opencode.json"),
        json!({"provider":{"acme-litellm":{"options":{"apiKey":"sk-test-fallback","baseURL":format!("{base}/v1")}}}}).to_string(),
    )
    .unwrap();

    let cfg = Llm {
        claude_config_dir: cfgdir.display().to_string(),
        ..Llm::default()
    };
    let mut client = Client::new(&cfg, &paths);
    client.claude_bin = bin.display().to_string();
    client.usage_url = format!("{base}/usage");
    client.timeout = Duration::from_secs(10);
    let conn = almanac_core::db::open_in_memory().unwrap();
    (
        Fake {
            root,
            paths,
            seen,
            usage_pct,
            base,
        },
        client,
        conn,
    )
}

/// The endpoint and the fake `claude`'s own rate_limit_event must agree, as the real ones do.
pub fn set_usage(f: &Fake, pct: f64) {
    *f.usage_pct.lock().unwrap() = pct;
    std::fs::write(f.root.join("util"), (pct / 100.0).to_string()).unwrap();
}
