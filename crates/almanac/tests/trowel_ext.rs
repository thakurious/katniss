//! `almanac trowel-ext` against a real `almanacd` (private root, fake `claude`) and a fake `troweld`:
//! what it registers, how it answers Trowel's events, that an Inbox answer changes the data, that a streamed
//! Ask ends with validated sources, and that it exits when Trowel goes away.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use almanac_trowel::mock::MockTrowel;
use serde_json::{json, Value};

const FAKE_CLAUDE: &str = r#"#!/bin/bash
cat > /dev/null
echo '{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"You built the mandate retry flow [1]"}}}'
echo '{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":" and more [9]."}}}'
echo '{"type":"result","subtype":"success","is_error":false,"duration_ms":5,"result":"You built the mandate retry flow [1] and more [9].","usage":{"input_tokens":5,"output_tokens":7}}'
"#;

struct Root(PathBuf);

impl Root {
    fn new(name: &str) -> Self {
        let p = PathBuf::from(format!("/tmp/alme-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(p.join("run")).unwrap();
        std::fs::create_dir_all(p.join("bin")).unwrap();
        std::fs::create_dir_all(p.join("home")).unwrap();
        std::fs::create_dir_all(p.join("vault")).unwrap();
        std::fs::create_dir_all(p.join("config/almanac")).unwrap();
        std::fs::write(p.join("bin/claude"), FAKE_CLAUDE).unwrap();
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(p.join("bin/claude"), std::fs::Permissions::from_mode(0o755))
                .unwrap();
        }
        std::fs::write(
            p.join("config/almanac/config.toml"),
            format!(
                "[general]\ntimezone = \"UTC\"\n\n[llm]\nenabled = true\n\n[vault]\npath = \"{}\"\n\n\
                 [sources]\ngit = false\ngithub = false\nclaude_code_dirs = []\nopencode = false\ncursor = false\ncodex = false\n",
                p.join("vault").display()
            ),
        )
        .unwrap();
        Self(p)
    }
    fn db(&self) -> PathBuf {
        self.0.join("data/almanac/almanac.sqlite")
    }
    fn socket(&self) -> PathBuf {
        self.0.join("run/almanac/almanacd.sock")
    }
    fn command(&self, bin: &Path, trowel: &Path) -> Command {
        let mut c = Command::new(bin);
        c.env_clear()
            .env(
                "PATH",
                format!(
                    "{}:{}",
                    self.0.join("bin").display(),
                    std::env::var("PATH").unwrap_or_default()
                ),
            )
            .env("HOME", self.0.join("home"))
            .env("XDG_CONFIG_HOME", self.0.join("config"))
            .env("XDG_DATA_HOME", self.0.join("data"))
            .env("XDG_CACHE_HOME", self.0.join("cache"))
            .env("XDG_RUNTIME_DIR", self.0.join("run"))
            .env(
                "DBUS_SYSTEM_BUS_ADDRESS",
                "unix:path=/nonexistent/almanac-test-bus",
            )
            .env("TROWEL_SOCKET", trowel)
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        c
    }
}

impl Drop for Root {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Proc(Child);
impl Drop for Proc {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn almanacd_bin() -> PathBuf {
    static BUILD: std::sync::Once = std::sync::Once::new();
    BUILD.call_once(|| {
        let ok = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()))
            .args(["build", "--quiet", "-p", "almanacd"])
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        assert!(ok, "building almanacd for the test failed");
    });
    Path::new(env!("CARGO_BIN_EXE_almanac")).with_file_name("almanacd")
}

fn wait_for<T>(what: &str, secs: u64, mut f: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + Duration::from_secs(secs);
    loop {
        if let Some(v) = f() {
            return v;
        }
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(25));
    }
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

/// The database as the daemon will find it: one project with a summarised session, a feature, and an
/// Inbox question about another session.
fn seed(root: &Root) {
    std::fs::create_dir_all(root.db().parent().unwrap()).unwrap();
    let conn = almanac_core::db::open(&root.db()).unwrap();
    let t = now();
    conn.execute("INSERT INTO projects(id, key, name, excluded, created_at) VALUES(1,'github.com/o/ledger','ledger',0,0)", []).unwrap();
    conn.execute("INSERT INTO features(id, project_id, slug, title, status, first_ts, last_ts) VALUES(7,1,'mandates','PayCo mandates','active',?1,?1)", [t]).unwrap();
    let summary = json!({"title": "Mandate retry flow", "goal": "retry failed mandates", "outcome": "done",
        "what_changed": ["payco mandate retry"], "decisions": [], "follow_ups": [], "files": [], "tickets": []});
    for (id, title, s) in [
        ("claude:s1", "Mandate retry flow", Some(summary.to_string())),
        ("claude:s2", "Loose work", None),
    ] {
        conn.execute(
            "INSERT INTO sessions(id, tool, project_id, branch, title, started_at, last_at, turns, settled, summary)
             VALUES(?1,'claude',1,'ad-1-x',?2,?3,?3,3,1,?4)",
            rusqlite::params![id, title, t, s],
        )
        .unwrap();
    }
    conn.execute(
        "INSERT INTO inbox(kind, key, title, body, actions, state, created_at)
         VALUES('feature_guess','feature_guess:claude:s2','Is this part of “PayCo mandates”?',?1,'[\"yes\",\"new_feature\",\"skip\"]','open',?2)",
        rusqlite::params![
            json!({"session": "claude:s2", "feature_id": 7, "slug": "mandates", "title": "PayCo mandates"}).to_string(),
            t
        ],
    )
    .unwrap();
}

fn rows_for(m: &MockTrowel, op: &str, key: &str, val: u64) -> Option<Value> {
    m.received()
        .into_iter()
        .find(|v| v["op"] == op && v[key] == val)
}

#[test]
fn almanac_in_trowel_registers_answers_asks_and_leaves_with_trowel() {
    let root = Root::new("e2e");
    seed(&root);
    let trowel = MockTrowel::start(&root.0.join("trowel"));
    let _daemon = Proc(root.command(&almanacd_bin(), &trowel.path).spawn().unwrap());
    wait_for("almanacd's socket", 15, || {
        root.socket().exists().then_some(())
    });
    // The index job turns the summarised session into chunks within a moment.
    wait_for("the index", 20, || {
        let c = rusqlite::Connection::open(root.db()).ok()?;
        (c.query_row("SELECT count(*) FROM chunks", [], |r| r.get::<_, i64>(0))
            .ok()?
            > 0)
        .then_some(())
    });
    let mut ext = root.command(Path::new(env!("CARGO_BIN_EXE_almanac")), &trowel.path);
    ext.arg("trowel-ext");
    let mut ext = Proc(ext.spawn().unwrap());

    // 1. Registration.
    let reg = trowel
        .wait_for(Duration::from_secs(10), |v| v["op"] == "ext_register")
        .expect("ext_register");
    assert_eq!(reg["ext"], "almanac");
    assert_eq!(reg["sources"][0]["prefix"], "?");
    assert!(reg["views"]
        .as_array()
        .unwrap()
        .iter()
        .any(|v| v["id"] == "inbox"));

    // 2. "From your work" rows for typed text.
    trowel.push_event(json!({"event": "ext_query", "request_id": 11, "source_id": "memory", "text": "mandate", "deadline_ms": 120}));
    let rows = wait_for("memory rows", 10, || {
        rows_for(&trowel, "ext_rows", "request_id", 11)
    });
    assert_eq!(rows["done"], true);
    let first = &rows["rows"][0];
    assert!(
        first["id"]
            .as_str()
            .unwrap()
            .starts_with("s|session|claude:s1"),
        "{rows}"
    );

    // 3. The Memory view lists work by day, and previews an entity.
    trowel.push_event(
        json!({"event": "ext_view_open", "view_session": 5, "view_id": "memory", "params": {}}),
    );
    let view = wait_for("memory view", 10, || {
        rows_for(&trowel, "ext_view_rows", "view_session", 5)
    });
    let items = view["rows"].as_array().unwrap();
    assert!(
        items.iter().any(|r| r["id"] == "m|session|claude:s1"),
        "{view}"
    );
    assert_eq!(items[0]["group"], "Today");
    trowel.push_event(json!({"event": "ext_preview_request", "request_id": 21, "row_id": "m|session|claude:s1", "view_session": 5}));
    let prev = wait_for("a preview", 10, || {
        rows_for(&trowel, "ext_preview", "request_id", 21)
    });
    assert_eq!(prev["preview"]["type"], "markdown");
    assert!(prev["preview"]["markdown"]
        .as_str()
        .unwrap()
        .contains("Mandate retry flow"));

    // 4. The Inbox view shows the question; answering it files the session.
    trowel.push_event(
        json!({"event": "ext_view_open", "view_session": 6, "view_id": "inbox", "params": {}}),
    );
    let inbox = wait_for("inbox view", 10, || {
        rows_for(&trowel, "ext_view_rows", "view_session", 6)
    });
    let row = &inbox["rows"][0];
    assert_eq!(row["actions"][0]["id"], "yes");
    trowel.push_event(
        json!({"event": "ext_action", "row_id": row["id"], "action_id": "yes", "view_session": 6}),
    );
    wait_for("the session to be filed", 10, || {
        let c = rusqlite::Connection::open(root.db()).ok()?;
        let f: Option<i64> = c
            .query_row(
                "SELECT feature_id FROM sessions WHERE id='claude:s2'",
                [],
                |r| r.get(0),
            )
            .ok()?;
        (f == Some(7)).then_some(())
    });
    let toast = trowel
        .wait_for(Duration::from_secs(5), |v| v["op"] == "ext_toast")
        .expect("a toast");
    assert!(toast["text"].as_str().unwrap().contains("filed"), "{toast}");

    // 5. Ask: the row, the stream, the validated sources.
    trowel.push_event(json!({"event": "ext_query", "request_id": 31, "source_id": "ask", "text": "when did I build the mandate retry flow", "deadline_ms": 500}));
    let ask = wait_for("the ask row", 10, || {
        rows_for(&trowel, "ext_rows", "request_id", 31)
    });
    let row_id = ask["rows"][0]["id"].as_str().unwrap().to_string();
    assert!(row_id.starts_with("ask|when did I"), "{row_id}");
    trowel.push_event(json!({"event": "ext_preview_request", "request_id": 32, "row_id": row_id}));
    let p = wait_for("the ask preview", 10, || {
        rows_for(&trowel, "ext_preview", "request_id", 32)
    });
    assert_eq!(p["preview"]["type"], "text");
    let stream = p["preview"]["stream_id"].as_str().unwrap().to_string();
    trowel.push_event(json!({"event": "ext_action", "row_id": row_id, "action_id": "enter"}));
    let done = wait_for("the finished answer", 30, || {
        trowel.received().into_iter().find(|v| {
            v["op"] == "ext_text" && v["stream_id"] == stream.as_str() && v["done"] == true
        })
    });
    let text = done["replace"].as_str().unwrap();
    assert!(
        text.contains("You built the mandate retry flow [1] and more."),
        "{text}"
    );
    assert!(
        !text.contains("[9]"),
        "an invented source must be removed: {text}"
    );
    assert!(
        text.contains("Sources\n[1] Mandate retry flow · ledger"),
        "{text}"
    );

    // 6. Trowel goes away: the extension leaves (Trowel restarts managed ones).
    trowel.drop_clients();
    let end = Instant::now() + Duration::from_secs(5);
    while ext.0.try_wait().unwrap().is_none() {
        assert!(
            Instant::now() < end,
            "the extension should exit when Trowel closes the connection"
        );
        std::thread::sleep(Duration::from_millis(25));
    }
}
