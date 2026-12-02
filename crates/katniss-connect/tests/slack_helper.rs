//! The Slack helper (`helpers/slack_raw.py`) against a stub of `slack_mcp` (no network, no Slack session): it asks Slack
//! only to read, it sends the session's cookie to Slack's own hosts only, and a file's name can't leave its folder.

use std::path::PathBuf;
use std::process::{Command, Stdio};

use serde_json::{json, Value};

struct Fx {
    dir: PathBuf,
}

impl Fx {
    fn new(name: &str) -> Fx {
        let dir =
            std::env::temp_dir().join(format!("katniss-helper-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let pkg = dir.join("stub").join("slack_mcp");
        std::fs::create_dir_all(&pkg).unwrap();
        std::fs::write(pkg.join("__init__.py"), "").unwrap();
        std::fs::write(
            pkg.join("session.py"),
            "class SessionError(RuntimeError):\n    pass\n",
        )
        .unwrap();
        // A client that records every method it is asked for, and holds a session it must never show.
        std::fs::write(
            pkg.join("client.py"),
            format!(
                r#"import json, os
class SlackError(RuntimeError):
    pass
READ = {{"conversations.history", "conversations.replies", "files.info"}}
class SlackClient:
    def _headers(self):
        return {{"Authorization": "Bearer xoxc-SECRET", "Cookie": "d=xoxd-SECRET"}}
    def resolve_channel(self, q):
        return q
    def call(self, method, data=None):
        open({log:?}, "a").write(method + " " + json.dumps(data, sort_keys=True) + "\n")
        if method not in READ:
            raise SlackError(method + " is refused: read-only")
        msgs = json.load(open({data:?}))
        if method == "files.info":
            return {{"ok": True, "file": msgs}}
        return {{"ok": True, "messages": msgs, "response_metadata": {{}}}}
"#,
                log = dir.join("calls.log").display().to_string(),
                data = dir.join("slack.json").display().to_string()
            ),
        )
        .unwrap();
        Fx { dir }
    }

    fn slack(&self, v: Value) {
        std::fs::write(self.dir.join("slack.json"), v.to_string()).unwrap();
    }

    fn helper(&self) -> String {
        concat!(env!("CARGO_MANIFEST_DIR"), "/helpers/slack_raw.py").into()
    }

    fn run(&self, op: &str, req: Value) -> Value {
        let out = Command::new("python3")
            .arg("-c")
            .arg(format!(
                "import sys, runpy; sys.path.insert(0, {stub:?}); sys.argv = ['slack_raw.py', {op:?}]; \
                 runpy.run_path({helper:?}, run_name='__main__')",
                stub = self.dir.join("stub").display().to_string(),
                helper = self.helper(),
            ))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .and_then(|mut c| {
                use std::io::Write;
                c.stdin
                    .take()
                    .unwrap()
                    .write_all(req.to_string().as_bytes())?;
                c.wait_with_output()
            })
            .unwrap();
        serde_json::from_slice(&out.stdout)
            .unwrap_or_else(|_| panic!("no JSON answer: {}", String::from_utf8_lossy(&out.stdout)))
    }

    fn calls(&self) -> Vec<String> {
        std::fs::read_to_string(self.dir.join("calls.log"))
            .unwrap_or_default()
            .lines()
            .map(String::from)
            .collect()
    }
}

#[test]
fn it_reads_one_window_for_the_messages_and_one_thread_for_replies_and_nothing_else() {
    let fx = Fx::new("fetch");
    fx.slack(json!([
        {"ts": "10.000001", "text": "a", "blocks": [{"type": "divider"}], "reactions": [{"name": "x"}]},
        {"ts": "11.000001", "text": "b", "files": [{"id": "F1", "name": "a.png", "url_private": "https://files.slack.com/x", "thumb_64": "no"}]},
        {"ts": "99.000001", "text": "not asked for"}]));
    let v = fx.run(
        "fetch",
        json!({"channel": "D1", "items": [
            {"ts": "10.000001", "thread_ts": null}, {"ts": "11.000001", "thread_ts": "11.000001"},
            {"ts": "12.000001", "thread_ts": "9.000001"}]}),
    );
    let m = &v["messages"];
    assert_eq!(m["10.000001"]["blocks"][0]["type"], "divider");
    assert_eq!(m["11.000001"]["files"][0]["id"], "F1");
    assert!(
        m["11.000001"]["files"][0].get("thumb_64").is_none(),
        "only the useful fields are kept"
    );
    assert!(m["10.000001"].get("reactions").is_none());
    assert!(m.get("99.000001").is_none(), "only what was asked for");
    let calls = fx.calls();
    assert_eq!(calls.len(), 2, "{calls:?}");
    assert!(calls[0].starts_with("conversations.history "), "{calls:?}");
    assert!(
        calls[0].contains(r#""oldest": "10.000001""#)
            && calls[0].contains(r#""latest": "11.000001""#),
        "{calls:?}"
    );
    assert!(
        calls[1].starts_with("conversations.replies ") && calls[1].contains(r#""ts": "9.000001""#),
        "{calls:?}"
    );
}

#[test]
fn the_session_goes_only_to_slack_over_https_and_never_into_the_answer() {
    let fx = Fx::new("hosts");
    let files: Vec<Value> = [
        "https://evil.example/files/x.png",
        "http://files.slack.com/x.png",
        "https://slack.com.evil.example/x.png",
        "https://files.slack.com.evil.example/x.png",
        "file:///etc/passwd",
    ]
    .iter()
    .enumerate()
    .map(|(i, u)| json!({"id": format!("F{i}"), "name": "x.png", "url": u}))
    .collect();
    let out = fx.dir.join("out");
    let v = fx.run(
        "download",
        json!({"dir": out, "max_bytes": 1000, "files": files}),
    );
    for i in 0..5 {
        let e = v["files"][format!("F{i}")]["error"]
            .as_str()
            .unwrap_or_default();
        assert!(e.contains("not a Slack file address"), "F{i}: {v}");
    }
    assert!(!v.to_string().contains("SECRET"));
    let leftovers: Vec<_> = std::fs::read_dir(&out).unwrap().flatten().collect();
    assert!(
        leftovers.is_empty(),
        "nothing written for a refused address"
    );
}

#[test]
fn an_unknown_op_is_an_error_not_a_call() {
    let fx = Fx::new("op");
    let v = fx.run("post", json!({"channel": "D1", "text": "hi"}));
    assert_eq!(v["ok"], false);
    assert!(fx.calls().is_empty());
}

#[test]
fn a_file_name_cannot_leave_its_folder() {
    let fx = Fx::new("names");
    let out = Command::new("python3")
        .arg("-c")
        .arg(format!(
            "import sys, runpy, json; sys.path.insert(0, {stub:?}); \
             m = runpy.run_path({helper:?}); \
             print(json.dumps([m['safe_name'](n) for n in ['../../etc/passwd', 'Screenshot 2026-12-01 at 1.21.35\u{202f}PM.png', '', '..', 'a/b\\\\c.txt']]))",
            stub = fx.dir.join("stub").display().to_string(),
            helper = fx.helper(),
        ))
        .output()
        .unwrap();
    let names: Vec<String> = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(names[0], "passwd");
    assert_eq!(names[1], "Screenshot 2026-12-01 at 1.21.35_PM.png");
    assert_eq!(names[2], "file");
    assert_eq!(names[3], "file");
    assert!(
        names.iter().all(|n| !n.contains('/') && n != ".."),
        "{names:?}"
    );
}

#[test]
fn a_file_is_looked_up_by_id_with_the_messages_it_was_shared_in_and_nothing_else_is_asked() {
    let fx = Fx::new("info");
    fx.slack(json!({"id": "F1", "name": "a.pdf", "mimetype": "application/pdf", "size": 12,
        "url_private_download": "https://files.slack.com/files-pri/T-F1/download/a.pdf", "thumb_360": "no",
        "shares": {"private": {"D1": [{"ts": "10.000001", "thread_ts": "9.000001"}]},
                   "public": {"C1": [{"ts": "11.000001"}]}}}));
    let v = fx.run("info", json!({"file": "F1"}));
    assert_eq!(v["file"]["name"], "a.pdf");
    assert!(
        v["file"].get("thumb_360").is_none(),
        "only the useful fields are kept"
    );
    assert_eq!(v["shares"].as_array().unwrap().len(), 2);
    assert!(v["shares"]
        .as_array()
        .unwrap()
        .iter()
        .any(|s| s["channel"] == "D1" && s["ts"] == "10.000001" && s["thread_ts"] == "9.000001"));
    assert_eq!(fx.calls(), vec![r#"files.info {"file": "F1"}"#.to_string()]);
    // The id is cleaned: nothing but letters and digits reaches Slack.
    fx.run("info", json!({"file": "F1&token=x"}));
    assert_eq!(fx.calls()[1], r#"files.info {"file": "F1tokenx"}"#);
}

#[test]
fn the_token_verdict_comes_from_slacks_scope_header_or_a_probe() {
    let fx = Fx::new("verdict");
    let out = Command::new("python3")
        .arg("-c")
        .arg(format!(
            "import sys, runpy, json; sys.path.insert(0, {stub:?}); m = runpy.run_path({helper:?}); v = m['scope_verdict']; \
             print(json.dumps([v('channels:history, files:read', None), v('channels:history', 'ratelimited'), v(None, None), \
             v(None, 'missing_scope'), v(None, 'ratelimited'), v('apps,client,identify,post,read', None), \
             v('channels:history', 'missing_scope')]))",
            stub = fx.dir.join("stub").display().to_string(),
            helper = fx.helper(),
        ))
        .output()
        .unwrap();
    let v: Vec<Value> = serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&out.stderr)));
    assert_eq!(v[0]["files_read"], true);
    assert_eq!(v[0]["scopes"], json!(["channels:history", "files:read"]));
    assert_eq!(
        v[1]["files_read"], false,
        "a scope list without files:read, the probe inconclusive"
    );
    assert_eq!(
        v[2]["files_read"], true,
        "a desktop session sends no list; the probe worked"
    );
    assert_eq!(v[3]["files_read"], false);
    assert_eq!(
        v[4]["files_read"],
        Value::Null,
        "an unrelated error says nothing"
    );
}
