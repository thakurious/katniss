//! `katniss panel-ext` against a real `katnissd` (private root, fake `claude`) and a fake `katniss-paneld`:
//! what it registers, how it answers Katniss's events, that an Inbox answer changes the data, that a streamed
//! Ask ends with validated sources, and that it exits when Katniss goes away.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use katniss_panel_link::mock::MockPanel;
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
        std::fs::create_dir_all(p.join("config/katniss")).unwrap();
        std::fs::write(p.join("bin/claude"), FAKE_CLAUDE).unwrap();
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(p.join("bin/claude"), std::fs::Permissions::from_mode(0o755))
                .unwrap();
        }
        std::fs::write(
            p.join("config/katniss/config.toml"),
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
        self.0.join("data/katniss/katniss.sqlite")
    }
    fn socket(&self) -> PathBuf {
        self.0.join("run/katniss/katnissd.sock")
    }
    fn command(&self, bin: &Path, panel: &Path) -> Command {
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
                "unix:path=/nonexistent/katniss-test-bus",
            )
            .env("KATNISS_PANEL_SOCKET", panel)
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

fn katnissd_bin() -> PathBuf {
    static BUILD: std::sync::Once = std::sync::Once::new();
    BUILD.call_once(|| {
        let ok = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()))
            .args(["build", "--quiet", "-p", "katnissd"])
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        assert!(ok, "building katnissd for the test failed");
    });
    Path::new(env!("CARGO_BIN_EXE_katniss")).with_file_name("katnissd")
}

fn wait_for<T>(what: &str, secs: u64, f: impl FnMut() -> Option<T>) -> T {
    wait_for_every(
        what,
        Duration::from_secs(secs),
        Duration::from_millis(25),
        f,
    )
}

/// For the waits that depend on the daemon's own work (the first index, a file watcher's tick): a loaded
/// machine can take far longer than the usual budget, so wait up to 90 s, polling every 100 ms, which
/// still returns the moment the condition holds.
fn wait_for_loaded<T>(what: &str, f: impl FnMut() -> Option<T>) -> T {
    wait_for_every(what, Duration::from_secs(90), Duration::from_millis(100), f)
}

fn wait_for_every<T>(
    what: &str,
    budget: Duration,
    poll: Duration,
    mut f: impl FnMut() -> Option<T>,
) -> T {
    let end = Instant::now() + budget;
    loop {
        if let Some(v) = f() {
            return v;
        }
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(poll);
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
    let conn = katniss_core::db::open(&root.db()).unwrap();
    let t = now();
    conn.execute("INSERT INTO projects(id, key, name, excluded, created_at) VALUES(1,'github.com/o/ledger','ledger',0,0)", []).unwrap();
    conn.execute("INSERT INTO features(id, project_id, slug, title, status, first_ts, last_ts) VALUES(7,1,'mandates','PayCo mandates','active',?1,?1)", [t]).unwrap();
    let summary = json!({"title": "Mandate retry flow", "goal": "retry failed mandates", "outcome": "done",
        "what_changed": ["payco mandate retry"], "decisions": [], "files": [], "tickets": [],
        "follow_ups": ["Confirm the midnight schedule is really on"]});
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

/// The design system's row rules (`~/Projects/panel/design/system/01-anatomy.md`, ListItem; `06-views-katniss.md`) over
/// every row Katniss sent in a test: one line, at most two accessories, and the fields Katniss formats (subtitle,
/// accessories) never carry a raw ISO date (`2026-11-25`) — dates are words ("Today", "Tue 24 Nov"). Titles are
/// the person's own text (a note or commit title may contain a date), so they are not checked.
fn rows_follow_the_design_system(m: &MockPanel) {
    fn has_iso_date(s: &str) -> bool {
        let b = s.as_bytes();
        b.windows(10).enumerate().any(|(i, w)| {
            let digits = |r: std::ops::Range<usize>| r.into_iter().all(|k| w[k].is_ascii_digit());
            digits(0..4)
                && w[4] == b'-'
                && digits(5..7)
                && w[7] == b'-'
                && digits(8..10)
                && (i == 0 || !b[i - 1].is_ascii_digit())
                && b.get(i + 10).is_none_or(|c| !c.is_ascii_digit())
        })
    }
    let mut seen = 0;
    for msg in m.received().iter().filter(|v| v["op"] == "ext_view_rows") {
        for row in msg["rows"].as_array().into_iter().flatten() {
            seen += 1;
            let acc = row["accessories"].as_array().cloned().unwrap_or_default();
            assert!(acc.len() <= 2, "a row has at most two accessories: {row}");
            let mut formatted: Vec<String> =
                vec![row["subtitle"].as_str().unwrap_or("").to_string()];
            formatted.push(row["accessory"].as_str().unwrap_or("").to_string());
            for a in &acc {
                for k in ["tag", "text"] {
                    if let Some(s) = a[k].as_str() {
                        formatted.push(s.to_string());
                    }
                }
            }
            for f in formatted {
                assert!(
                    !has_iso_date(&f),
                    "dates on a row are words, not ISO: {f:?} in {row}"
                );
            }
        }
    }
    assert!(seen > 0 || m.received().iter().all(|v| v["op"] != "ext_view_rows"));
}

fn rows_for(m: &MockPanel, op: &str, key: &str, val: u64) -> Option<Value> {
    m.received()
        .into_iter()
        .find(|v| v["op"] == op && v[key] == val)
}

#[test]
fn katniss_in_panel_registers_answers_asks_and_leaves_with_panel() {
    let root = Root::new("e2e");
    seed(&root);
    let panel = MockPanel::start(&root.0.join("katniss-panel"));
    let _daemon = Proc(root.command(&katnissd_bin(), &panel.path).spawn().unwrap());
    wait_for("katnissd's socket", 15, || {
        root.socket().exists().then_some(())
    });
    // The index job turns the summarised session into chunks within a moment.
    wait_for_loaded("the index", || {
        let c = rusqlite::Connection::open(root.db()).ok()?;
        (c.query_row("SELECT count(*) FROM chunks", [], |r| r.get::<_, i64>(0))
            .ok()?
            > 0)
        .then_some(())
    });
    let mut ext = root.command(Path::new(env!("CARGO_BIN_EXE_katniss")), &panel.path);
    ext.arg("panel-ext");
    let mut ext = Proc(ext.spawn().unwrap());

    // 1. Registration.
    let reg = panel
        .wait_for(Duration::from_secs(10), |v| v["op"] == "ext_register")
        .expect("ext_register");
    assert_eq!(reg["ext"], "katniss");
    assert_eq!(reg["commands"][0]["opens_view"], "ask");
    assert!(reg["views"]
        .as_array()
        .unwrap()
        .iter()
        .any(|v| v["id"] == "inbox"));

    // 2. "From your work" rows for typed text.
    panel.push_event(json!({"event": "ext_query", "request_id": 11, "source_id": "memory", "text": "mandate", "deadline_ms": 120}));
    let rows = wait_for("memory rows", 10, || {
        rows_for(&panel, "ext_rows", "request_id", 11)
    });
    assert_eq!(rows["done"], true);
    let first = &rows["rows"][0];
    assert!(
        first["id"]
            .as_str()
            .unwrap()
            .starts_with("hit|session|claude:s1"),
        "{rows}"
    );
    // Its preview is the session's own (a hit's id once began like a setting's, `s|`, and previewed as
    // "This setting is gone").
    panel.push_event(
        json!({"event": "ext_preview_request", "request_id": 12, "row_id": first["id"]}),
    );
    let hp = wait_for("a hit's preview", 10, || {
        rows_for(&panel, "ext_preview", "request_id", 12)
    });
    assert_eq!(hp["preview"]["title"], "Mandate retry flow", "{hp}");
    assert!(!hp.to_string().contains("setting"), "{hp}");

    // 3. The Memory view lists work by day, and previews an entity.
    panel.push_event(
        json!({"event": "ext_view_open", "view_session": 5, "view_id": "memory", "params": {}}),
    );
    let view = wait_for("memory view", 10, || {
        rows_for(&panel, "ext_view_rows", "view_session", 5)
    });
    let items = view["rows"].as_array().unwrap();
    assert!(
        items.iter().any(|r| r["id"] == "m|session|claude:s1"),
        "{view}"
    );
    assert_eq!(items[0]["group"], "Today");
    panel.push_event(json!({"event": "ext_preview_request", "request_id": 21, "row_id": "m|session|claude:s1", "view_session": 5}));
    let prev = wait_for("a preview", 10, || {
        rows_for(&panel, "ext_preview", "request_id", 21)
    });
    assert_eq!(prev["preview"]["type"], "markdown");
    // The title is drawn above the note; the note's text follows.
    assert_eq!(prev["preview"]["title"], "Mandate retry flow");
    assert!(prev["preview"]["markdown"]
        .as_str()
        .unwrap()
        .contains("retry failed mandates"));
    // A feature with no note yet (the Features chip): its title and facts, never "Can't read this … (not_found)".
    // The daemon regroups features as it learns, so the one previewed is the one the chip lists.
    panel.push_event(
        json!({"event": "ext_view_query", "view_session": 5, "text": "", "filter": "feature"}),
    );
    let feature = wait_for("the Features chip", 10, || {
        panel.received().into_iter().rev().find_map(|v| {
            (v["op"] == "ext_view_rows" && v["view_session"] == 5)
                .then(|| v["rows"][0].clone())
                .filter(|r| {
                    r["id"]
                        .as_str()
                        .is_some_and(|i| i.starts_with("m|feature|"))
                })
        })
    });
    panel.push_event(json!({"event": "ext_preview_request", "request_id": 22, "row_id": feature["id"], "view_session": 5}));
    let fp = wait_for("a feature's preview", 10, || {
        rows_for(&panel, "ext_preview", "request_id", 22)
    });
    assert_eq!(fp["preview"]["title"], feature["title"], "{fp}");
    assert!(
        fp["preview"]["properties"].to_string().contains("ledger"),
        "{fp}"
    );
    assert!(!fp.to_string().contains("not_found"), "{fp}");

    // 4. The Inbox view shows the question; answering it files the session.
    panel.push_event(
        json!({"event": "ext_view_open", "view_session": 6, "view_id": "inbox", "params": {}}),
    );
    let inbox = wait_for("inbox view", 10, || {
        rows_for(&panel, "ext_view_rows", "view_session", 6)
    });
    let row = &inbox["rows"][0];
    assert_eq!(row["actions"][0]["id"], "yes");
    panel.push_event(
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
    let toast = panel
        .wait_for(Duration::from_secs(5), |v| v["op"] == "ext_toast")
        .expect("a toast");
    assert!(toast["text"].as_str().unwrap().contains("filed"), "{toast}");

    // 5. Ask is a view (Katniss closes its panel after a main-list action): the question row, the stream, and
    // after the answer the same view lists the sources and the preview becomes Markdown.
    panel.push_event(
        json!({"event": "ext_view_open", "view_session": 7, "view_id": "ask", "params": {}}),
    );
    wait_for("the ask view", 10, || {
        rows_for(&panel, "ext_view_rows", "view_session", 7)
    });
    panel.push_event(json!({"event": "ext_view_query", "view_session": 7, "text": "when did I build the mandate retry flow", "filter": ""}));
    let row_id = wait_for("the question row", 10, || {
        panel.received().into_iter().rev().find_map(|v| {
            (v["op"] == "ext_view_rows" && v["view_session"] == 7)
                .then(|| v["rows"].as_array().cloned().unwrap_or_default())
                .and_then(|rows| {
                    rows.into_iter().find(|r| {
                        r["id"]
                            .as_str()
                            .is_some_and(|i| i.starts_with("ask|when did I"))
                    })
                })
        })
    })["id"]
        .as_str()
        .unwrap()
        .to_string();
    panel.push_event(
        json!({"event": "ext_preview_request", "request_id": 32, "row_id": row_id, "view_session": 7}),
    );
    let p = wait_for("the ask preview", 10, || {
        rows_for(&panel, "ext_preview", "request_id", 32)
    });
    assert_eq!(p["preview"]["type"], "markdown");
    assert!(p["preview"]["markdown"]
        .as_str()
        .unwrap()
        .contains("Press **↵**"));
    panel.push_event(
        json!({"event": "ext_action", "row_id": row_id, "action_id": "ask", "view_session": 7}),
    );
    // The finished answer: a stream that ends, then the list with sources.
    wait_for("the stream to end", 30, || {
        panel
            .received()
            .into_iter()
            .find(|v| v["op"] == "ext_text" && v["done"] == true)
    });
    let streamed: String = panel
        .received()
        .iter()
        .filter(|v| v["op"] == "ext_text")
        .filter_map(|v| v["replace"].as_str().map(str::to_string))
        .collect::<Vec<_>>()
        .join("|");
    // Katniss renders the stream itself: it stays Markdown, with the citation as written.
    assert!(
        streamed.contains("You built the mandate retry flow [1]"),
        "the stream keeps its [n]: {streamed}"
    );
    let with_sources = wait_for("the sources", 10, || {
        panel.received().into_iter().rev().find(|v| {
            v["op"] == "ext_view_rows"
                && v["view_session"] == 7
                && v["rows"]
                    .as_array()
                    .is_some_and(|r| r.iter().any(|x| x["group"] == "Sources"))
        })
    });
    let rows = with_sources["rows"].as_array().unwrap();
    let src = rows.iter().find(|r| r["group"] == "Sources").unwrap();
    assert!(
        src["title"]
            .as_str()
            .unwrap()
            .starts_with("¹ Mandate retry flow"),
        "{src}"
    );
    assert!(!rows
        .iter()
        .any(|r| r["title"].as_str().is_some_and(|t| t.contains("[9]"))));
    panel.push_event(
        json!({"event": "ext_preview_request", "request_id": 33, "row_id": row_id, "view_session": 7}),
    );
    let p = wait_for("the answer preview", 10, || {
        rows_for(&panel, "ext_preview", "request_id", 33)
    });
    assert_eq!(p["preview"]["type"], "markdown");
    let md = p["preview"]["markdown"].as_str().unwrap();
    assert!(
        md.starts_with("You built the mandate retry flow [1] and more."),
        "the question is not repeated and [1] stays a citation: {md}"
    );
    assert!(
        md.contains("\n\n## Sources\n\n- [1] Mandate retry flow"),
        "{md}"
    );
    assert!(!md.contains("[9]") && !md.contains('\u{a0}'), "{md}");
    // It is kept: a later, empty Ask view lists it under "Earlier".
    panel.push_event(
        json!({"event": "ext_view_open", "view_session": 8, "view_id": "ask", "params": {}}),
    );
    let earlier = wait_for("earlier questions", 10, || {
        rows_for(&panel, "ext_view_rows", "view_session", 8)
    });
    assert!(earlier["rows"].as_array().unwrap().iter().any(
        |r| r["group"] == "Earlier" && r["title"] == "when did I build the mandate retry flow"
    ));

    // 7. Todos: the view, `+ text` with a date word, done, edit through the form, and Todos.md in the vault.
    panel.push_event(
        json!({"event": "ext_view_open", "view_session": 9, "view_id": "todos", "params": {}}),
    );
    let first = wait_for("the todos view", 10, || {
        rows_for(&panel, "ext_view_rows", "view_session", 9)
    });
    assert_eq!(first["rows"][0]["id"], "new", "{first}");
    panel.push_event(json!({"event": "ext_view_query", "view_session": 9, "text": "+ call the accountant AD-77 fri", "filter": ""}));
    let add_row = wait_for("the add row", 10, || {
        panel.received().into_iter().rev().find_map(|v| {
            (v["op"] == "ext_view_rows" && v["view_session"] == 9)
                .then(|| v["rows"][0].clone())
                .filter(|r| r["id"].as_str().is_some_and(|i| i.starts_with("add|")))
        })
    });
    assert_eq!(
        add_row["accessories"].as_array().unwrap().len(),
        1,
        "the date it understood is the one tag: {add_row}"
    );
    assert_eq!(add_row["accessories"][0]["tone"], "accent");
    assert_eq!(add_row["glyph"]["kind"], "dashed");
    panel.push_event(json!({"event": "ext_action", "row_id": add_row["id"], "action_id": "add", "view_session": 9}));
    let todo_id = wait_for("the todo", 10, || {
        let c = rusqlite::Connection::open(root.db()).ok()?;
        c.query_row(
            "SELECT id FROM todos WHERE text = 'call the accountant AD-77' AND due IS NOT NULL AND jira = 'AD-77'",
            [],
            |r| r.get::<_, i64>(0),
        )
        .ok()
    });
    let toast = panel
        .wait_for(Duration::from_secs(5), |v| {
            v["op"] == "ext_toast" && v["action"]["id"] == "undo"
        })
        .expect("an Undo toast");
    assert_eq!(toast["action"]["keys"], "ctrl+z");
    let cleared = wait_for("the field to clear", 10, || {
        panel
            .received()
            .into_iter()
            .find(|v| v["op"] == "ext_view_rows" && v["clear_query"] == true)
    });
    assert_eq!(cleared["view_session"], 9);
    // Undo takes the todo back (and Katniss's button sends ext_action with row_id "toast").
    panel.push_event(json!({"event": "ext_action", "row_id": "toast", "action_id": "undo"}));
    wait_for("the add to be undone", 10, || {
        let c = rusqlite::Connection::open(root.db()).ok()?;
        let s: String = c
            .query_row("SELECT status FROM todos WHERE id=?1", [todo_id], |r| {
                r.get(0)
            })
            .ok()?;
        (s == "dropped").then_some(())
    });
    // Back on the list for the rest (the tick below).
    let c0 = rusqlite::Connection::open(root.db()).unwrap();
    c0.execute(
        "UPDATE todos SET status='open', updated_at=updated_at+1 WHERE id=?1",
        [todo_id],
    )
    .unwrap();
    // It is in the vault's Todos.md within seconds, and ticking it there reaches the database.
    let todos_md = root.0.join("vault/Katniss/Todos.md");
    wait_for("Todos.md", 10, || {
        std::fs::read_to_string(&todos_md)
            .ok()
            .filter(|t| t.contains("call the accountant AD-77"))
    });
    let ticked = std::fs::read_to_string(&todos_md)
        .unwrap()
        .replace("- [ ] call the accountant", "- [x] call the accountant");
    std::fs::write(&todos_md, ticked).unwrap();
    wait_for_loaded("the tick to reach the database", || {
        let c = rusqlite::Connection::open(root.db()).ok()?;
        let s: String = c
            .query_row("SELECT status FROM todos WHERE id=?1", [todo_id], |r| {
                r.get(0)
            })
            .ok()?;
        (s == "done").then_some(())
    });
    // Back to open from Katniss (the Done list's ↵), then edit through the form.
    panel.push_event(json!({"event": "ext_action", "row_id": format!("t|{todo_id}"), "action_id": "reopen", "view_session": 9}));
    wait_for("reopened", 10, || {
        let c = rusqlite::Connection::open(root.db()).ok()?;
        let s: String = c
            .query_row("SELECT status FROM todos WHERE id=?1", [todo_id], |r| {
                r.get(0)
            })
            .ok()?;
        (s == "open").then_some(())
    });
    panel.push_event(json!({"event": "ext_action", "row_id": format!("t|{todo_id}"), "action_id": "edit", "view_session": 9}));
    std::thread::sleep(Duration::from_millis(300));
    panel.push_event(json!({"event": "ext_preview_request", "request_id": 41, "row_id": format!("t|{todo_id}"), "view_session": 9}));
    let form = wait_for("the edit form", 10, || {
        rows_for(&panel, "ext_preview", "request_id", 41)
    });
    assert_eq!(form["preview"]["type"], "form");
    assert_eq!(
        form["preview"]["fields"][0]["value"],
        "call the accountant AD-77"
    );
    panel.push_event(json!({"event": "ext_action", "row_id": format!("t|{todo_id}"), "action_id": "save", "view_session": 9,
        "form": {"text": "call the accountant about tax", "due": "2026-12-04", "owner": "", "project": "1", "jira": "AD-77", "notes": "ask for the form"}}));
    wait_for("the edit", 10, || {
        let c = rusqlite::Connection::open(root.db()).ok()?;
        c.query_row(
            "SELECT 1 FROM todos WHERE id=?1 AND text='call the accountant about tax' AND due='2026-12-04' AND project_id=1 AND notes='ask for the form'",
            [todo_id],
            |r| r.get::<_, i64>(0),
        )
        .ok()
    });
    // A suggestion from a session's follow-up is offered, and accepting it puts it on the list.
    let c = rusqlite::Connection::open(root.db()).unwrap();
    let sug = wait_for("a suggestion", 20, || {
        c.query_row(
            "SELECT id FROM todos WHERE status='suggested' AND text LIKE 'Confirm the midnight%'",
            [],
            |r| r.get::<_, i64>(0),
        )
        .ok()
    });
    panel.push_event(json!({"event": "ext_action", "row_id": format!("t|{sug}"), "action_id": "accept", "view_session": 9}));
    wait_for("the suggestion to be accepted", 10, || {
        c.query_row(
            "SELECT 1 FROM todos WHERE id=?1 AND status='open'",
            [sug],
            |r| r.get::<_, i64>(0),
        )
        .ok()
    });

    // 5b. The Meetings view: a finished meeting with its notes, and one that stopped at transcribing.
    let t = now();
    c.execute(
        "INSERT INTO meetings(id, title, started_at, ended_at, state, notes, attendees, language)
         VALUES('done1', 'Weekly sync', ?1, ?2, 'done', ?3, '[]', 'en')",
        rusqlite::params![
            t - 3000,
            t - 600,
            json!({"summary": ["We settled the release date."], "decisions": [{"text": "Ship on Friday", "at": "00:10"}],
                   "action_items": [], "open_questions": [], "topics": [], "features_mentioned": [], "people": [], "language_mix": "en"})
            .to_string()
        ],
    )
    .unwrap();
    c.execute(
        "INSERT INTO segments(meeting_id, track, start_ms, end_ms, speaker, raw) VALUES('done1','them',1000,3000,'Them','we ship on friday')",
        [],
    )
    .unwrap();
    c.execute(
        "INSERT INTO meetings(id, title, started_at, ended_at, state, failed_step, error, audio_dir)
         VALUES('bad1', 'Call 10:00', ?1, ?2, 'failed', 'transcribing', 'whisper exited', '/nonexistent')",
        rusqlite::params![t - 9000, t - 8000],
    )
    .unwrap();
    panel.push_event(
        json!({"event": "ext_view_open", "view_session": 10, "view_id": "meetings", "params": {}}),
    );
    let mv = wait_for("meetings view", 10, || {
        rows_for(&panel, "ext_view_rows", "view_session", 10)
    });
    let ids: Vec<&str> = mv["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|r| r["id"].as_str())
        .collect();
    assert_eq!(ids, ["mt|done1", "mt|bad1"], "{mv}");
    assert_eq!(mv["rows"][0]["group"], "Today");
    assert_eq!(
        mv["rows"][1]["accessories"][0]["text"],
        "Stopped at transcribing"
    );
    assert_eq!(mv["counts"]["failed"], 1);
    panel.push_event(json!({"event": "ext_preview_request", "request_id": 50, "row_id": "mt|done1", "view_session": 10}));
    let mp = wait_for("a meeting preview", 10, || {
        rows_for(&panel, "ext_preview", "request_id", 50)
    });
    let md = mp["preview"]["markdown"].as_str().unwrap();
    assert!(
        md.contains("## Summary\n\n- We settled the release date.")
            && md.contains("## Transcript\n\n**Them** · 00:01 — we ship on friday"),
        "{md}"
    );
    // Clean Markdown for Katniss's renderer: no quotes, callouts or indented lines.
    for line in md.lines() {
        assert!(
            !line.starts_with(' ') && !line.starts_with('>'),
            "{line:?} in {md}"
        );
    }
    assert_eq!(mp["preview"]["title"], "Weekly sync");
    panel.push_event(json!({"event": "ext_action", "row_id": "mt|bad1", "action_id": "retry", "view_session": 10}));
    wait_for("the retry to be queued", 10, || {
        c.query_row("SELECT 1 FROM jobs WHERE key='transcribe:bad1'", [], |r| {
            r.get::<_, i64>(0)
        })
        .ok()
    });

    // 5c. The review: the Island asks for it, then names, a note and the proposed tasks are dealt with.
    for n in 0..2 {
        c.execute(
            "INSERT INTO todos(text, owner, status, source_kind, source_id, source_label, notes, created_at, updated_at)
             VALUES(?1,'me','suggested','meeting',?2,'from Weekly sync','In the meeting at 01:00: “I will do it”',?3,?3)",
            rusqlite::params![format!("Send the mapping {n}"), format!("done1:{n}"), t],
        )
        .unwrap();
    }
    let notice = wait_for("the Island's review notice", 25, || {
        panel
            .received()
            .into_iter()
            .find(|v| v["op"] == "island_post" && v["activity"]["id"] == "katniss-review")
    });
    assert_eq!(
        notice["activity"]["actions"][0]["opens"]["params"]["review"],
        "done1"
    );
    // It waits for the person: the Island keeps it beside her face until Review or Later is pressed, never on a short
    // ttl, and it can be put off.
    assert_eq!(notice["activity"]["needs_you"], true, "{notice}");
    assert!(notice["activity"].get("ttl").is_none(), "{notice}");
    assert_eq!(
        notice["activity"]["actions"][1]["id"], "dismiss",
        "{notice}"
    );
    assert!(
        notice["activity"]["subtitle"]
            .as_str()
            .unwrap()
            .contains("2 tasks for you"),
        "{notice}"
    );
    // The button opens the Meetings view in review mode: Katniss passes `params` to the extension.
    panel.push_event(json!({"event": "ext_view_open", "view_session": 11, "view_id": "meetings", "params": {"review": "done1"}}));
    let rv = wait_for("the review rows", 10, || {
        rows_for(&panel, "ext_view_rows", "view_session", 11)
    });
    let ids: Vec<String> = rv["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["id"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(ids.len(), 7, "{ids:?}");
    assert_eq!(
        (
            ids[0].as_str(),
            ids[1].as_str(),
            ids[4].as_str(),
            ids[5].as_str(),
            ids[6].as_str()
        ),
        ("mr|done1", "mn|done1", "ma|done1", "md|done1", "mf|done1")
    );
    assert!(ids[2].starts_with("t|") && ids[3].starts_with("t|"));
    assert_eq!(rv["rows"][0]["accessories"][0]["text"], "Names needed");
    panel.push_event(json!({"event": "ext_preview_request", "request_id": 60, "row_id": "mr|done1", "view_session": 11}));
    let form = wait_for("the details form", 10, || {
        rows_for(&panel, "ext_preview", "request_id", 60)
    });
    assert_eq!(form["preview"]["type"], "form");
    assert_eq!(form["preview"]["fields"][0]["id"], "attendees");
    assert_eq!(
        form["preview"]["fields"][0]["kind"], "tags",
        "names are picked from a saved list"
    );
    assert_eq!(
        form["preview"]["fields"][1]["value"], "We settled the release date.",
        "the note starts as a short summary"
    );
    // Every review row answers its preview, even the ones with nothing to fill in (Katniss waits on a skeleton until
    // an answer comes).
    for (rid, row) in [
        (61, "ma|done1"),
        (62, "md|done1"),
        (63, "mf|done1"),
        (64, "zz|nothing"),
    ] {
        panel.push_event(json!({"event": "ext_preview_request", "request_id": rid, "row_id": row, "view_session": 11}));
        let p = wait_for(row, 10, || {
            rows_for(&panel, "ext_preview", "request_id", rid)
        });
        assert_eq!(p["preview"]["type"], "markdown", "{p}");
    }
    let add = rows_for(&panel, "ext_preview", "request_id", 61).unwrap();
    assert!(
        add["preview"]["markdown"]
            .as_str()
            .unwrap()
            .contains("Send the mapping"),
        "{add}"
    );
    panel.push_event(json!({"event": "ext_action", "row_id": "mr|done1", "action_id": "save-details", "view_session": 11,
        "form": {"attendees": ["Sasha", "Mara"], "description": "Release planning for Ledger", "title": "Release sync"}}));
    wait_for("the details to be saved", 10, || {
        c.query_row(
            "SELECT 1 FROM meetings WHERE id='done1' AND attendees='[\"Sasha\",\"Mara\"]' AND description='Release planning for Ledger' AND title='Release sync'",
            [], |r| r.get::<_, i64>(0),
        ).ok()
    });
    // One task is accepted on its own, the other discarded with the bulk row.
    panel.push_event(
        json!({"event": "ext_action", "row_id": ids[2], "action_id": "accept", "view_session": 11}),
    );
    wait_for("a task to be added", 10, || {
        c.query_row(
            "SELECT 1 FROM todos WHERE status='open' AND source_id LIKE 'done1:%'",
            [],
            |r| r.get::<_, i64>(0),
        )
        .ok()
    });
    panel.push_event(json!({"event": "ext_action", "row_id": "md|done1", "action_id": "drop_all", "view_session": 11}));
    wait_for("the rest to be discarded", 10, || {
        let n: i64 = c
            .query_row(
                "SELECT count(*) FROM todos WHERE status='suggested' AND source_id LIKE 'done1:%'",
                [],
                |r| r.get(0),
            )
            .ok()?;
        (n == 0).then_some(())
    });
    // Names saved and every task answered: the review completes by itself, the Island lets go, the list shows it done.
    wait_for("the review to complete", 10, || {
        c.query_row(
            "SELECT 1 FROM meetings WHERE id='done1' AND reviewed_at IS NOT NULL",
            [],
            |r| r.get::<_, i64>(0),
        )
        .ok()
    });
    wait_for("the Island notice to go", 25, || {
        panel
            .received()
            .into_iter()
            .rev()
            .find(|v| v["op"] == "island_dismiss" && v["activity_id"] == "katniss-review")
    });
    let again = {
        panel.push_event(json!({"event": "ext_view_open", "view_session": 12, "view_id": "meetings", "params": {}}));
        wait_for("the list", 10, || {
            rows_for(&panel, "ext_view_rows", "view_session", 12)
        })
    };
    let done_row = again["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == "mt|done1")
        .unwrap()
        .clone();
    assert!(
        !done_row["accessories"].to_string().contains("Needs review"),
        "{done_row}"
    );
    // Reopening the reviewed meeting to edit it ("Edit names, note and tasks") pushes the review rows, and they stay
    // until "Done reviewing" (it used to bounce straight back to the list with "Review complete").
    let latest = |m: &MockPanel| {
        m.received()
            .into_iter()
            .rev()
            .find(|v| v["op"] == "ext_view_rows" && v["view_session"] == 12)
    };
    std::thread::sleep(Duration::from_millis(400));
    panel.push_event(json!({"event": "ext_action", "row_id": "mt|done1", "action_id": "review", "view_session": 12}));
    wait_for("the review rows after review", 10, || {
        latest(&panel).filter(|v| v["rows"][0]["id"] == "mr|done1")
    });
    std::thread::sleep(Duration::from_millis(600));
    let edit = latest(&panel).unwrap();
    assert_eq!(
        edit["rows"][0]["id"], "mr|done1",
        "still the review: {edit}"
    );
    assert!(
        edit["status"].as_str().unwrap_or("").starts_with("Review"),
        "{edit}"
    );
    panel.push_event(json!({"event": "ext_action", "row_id": "mf|done1", "action_id": "finish", "view_session": 12}));
    wait_for("the list after Done reviewing", 10, || {
        latest(&panel).filter(|v| v["rows"][0]["id"] == "mt|done1")
    });
    // The saved names are offered next time.
    let names: String = c
        .query_row("SELECT group_concat(name) FROM people", [], |r| r.get(0))
        .unwrap();
    assert!(
        names.contains("Sasha") && names.contains("Mara"),
        "{names}"
    );
    // The names and the note are searchable: the index has them within a moment.
    wait_for("the meeting's chunks to carry the names", 40, || {
        c.query_row(
            "SELECT 1 FROM chunks WHERE entity_type='meeting' AND entity_id='done1'
               AND text LIKE '%Meeting with Sasha, Mara%' AND text LIKE '%Release planning for Ledger%'",
            [],
            |r| r.get::<_, i64>(0),
        )
        .ok()
    });

    // 5d. Voices: the review offers each voice told apart, and naming one labels its lines and remembers the person.
    c.execute(
        "INSERT INTO meetings(id, title, started_at, ended_at, state, notes) VALUES('spk1','Call with voices',?1,?2,'done',?3)",
        rusqlite::params![t - 2000, t - 500, json!({"summary": ["x"], "decisions": [], "action_items": [], "open_questions": [], "topics": [], "features_mentioned": [], "language_mix": "en"}).to_string()],
    )
    .unwrap();
    let e = |v: f32| -> Vec<u8> { [v, 0.0f32].iter().flat_map(|f| f.to_le_bytes()).collect() };
    for (idx, secs, vec) in [(0, 300.0, e(1.0)), (1, 80.0, e(0.0))] {
        c.execute(
            "INSERT INTO meeting_speakers(meeting_id, idx, seconds, embedding) VALUES('spk1', ?1, ?2, ?3)",
            rusqlite::params![idx, secs, vec],
        )
        .unwrap();
    }
    c.execute("INSERT INTO segments(meeting_id, track, start_ms, end_ms, speaker, raw) VALUES('spk1','them',1000,3000,'Speaker 1','we ship on friday')", []).unwrap();
    c.execute("INSERT INTO segments(meeting_id, track, start_ms, end_ms, speaker, raw) VALUES('spk1','them',4000,6000,'Speaker 2','ok')", []).unwrap();
    panel.push_event(json!({"event": "ext_view_open", "view_session": 13, "view_id": "meetings", "params": {"review": "spk1"}}));
    let sv = wait_for("the review with voices", 10, || {
        rows_for(&panel, "ext_view_rows", "view_session", 13)
    });
    let ids: Vec<&str> = sv["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|r| r["id"].as_str())
        .collect();
    assert_eq!(
        &ids[..4],
        ["mr|spk1", "mn|spk1", "ms|spk1|0", "ms|spk1|1"],
        "{ids:?}"
    );
    assert_eq!(sv["rows"][2]["subtitle"], "5 min · “we ship on friday”");
    panel.push_event(json!({"event": "ext_preview_request", "request_id": 70, "row_id": "ms|spk1|0", "view_session": 13}));
    let vf = wait_for("the voice form", 10, || {
        rows_for(&panel, "ext_preview", "request_id", 70)
    });
    assert_eq!(
        (
            vf["preview"]["type"].clone(),
            vf["preview"]["fields"][0]["kind"].clone()
        ),
        (json!("form"), json!("tags"))
    );
    assert_eq!(
        vf["preview"]["fields"][1]["value"], "00:01  Speaker 1: we ship on friday",
        "what the voice said, to tell who it is"
    );
    panel.push_event(json!({"event": "ext_action", "row_id": "ms|spk1|0", "action_id": "save-speaker", "view_session": 13, "form": {"who": ["Sasha"]}}));
    wait_for("the voice to be named", 10, || {
        c.query_row(
            "SELECT 1 FROM segments WHERE meeting_id='spk1' AND speaker='Sasha'",
            [],
            |r| r.get::<_, i64>(0),
        )
        .ok()
    });
    wait_for("the voiceprint to be remembered", 10, || {
        c.query_row(
            "SELECT 1 FROM speakers WHERE name='Sasha' AND voiceprint IS NOT NULL",
            [],
            |r| r.get::<_, i64>(0),
        )
        .ok()
    });

    // 5e. Time on a todo (D22): the timer from the Todos view, a note on stopping, typed time, the Work log, the Island.
    let tid = format!("t|{todo_id}");
    panel.push_event(
        json!({"event": "ext_action", "row_id": tid, "action_id": "timer", "view_session": 9}),
    );
    wait_for("the timer to start", 10, || {
        c.query_row(
            "SELECT 1 FROM time_entries WHERE todo_id=?1 AND source='timer' AND ended_at IS NULL",
            [todo_id],
            |r| r.get::<_, i64>(0),
        )
        .ok()
    });
    wait_for("the Island's timer", 10, || {
        panel
            .received()
            .into_iter()
            .find(|v| v["op"] == "island_post" && v["activity"]["id"] == "katniss-timer")
    });
    // The row says it is being timed, and offers to stop it.
    panel.push_event(
        json!({"event": "ext_view_query", "view_session": 9, "text": "", "filter": "open"}),
    );
    std::thread::sleep(Duration::from_millis(500));
    let tv = panel
        .received()
        .into_iter()
        .rev()
        .find(|v| v["op"] == "ext_view_rows" && v["view_session"] == 9)
        .unwrap();
    let row = tv["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == tid)
        .unwrap()
        .clone();
    // The running timer is the row's one tag ("● 00:00"), and the glyph says it is in progress.
    assert_eq!(row["accessories"].as_array().unwrap().len(), 1, "{row}");
    assert!(
        row["accessories"][0]["text"]
            .as_str()
            .unwrap()
            .starts_with("● "),
        "{row}"
    );
    assert_eq!(
        row["glyph"],
        json!({"kind": "half", "tone": "info"}),
        "{row}"
    );
    assert!(
        row["actions"].to_string().contains("Stop the timer"),
        "{row}"
    );
    // Stopping asks what was done first; backdate the start so the entry is long enough to keep.
    c.execute(
        "UPDATE time_entries SET started_at=started_at-600 WHERE ended_at IS NULL",
        [],
    )
    .unwrap();
    panel.push_event(
        json!({"event": "ext_action", "row_id": tid, "action_id": "timer", "view_session": 9}),
    );
    std::thread::sleep(Duration::from_millis(300));
    panel.push_event(
        json!({"event": "ext_preview_request", "request_id": 80, "row_id": tid, "view_session": 9}),
    );
    let sf = wait_for("the stop form", 10, || {
        rows_for(&panel, "ext_preview", "request_id", 80)
    });
    assert_eq!(sf["preview"]["submit"]["id"], "stop-save");
    panel.push_event(
        json!({"event": "ext_action", "row_id": tid, "action_id": "stop-save", "view_session": 9,
        "form": {"note": "read the tax form"}}),
    );
    wait_for("the entry with its note", 10, || {
        c.query_row(
            "SELECT seconds FROM time_entries WHERE todo_id=?1 AND source='timer' AND note='read the tax form' AND seconds>=600",
            [todo_id],
            |r| r.get::<_, i64>(0),
        )
        .ok()
    });
    // Time typed by hand.
    panel.push_event(
        json!({"event": "ext_action", "row_id": tid, "action_id": "log-time", "view_session": 9}),
    );
    std::thread::sleep(Duration::from_millis(300));
    panel.push_event(
        json!({"event": "ext_preview_request", "request_id": 81, "row_id": tid, "view_session": 9}),
    );
    let lf = wait_for("the log-time form", 10, || {
        rows_for(&panel, "ext_preview", "request_id", 81)
    });
    assert_eq!(lf["preview"]["fields"][0]["id"], "duration");
    panel.push_event(
        json!({"event": "ext_action", "row_id": tid, "action_id": "log-save", "view_session": 9,
        "form": {"duration": "1h 15m", "day": "", "note": "call with the accountant"}}),
    );
    wait_for("the typed entry", 10, || {
        c.query_row(
            "SELECT 1 FROM time_entries WHERE todo_id=?1 AND source='manual' AND seconds=4500",
            [todo_id],
            |r| r.get::<_, i64>(0),
        )
        .ok()
    });
    // The Work log lists both under today, with the day's total.
    panel.push_event(
        json!({"event": "ext_view_open", "view_session": 14, "view_id": "worklog", "params": {}}),
    );
    let wv = wait_for("the Work log", 10, || {
        rows_for(&panel, "ext_view_rows", "view_session", 14)
    });
    let wrows = wv["rows"].as_array().unwrap();
    assert_eq!(wrows.len(), 2, "{wv}");
    assert!(
        wrows[0]["group"]
            .as_str()
            .unwrap()
            .starts_with("Today · 1 h 25 m"),
        "{wv}"
    );
    let typed = wrows
        .iter()
        .find(|r| r["keywords"] == json!(["call with the accountant"]))
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    // Edit an entry through its form, then delete it.
    panel.push_event(
        json!({"event": "ext_action", "row_id": typed, "action_id": "edit", "view_session": 14}),
    );
    std::thread::sleep(Duration::from_millis(300));
    panel.push_event(json!({"event": "ext_preview_request", "request_id": 82, "row_id": typed, "view_session": 14}));
    let ef = wait_for("the entry form", 10, || {
        rows_for(&panel, "ext_preview", "request_id", 82)
    });
    assert_eq!(ef["preview"]["fields"][0]["value"], "1h 15m");
    panel.push_event(json!({"event": "ext_action", "row_id": typed, "action_id": "entry-save", "view_session": 14,
        "form": {"duration": "2h", "day": "", "note": "call and paperwork"}}));
    wait_for("the entry to change", 10, || {
        c.query_row(
            "SELECT 1 FROM time_entries WHERE source='manual' AND seconds=7200 AND note='call and paperwork'",
            [],
            |r| r.get::<_, i64>(0),
        )
        .ok()
    });
    panel.push_event(
        json!({"event": "ext_action", "row_id": typed, "action_id": "delete", "view_session": 14}),
    );
    wait_for("the entry to go", 10, || {
        let n: i64 = c
            .query_row(
                "SELECT count(*) FROM time_entries WHERE source='manual'",
                [],
                |r| r.get(0),
            )
            .ok()?;
        (n == 0).then_some(())
    });
    // The Island's Stop button stops a timer too, and offers a note.
    panel.push_event(
        json!({"event": "ext_action", "row_id": tid, "action_id": "timer", "view_session": 9}),
    );
    wait_for("the second timer", 10, || {
        c.query_row(
            "SELECT 1 FROM time_entries WHERE ended_at IS NULL AND source='timer'",
            [],
            |r| r.get::<_, i64>(0),
        )
        .ok()
    });
    c.execute(
        "UPDATE time_entries SET started_at=started_at-300 WHERE ended_at IS NULL",
        [],
    )
    .unwrap();
    panel.push_event(
        json!({"event": "island_action", "activity_id": "katniss-timer", "action": "stop"}),
    );
    let logged = wait_for("the Island's logged notice", 10, || {
        panel
            .received()
            .into_iter()
            .find(|v| v["op"] == "island_post" && v["activity"]["id"] == "katniss-timer-logged")
    });
    assert_eq!(
        logged["activity"]["actions"][0]["opens"]["view_id"],
        "worklog"
    );
    assert!(
        logged["activity"]["title"]
            .as_str()
            .unwrap()
            .contains("5 m logged"),
        "{logged}"
    );

    // 6. Katniss goes away: the extension leaves (Katniss restarts managed ones).
    panel.drop_clients();
    let end = Instant::now() + Duration::from_secs(5);
    while ext.0.try_wait().unwrap().is_none() {
        assert!(
            Instant::now() < end,
            "the extension should exit when Katniss closes the connection"
        );
        std::thread::sleep(Duration::from_millis(25));
    }
    rows_follow_the_design_system(&panel);
}

#[test]
fn what_she_has_learned_is_a_settings_page_keep_forget_and_undo_are_her_learn_op() {
    let root = Root::new("learned");
    seed(&root);
    let panel = MockPanel::start(&root.0.join("katniss-panel"));
    let _daemon = Proc(root.command(&katnissd_bin(), &panel.path).spawn().unwrap());
    wait_for("katnissd's socket", 15, || {
        root.socket().exists().then_some(())
    });
    let mut ext = root.command(Path::new(env!("CARGO_BIN_EXE_katniss")), &panel.path);
    ext.arg("panel-ext");
    let _ext = Proc(ext.spawn().unwrap());
    let reg = panel
        .wait_for(Duration::from_secs(10), |v| v["op"] == "ext_register")
        .expect("ext_register");
    let settings = reg["views"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["id"] == "settings")
        .unwrap();
    assert!(settings["chips"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c["id"] == "learned" && c["label"] == "What she's learned"));
    assert_eq!(
        settings["empty"]["by_chip"]["learned"]["title"],
        "Nothing she's learned matches"
    );

    // Two lessons she proposed: a default waiting for the person's yes, an alias already in use.
    let db = rusqlite::Connection::open(root.db()).unwrap();
    for (kind, text, scope, state, source) in [
        (
            "default",
            "New tickets get 3 points.",
            "capability:jira:create",
            "candidate",
            "observed",
        ),
        (
            "alias",
            "When you hear \"Mitrang\", the person means \"Mikrank\".",
            "global",
            "active",
            "observed",
        ),
    ] {
        db.execute(
            "INSERT INTO lessons(kind, text, scope, state, risk, source, created_at, updated_at)
             VALUES(?1, ?2, ?3, ?4, 'low', ?5, 1, 1)",
            rusqlite::params![kind, text, scope, state, source],
        )
        .unwrap();
    }
    panel.push_event(
        json!({"event": "ext_view_open", "view_session": 30, "view_id": "settings", "params": {}}),
    );
    panel.push_event(
        json!({"event": "ext_view_query", "view_session": 30, "text": "", "filter": "learned"}),
    );
    let rows = wait_for("the lessons page", 10, || {
        panel.received().into_iter().rev().find(|v| {
            v["op"] == "ext_view_rows"
                && v["view_session"] == 30
                && v["rows"]
                    .as_array()
                    .is_some_and(|r| r.iter().any(|x| x["id"] == "kl|status"))
        })
    });
    let ids: Vec<&str> = rows["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        ids,
        ["kl|status", "kl|1", "kl|2"],
        "the status row, what waits, what is in use"
    );
    let waiting = &rows["rows"][1];
    assert_eq!(waiting["group"], "Waiting for your yes");
    assert_eq!(waiting["glyph"]["kind"], "dashed");
    assert_eq!(waiting["actions"][0]["id"], "keep");
    assert_eq!(rows["rows"][0]["actions"][0]["id"], "pause");

    // The detail comes from the daemon's `show`: the sentence and where it came from.
    panel.push_event(json!({"event": "ext_preview_request", "request_id": 301, "row_id": "kl|1", "view_session": 30}));
    let p = wait_for("the lesson's detail", 10, || {
        rows_for(&panel, "ext_preview", "request_id", 301)
    });
    let md = p["preview"]["markdown"].as_str().unwrap();
    assert!(md.starts_with("New tickets get 3 points."), "{md}");

    // Keep makes it active (her `learn` op); forget has an Undo that brings it back.
    panel.push_event(
        json!({"event": "ext_action", "row_id": "kl|1", "action_id": "keep", "view_session": 30}),
    );
    wait_for("keep", 10, || {
        let n: String = db
            .query_row("SELECT state FROM lessons WHERE id=1", [], |r| r.get(0))
            .ok()?;
        (n == "active").then_some(())
    });
    panel.push_event(
        json!({"event": "ext_action", "row_id": "kl|2", "action_id": "forget", "view_session": 30}),
    );
    let t = toast_with(&panel, "orgot");
    assert_eq!(t["action"]["id"], "undo", "forgetting can be undone: {t}");
    assert_eq!(
        db.query_row::<String, _, _>("SELECT state FROM lessons WHERE id=2", [], |r| r.get(0))
            .unwrap(),
        "retired"
    );
    panel.push_event(json!({"event": "ext_action", "row_id": "toast", "action_id": "undo"}));
    wait_for("the undo", 10, || {
        let n: String = db
            .query_row("SELECT state FROM lessons WHERE id=2", [], |r| r.get(0))
            .ok()?;
        (n == "active").then_some(())
    });
    // Pausing is her op too, and undoable.
    panel.push_event(json!({"event": "ext_action", "row_id": "kl|status", "action_id": "pause", "view_session": 30}));
    wait_for("pause", 10, || {
        let v: String = db
            .query_row("SELECT value FROM meta WHERE key='learn.paused'", [], |r| {
                r.get(0)
            })
            .ok()?;
        v.contains("all").then_some(())
    });
    rows_follow_the_design_system(&panel);
}

const FAKE_OPENCODE: &str = r#"#!/bin/bash
cat > /dev/null
echo '{"type":"step_start","part":{}}'
echo '{"type":"text","part":{"text":"{\"ok\":true,\"answer\":\"From opencode, the backup turned primary [1].\"}"}}'
echo '{"type":"step_finish","part":{"tokens":{"input":30,"output":9,"cache":{"read":0,"write":0}}}}'
"#;

const STRUCTURED_CLAUDE: &str = r#"#!/bin/bash
cat > /dev/null
echo '{"type":"result","subtype":"success","is_error":false,"duration_ms":5,"structured_output":{"ok":true},"usage":{"input_tokens":5,"output_tokens":2}}'
"#;

fn install_bin(root: &Root, name: &str, body: &str) {
    use std::os::unix::fs::PermissionsExt;
    let p = root.0.join("bin").join(name);
    std::fs::write(&p, body).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn usage_rows(root: &Root) -> Vec<(String, String, bool)> {
    let c = rusqlite::Connection::open(root.db()).unwrap();
    let mut s = c
        // The daemon's own background summaries also use the model; the test follows its own calls.
        .prepare("SELECT purpose, provider, ok FROM llm_usage WHERE purpose IN ('settings-test', 'ask') ORDER BY id")
        .unwrap();
    s.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn toast_with(m: &MockPanel, needle: &str) -> Value {
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        let toasts: Vec<Value> = m
            .received()
            .into_iter()
            .filter(|v| v["op"] == "ext_toast")
            .collect();
        if let Some(t) = toasts
            .iter()
            .find(|v| v["text"].as_str().is_some_and(|t| t.contains(needle)))
        {
            return t.clone();
        }
        assert!(
            Instant::now() < end,
            "no toast saying {needle:?}; toasts so far: {:?}",
            toasts.iter().map(|t| t["text"].clone()).collect::<Vec<_>>()
        );
        std::thread::sleep(Duration::from_millis(25));
    }
}

#[test]
fn settings_change_the_agents_and_the_next_job_follows_without_a_restart() {
    let root = Root::new("settings");
    seed(&root);
    // A provider with no endpoint of its own: opencode is reached through `opencode run`.
    std::fs::create_dir_all(root.0.join("home/.config/opencode")).unwrap();
    std::fs::write(
        root.0.join("home/.config/opencode/opencode.json"),
        json!({"provider": {"bedrock": {"models": {}}}}).to_string(),
    )
    .unwrap();
    install_bin(&root, "opencode", FAKE_OPENCODE);
    let config_before = std::fs::read_to_string(root.0.join("config/katniss/config.toml")).unwrap();
    let panel = MockPanel::start(&root.0.join("katniss-panel"));
    let _daemon = Proc(root.command(&katnissd_bin(), &panel.path).spawn().unwrap());
    wait_for("katnissd's socket", 15, || {
        root.socket().exists().then_some(())
    });
    wait_for_loaded("the index", || {
        let c = rusqlite::Connection::open(root.db()).ok()?;
        (c.query_row("SELECT count(*) FROM chunks", [], |r| r.get::<_, i64>(0))
            .ok()?
            > 0)
        .then_some(())
    });
    let mut ext = root.command(Path::new(env!("CARGO_BIN_EXE_katniss")), &panel.path);
    ext.arg("panel-ext");
    let _ext = Proc(ext.spawn().unwrap());
    let reg = panel
        .wait_for(Duration::from_secs(10), |v| v["op"] == "ext_register")
        .expect("ext_register");
    assert!(reg["commands"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c["name"] == "Agents and integrations" && c["opens_view"] == "settings"));

    // The Agents chip lists the primary (Claude by default) and the backup.
    panel.push_event(
        json!({"event": "ext_view_open", "view_session": 20, "view_id": "settings", "params": {}}),
    );
    let v = wait_for("the settings rows", 10, || {
        rows_for(&panel, "ext_view_rows", "view_session", 20)
    });
    let rows = v["rows"].as_array().unwrap();
    assert_eq!(rows[0]["id"], "s|llm.primary");
    assert_eq!(rows[0]["accessories"][0]["text"], "claude-code");
    assert_eq!(rows[1]["accessories"][0]["text"], "opencode");

    // ↵ opens the form with the choices; saving the other agent as primary swaps the pair.
    panel.push_event(json!({"event": "ext_action", "row_id": "s|llm.primary", "action_id": "edit", "view_session": 20}));
    std::thread::sleep(Duration::from_millis(300));
    panel.push_event(json!({"event": "ext_preview_request", "request_id": 90, "row_id": "s|llm.primary", "view_session": 20}));
    let form = wait_for("the setting's form", 10, || {
        rows_for(&panel, "ext_preview", "request_id", 90)
    });
    assert_eq!(form["preview"]["type"], "form", "{form}");
    assert_eq!(form["preview"]["fields"][0]["kind"], "choice");
    // A refused value says why and saves nothing.
    panel.push_event(json!({"event": "ext_action", "row_id": "s|llm.bulk_max_utilization", "action_id": "set-save",
        "view_session": 20, "form": {"value": "60"}}));
    toast_with(&panel, "fractions");
    assert!(!root.0.join("config/katniss/settings.toml").exists());

    panel.push_event(
        json!({"event": "ext_action", "row_id": "s|llm.primary", "action_id": "set-save",
        "view_session": 20, "form": {"value": "opencode"}}),
    );
    toast_with(&panel, "traded places");
    let overlay = std::fs::read_to_string(root.0.join("config/katniss/settings.toml")).unwrap();
    assert!(
        overlay.contains("primary = \"opencode\"") && overlay.contains("backup = \"claude-code\""),
        "{overlay}"
    );
    assert_eq!(
        std::fs::read_to_string(root.0.join("config/katniss/config.toml")).unwrap(),
        config_before,
        "config.toml is never rewritten"
    );
    // opencode now means the `bedrock` provider through `opencode run`.
    for (key, value) in [
        ("llm.fallback.opencode_provider", "bedrock"),
        ("llm.fallback.model", "nova-pro"),
    ] {
        panel.push_event(
            json!({"event": "ext_action", "row_id": format!("s|{key}"), "action_id": "set-save",
            "view_session": 20, "form": {"value": value}}),
        );
    }
    wait_for("both opencode settings", 10, || {
        std::fs::read_to_string(root.0.join("config/katniss/settings.toml"))
            .ok()
            .filter(|t| t.contains("bedrock") && t.contains("nova-pro"))
    });

    // Test buttons: one real (fake) call each, to that agent only.
    panel.push_event(json!({"event": "ext_action", "row_id": "s|llm.primary", "action_id": "test", "view_session": 20}));
    toast_with(&panel, "opencode answered");
    install_bin(&root, "claude", STRUCTURED_CLAUDE);
    panel.push_event(json!({"event": "ext_action", "row_id": "s|llm.backup", "action_id": "test", "view_session": 20}));
    toast_with(&panel, "claude-code answered");
    assert_eq!(
        usage_rows(&root),
        vec![
            ("settings-test".to_string(), "opencode".to_string(), true),
            ("settings-test".to_string(), "claude".to_string(), true)
        ]
    );

    // The next job goes to the new primary, with no restart: an Ask is answered by opencode.
    let out = root
        .command(Path::new(env!("CARGO_BIN_EXE_katniss")), &panel.path)
        .args(["ask", "mandate retry"])
        .stdout(Stdio::piped())
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("the backup turned primary"), "{text}");
    assert_eq!(
        usage_rows(&root).last().unwrap(),
        &("ask".to_string(), "opencode".to_string(), true)
    );

    // The Usage chip counts the calls, and Reset goes back to config.toml.
    panel.push_event(
        json!({"event": "ext_view_query", "view_session": 20, "text": "", "filter": "usage"}),
    );
    let u = wait_for("usage rows", 10, || {
        panel.received().into_iter().rev().find(|v| {
            v["op"] == "ext_view_rows"
                && v["view_session"] == 20
                && v["rows"]
                    .as_array()
                    .is_some_and(|r| r.iter().any(|x| x["title"] == "opencode run"))
        })
    });
    assert!(
        u["rows"]
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x["title"] == "Claude Code"),
        "{u}"
    );
    panel.push_event(json!({"event": "ext_action", "row_id": "s|llm.fallback.model", "action_id": "reset", "view_session": 20}));
    toast_with(&panel, "Back to config.toml");
    let overlay = std::fs::read_to_string(root.0.join("config/katniss/settings.toml")).unwrap();
    assert!(
        !overlay.contains("nova-pro") && overlay.contains("bedrock"),
        "{overlay}"
    );
    rows_follow_the_design_system(&panel);
}

#[test]
fn integrations_cards_a_jira_todo_and_a_mail_preview_that_waits_for_enter() {
    use katniss_connect::fake::Server;
    let root = Root::new("integrations");
    seed(&root);
    // A fake Jira with one assigned issue; the credentials file points at it.
    let jira = Server::start(|m, p, _| {
        match (m, p.split('?').next().unwrap()) {
        ("GET", "/rest/api/3/myself") => (200, json!({"accountId": "me1", "displayName": "Me"}).to_string()),
        ("POST", "/rest/api/3/search/jql") => (
            200,
            json!({"issues": [{"key": "AD-9", "fields": {"summary": "Wire the fake", "status": {"name": "In Progress", "statusCategory": {"key": "indeterminate"}},
                "issuetype": {"name": "Task"}, "project": {"key": "AD"}}}], "isLast": true})
            .to_string(),
        ),
        ("GET", p) if p.ends_with("/worklog") => (200, json!({"worklogs": []}).to_string()),
        _ => (404, "{}".into()),
    }
    });
    let creds = root.0.join("home/jira.json");
    std::fs::write(
        &creds,
        json!({"host": jira.base, "email": "me@x.com", "api_token": "TOK"}).to_string(),
    )
    .unwrap();
    let cfg_path = root.0.join("config/katniss/config.toml");
    let mut cfg = std::fs::read_to_string(&cfg_path).unwrap();
    cfg.push_str(&format!(
        "\n[jira]\nenabled = true\ncredentials = \"{}\"\n\n[gmail]\ncompose = true\n",
        creds.display()
    ));
    std::fs::write(&cfg_path, cfg).unwrap();

    let panel = MockPanel::start(&root.0.join("katniss-panel"));
    let _daemon = Proc(root.command(&katnissd_bin(), &panel.path).spawn().unwrap());
    wait_for("katnissd's socket", 15, || {
        root.socket().exists().then_some(())
    });
    let mut ext = root.command(Path::new(env!("CARGO_BIN_EXE_katniss")), &panel.path);
    ext.arg("panel-ext");
    let _ext = Proc(ext.spawn().unwrap());
    let reg = panel
        .wait_for(Duration::from_secs(10), |v| v["op"] == "ext_register")
        .expect("ext_register");
    assert!(reg["commands"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c["name"] == "Compose mail" && c["opens_view"] == "mail"));

    // The issue became one todo with no model in the loop, and the Jira card says it read.
    wait_for("the Jira todo", 40, || {
        let c = rusqlite::Connection::open(root.db()).ok()?;
        let n: i64 = c
            .query_row(
                "SELECT count(*) FROM todos WHERE source_kind='jira' AND jira='AD-9'",
                [],
                |r| r.get(0),
            )
            .ok()?;
        (n == 1).then_some(())
    });
    panel.push_event(
        json!({"event": "ext_view_open", "view_session": 30, "view_id": "settings", "params": {}}),
    );
    panel.push_event(json!({"event": "ext_view_query", "view_session": 30, "text": "", "filter": "integrations"}));
    let v = wait_for("the integration cards", 10, || {
        panel.received().into_iter().rev().find(|v| {
            v["op"] == "ext_view_rows"
                && v["view_session"] == 30
                && v["rows"]
                    .as_array()
                    .is_some_and(|r| r.iter().any(|x| x["id"] == "ig|jira"))
        })
    });
    let ids: Vec<&str> = v["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["id"].as_str().unwrap())
        .collect();
    assert_eq!(&ids[..3], ["ig|jira", "ig|slack", "ig|gmail"], "{ids:?}");
    assert!(
        ids.contains(&"s|jira.write_back") && ids.contains(&"s|gmail.compose"),
        "the switches follow the cards"
    );
    let jira_card = &v["rows"][0];
    assert_eq!(
        jira_card["accessories"][0],
        json!({"text": "On", "tone": "ok"})
    );
    assert!(
        jira_card["subtitle"]
            .as_str()
            .unwrap()
            .starts_with("last read"),
        "{jira_card}"
    );

    // Writing a mail: the form, then a preview that waits. Nothing is sent by showing it.
    panel.push_event(
        json!({"event": "ext_view_open", "view_session": 31, "view_id": "mail", "params": {}}),
    );
    panel.push_event(json!({"event": "ext_preview_request", "request_id": 91, "row_id": "mc|new", "view_session": 31}));
    let form = wait_for("the composer", 10, || {
        rows_for(&panel, "ext_preview", "request_id", 91)
    });
    assert_eq!(form["preview"]["type"], "form");
    assert_eq!(form["preview"]["submit"]["id"], "compose-preview");
    panel.push_event(json!({"event": "ext_action", "row_id": "mc|new", "action_id": "compose-preview", "view_session": 31,
        "form": {"to": "pia@acme.com", "cc": "", "subject": "Contract", "body": "Hi Pia,\nSigned copy tomorrow.", "mode": "send"}}));
    toast_with(&panel, "exactly what will go out");
    let (id, state): (i64, String) = wait_for("the pending action", 10, || {
        let c = rusqlite::Connection::open(root.db()).ok()?;
        c.query_row(
            "SELECT id, state FROM pending_actions WHERE kind='mail_send'",
            [],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)),
        )
        .ok()
    });
    assert_eq!(state, "pending");
    panel.push_event(json!({"event": "ext_preview_request", "request_id": 92, "row_id": format!("pa|{id}"), "view_session": 31}));
    let p = wait_for("the pending preview", 10, || {
        rows_for(&panel, "ext_preview", "request_id", 92)
    });
    assert!(
        p["preview"]["markdown"]
            .as_str()
            .unwrap()
            .contains("Signed copy tomorrow."),
        "{p}"
    );
    // The Inbox carries it too, with send and discard.
    let c = rusqlite::Connection::open(root.db()).unwrap();
    let actions: String = c
        .query_row(
            "SELECT actions FROM inbox WHERE key=?1",
            [format!("action:{id}")],
            |r| r.get(0),
        )
        .unwrap();
    assert!(actions.contains("send") && actions.contains("discard"));
    // Throwing it away sends nothing and closes the Inbox item.
    panel.push_event(json!({"event": "ext_action", "row_id": format!("pa|{id}"), "action_id": "discard", "view_session": 31}));
    toast_with(&panel, "Thrown away");
    let state: String = c
        .query_row("SELECT state FROM pending_actions WHERE id=?1", [id], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(state, "discarded");
    let inbox: String = c
        .query_row(
            "SELECT state FROM inbox WHERE key=?1",
            [format!("action:{id}")],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(inbox, "dismissed");
    assert_eq!(
        jira.count("POST /rest/api/3/issue"),
        0,
        "reading Jira never wrote to it"
    );
    rows_follow_the_design_system(&panel);
}

/// One `katniss mcp` process speaking JSON-RPC over pipes.
struct McpSession {
    child: Child,
    stdin: std::process::ChildStdin,
    out: std::io::BufReader<std::process::ChildStdout>,
    next: u64,
}

impl McpSession {
    fn start(root: &Root, panel: &Path) -> Self {
        let mut c = root.command(Path::new(env!("CARGO_BIN_EXE_katniss")), panel);
        c.arg("mcp").stdin(Stdio::piped()).stdout(Stdio::piped());
        let mut child = c.spawn().unwrap();
        let stdin = child.stdin.take().unwrap();
        let out = std::io::BufReader::new(child.stdout.take().unwrap());
        Self {
            child,
            stdin,
            out,
            next: 1,
        }
    }
    fn rpc(&mut self, method: &str, params: Value) -> Value {
        use std::io::{BufRead, Write};
        let id = self.next;
        self.next += 1;
        writeln!(
            self.stdin,
            "{}",
            json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})
        )
        .unwrap();
        let mut line = String::new();
        self.out.read_line(&mut line).unwrap();
        let v: Value =
            serde_json::from_str(&line).unwrap_or_else(|e| panic!("not JSON ({e}): {line:?}"));
        assert_eq!(v["id"], id);
        v
    }
    /// The structured result of a tool call, or the error text.
    fn tool(&mut self, name: &str, args: Value) -> Result<Value, String> {
        let r = self.rpc("tools/call", json!({"name": name, "arguments": args}));
        let res = &r["result"];
        if res["isError"] == true {
            return Err(res["content"][0]["text"].as_str().unwrap_or("").to_string());
        }
        assert!(r["error"].is_null(), "{r}");
        Ok(res["structuredContent"].clone())
    }
}

impl Drop for McpSession {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// A raw agent-scope connection to the daemon, as a program that skipped the MCP would make.
fn raw_agent_call(root: &Root, op: &str, params: Value) -> Value {
    use std::io::{BufRead, Write};
    let mut s = std::os::unix::net::UnixStream::connect(root.socket()).unwrap();
    let mut r = std::io::BufReader::new(s.try_clone().unwrap());
    let mut send = |v: Value| -> Value {
        writeln!(s, "{v}").unwrap();
        let mut l = String::new();
        r.read_line(&mut l).unwrap();
        serde_json::from_str(&l).unwrap()
    };
    assert_eq!(
        send(
            json!({"id": 1, "op": "hello", "protocol": katniss_core::proto::PROTOCOL, "scope": "agent", "client": "raw"})
        )["ok"],
        true
    );
    let mut req = params;
    req["id"] = json!(2);
    req["op"] = json!(op);
    send(req)
}

#[test]
fn any_agent_can_read_everything_through_the_mcp_and_can_only_ask_for_what_needs_the_person() {
    let root = Root::new("mcp");
    seed(&root);
    {
        let c = rusqlite::Connection::open(root.db()).unwrap();
        let t = now();
        c.execute("INSERT INTO selections(integration, kind, ref, label, created_at) VALUES('slack','channel','C1','#dev',1)", []).unwrap();
        c.execute(
            "INSERT INTO slack_messages(channel_id, ts, ts_s, channel_name, channel_kind, user_name, text, permalink, mentions_me, created_at)
             VALUES('C1','1.1',?1,'dev','public','Pia','can you review the mandate PR?','https://x.slack.com/p1',1,1)",
            [t],
        ).unwrap();
        c.execute(
            "INSERT INTO gmail_messages(id, thread_id, ts, from_addr, from_name, subject, snippet, body, verdict, reason, url, created_at)
             VALUES('g1','t1',?1,'p@acme.com','Pia','Contract','sign it','Please sign the contract. key sk-ant-api03-abcdefghijklmnopqrstuvwx','important','deadline','https://mail.google.com/t1',1)",
            [t],
        ).unwrap();
        c.execute("INSERT INTO jira_issues(key, summary, status, status_category, project, in_queue, url, seen_at) VALUES('AD-9','Wire the thing','In Progress','indeterminate','AD',1,'https://j/browse/AD-9',1)", []).unwrap();
    }
    let cfg_path = root.0.join("config/katniss/config.toml");
    let mut cfg = std::fs::read_to_string(&cfg_path).unwrap();
    cfg.push_str("\n[gmail]\ncompose = true\n");
    std::fs::write(&cfg_path, cfg).unwrap();
    let panel = MockPanel::start(&root.0.join("katniss-panel"));
    let _daemon = Proc(root.command(&katnissd_bin(), &panel.path).spawn().unwrap());
    wait_for("katnissd's socket", 15, || {
        root.socket().exists().then_some(())
    });
    wait_for_loaded("the index", || {
        let c = rusqlite::Connection::open(root.db()).ok()?;
        (c.query_row("SELECT count(*) FROM chunks", [], |r| r.get::<_, i64>(0))
            .ok()?
            > 0)
        .then_some(())
    });

    let mut m = McpSession::start(&root, &panel.path);
    let init = m.rpc("initialize", json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "test-agent", "version": "1"}}));
    assert_eq!(init["result"]["serverInfo"]["name"], "katniss");
    let tools = m.rpc("tools/list", json!({}));
    let names: Vec<&str> = tools["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    for want in [
        "search_memory",
        "project_context",
        "add_todo",
        "search_slack",
        "search_mail",
        "compose_mail",
        "list_jira_issues",
        "get_day",
    ] {
        assert!(names.contains(&want), "{want} missing from {names:?}");
    }

    // Memory: found by words, read in full, the day, the status.
    let hits = m
        .tool(
            "search_memory",
            json!({"query": "mandate retry", "since": "today"}),
        )
        .unwrap();
    assert!(!hits["hits"].as_array().unwrap().is_empty(), "{hits}");
    let turns = m.tool("get_session_turns", json!({"session": "claude:s1"}));
    assert!(turns.is_ok(), "{turns:?}");
    assert_eq!(turns.unwrap()["project"], "ledger");
    assert!(
        m.tool("list_commits", json!({"limit": 5})).is_ok()
            && m.tool("list_prs", json!({})).is_ok()
    );
    let day = m.tool("get_day", json!({})).unwrap();
    assert!(
        day["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["title"] == "Mandate retry flow"),
        "{day}"
    );
    let features = m.tool("list_features", json!({})).unwrap();
    // The daemon's own grouping may have re-filed the seeded sessions: what matters is that features come back.
    assert_eq!(features["features"][0]["project"], "ledger", "{features}");
    assert!(features["features"][0]["sessions"].as_i64().unwrap() >= 1);
    assert!(
        m.tool("status", json!({})).unwrap()["integrations"]
            .as_array()
            .unwrap()
            .len()
            == 3
    );

    // The local stores of Slack, mail and Jira.
    let slack = m
        .tool(
            "search_slack",
            json!({"query": "review", "mentions_me": true}),
        )
        .unwrap();
    assert_eq!(slack["messages"][0]["permalink"], "https://x.slack.com/p1");
    assert_eq!(slack["messages"][0]["conversation"], "#dev");
    let mail = m
        .tool("search_mail", json!({"verdict": "important"}))
        .unwrap();
    assert_eq!(mail["mails"][0]["subject"], "Contract");
    let thread = m.tool("get_mail_thread", json!({"thread": "t1"})).unwrap();
    assert!(thread["thread"][0]["body"]
        .as_str()
        .unwrap()
        .contains("sign the contract"));
    assert!(
        !thread
            .to_string()
            .contains("sk-ant-api03-abcdefghijklmnopqrstuvwx"),
        "redacted on the way out"
    );
    assert_eq!(
        m.tool("list_jira_issues", json!({})).unwrap()["issues"][0]["key"],
        "AD-9"
    );

    // Writes to Katniss's own data work, once.
    let added = m
        .tool(
            "add_todo",
            json!({"text": "Reply to Pia about the contract", "due": "tomorrow"}),
        )
        .unwrap();
    let todo = added["todo"]["todo"].as_i64().unwrap();
    assert!(m.tool("list_todos", json!({})).unwrap()["todos"]
        .as_array()
        .unwrap()
        .iter()
        .any(|t| t["todo"] == todo));
    m.tool("set_todo_status", json!({"todo": todo, "status": "done"}))
        .unwrap();

    // Mail: a preview that waits, made by this agent, and nothing sent.
    let mailed = m.tool("compose_mail", json!({"to": "pia@acme.com", "subject": "Contract", "body": "Signed copy tomorrow.", "reply_to": "g1"})).unwrap();
    assert!(mailed["status"]
        .as_str()
        .unwrap()
        .contains("nothing has been sent"));
    let c = rusqlite::Connection::open(root.db()).unwrap();
    let (state, by): (String, String) = c
        .query_row(
            "SELECT state, created_by FROM pending_actions WHERE kind='mail_send'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(
        (state.as_str(), by.as_str()),
        ("pending", "agent:test-agent")
    );
    assert_eq!(
        m.tool("list_pending_actions", json!({})).unwrap()["actions"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    // Recording is the person's: refused with the reason.
    let e = m.tool("start_recording", json!({})).unwrap_err();
    assert!(e.contains("person's to start"), "{e}");

    // Nothing in the tool list can send, and a program that skips the MCP and speaks the socket as an agent is refused too.
    for op in [
        "pending_confirm",
        "pending_discard",
        "settings_set",
        "inbox_resolve",
        "integration_purge",
        "gmail_connect",
        "day_close",
    ] {
        let r = raw_agent_call(
            &root,
            op,
            json!({"action": 1, "changes": {"mcp.allow_writes": true}, "item": 1, "integration": "gmail"}),
        );
        assert_eq!(r["ok"], false, "{op}: {r}");
        assert_eq!(r["error"]["code"], "forbidden", "{op}: {r}");
    }
    let state: String = c
        .query_row(
            "SELECT state FROM pending_actions WHERE kind='mail_send'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(state, "pending");

    // The person switches agent writes off: reading stays, writing is refused with the reason.
    let set = root
        .command(Path::new(env!("CARGO_BIN_EXE_katniss")), &panel.path)
        .args(["settings", "set", "mcp.allow_writes", "false"])
        .status()
        .unwrap();
    assert!(set.success());
    let e = m.tool("add_todo", json!({"text": "another"})).unwrap_err();
    assert!(e.contains("switched off"), "{e}");
    assert!(m.tool("list_todos", json!({})).is_ok());
    assert!(m
        .tool(
            "compose_mail",
            json!({"to": "a@b.com", "subject": "x", "body": "y"})
        )
        .is_err());
    rows_follow_the_design_system(&panel);
}

#[test]
fn jira_tasks_are_sectioned_by_sprint_edits_wait_for_enter_and_go_to_jira_only_then() {
    use katniss_connect::fake::Server;
    let root = Root::new("jirasprint");
    seed(&root);
    let sprint = |id: i64, name: &str| json!({"id": id, "name": name, "state": "active", "startDate": "2026-11-17T04:00:00.000Z", "endDate": "2026-12-01T04:00:00.000Z"});
    let mk = |key: &str, summary: &str, cat: &str, status: &str, sp: Value| {
        json!({"key": key, "fields": {"summary": summary, "status": {"id": "1", "name": status, "statusCategory": {"key": cat}},
            "issuetype": {"name": "Task"}, "project": {"key": "AD"}, "priority": {"name": "Medium"}, "labels": ["backend"],
            "customfield_10016": 3.0, "timeoriginalestimate": 7200, "timeestimate": 3600, "customfield_10020": [sp]}})
    };
    let issues = std::sync::Arc::new(std::sync::Mutex::new(vec![
        mk(
            "AD-9",
            "Wire the fake",
            "indeterminate",
            "In Progress",
            sprint(1, "AD Sprint 9"),
        ),
        {
            let mut i = mk(
                "AD-10",
                "Second task",
                "new",
                "To Do",
                sprint(1, "AD Sprint 9"),
            );
            i["fields"]["description"] = json!({"type": "doc", "content": [{"type": "paragraph",
                "content": [{"type": "text", "text": "Retry the upload when it times out."}]}]});
            i
        },
        mk(
            "AD-11",
            "Cleanup plans",
            "done",
            "Done",
            sprint(2, "New Plans Cleanup"),
        ),
    ]));
    let state = issues.clone();
    // Jira's own pace for what the forms ask live (the statuses an issue can move to, the priorities): about a second
    // each, which is what made the edit and move forms take seconds to appear.
    const JIRA_PACE: Duration = Duration::from_millis(1500);
    let jira = Server::start(move |m, p, body| {
        let route = p.split('?').next().unwrap().to_string();
        if m == "GET" && (route.ends_with("/transitions") || route == "/rest/api/3/priority") {
            std::thread::sleep(JIRA_PACE);
        }
        let mut w = state.lock().unwrap();
        match (m, route.as_str()) {
            ("GET", "/rest/api/3/priority") => (200, json!([{"name": "High"}, {"name": "Medium"}, {"name": "Low"}]).to_string()),
            ("GET", "/rest/api/3/myself") => (200, json!({"accountId": "me1"}).to_string()),
            ("POST", "/rest/api/3/search/jql") => (200, json!({"issues": if body.contains("worklogAuthor") { vec![] } else { w.clone() }, "isLast": true}).to_string()),
            ("GET", r) if r.ends_with("/worklog") => (200, json!({"worklogs": []}).to_string()),
            // Jira lists a transition back to the status the issue is in: the form must not offer it twice.
            ("GET", r) if r.ends_with("/transitions") => (200, json!({"transitions": [
                {"id": "31", "name": "Finish", "to": {"id": "5", "name": "Done", "statusCategory": {"key": "done"}}},
                {"id": "21", "name": "Start", "to": {"id": "3", "name": "In Progress", "statusCategory": {"key": "indeterminate"}}}]}).to_string()),
            ("GET", r) if r.starts_with("/rest/api/3/issue/") => {
                let k = r.trim_start_matches("/rest/api/3/issue/");
                w.iter().find(|i| i["key"] == k).map_or((404, "{}".into()), |i| (200, i.to_string()))
            }
            ("PUT", r) => {
                let k = r.trim_start_matches("/rest/api/3/issue/").to_string();
                let f = serde_json::from_str::<Value>(body).unwrap()["fields"].clone();
                for i in w.iter_mut().filter(|i| i["key"] == k.as_str()) {
                    for (n, v) in f.as_object().unwrap() {
                        i["fields"][n] = v.clone();
                    }
                }
                (204, String::new())
            }
            _ => (404, "{}".into()),
        }
    });
    let creds = root.0.join("home/jira.json");
    std::fs::write(
        &creds,
        json!({"host": jira.base, "email": "me@x.com", "api_token": "TOK"}).to_string(),
    )
    .unwrap();
    let cfg_path = root.0.join("config/katniss/config.toml");
    let mut cfg = std::fs::read_to_string(&cfg_path).unwrap();
    cfg.push_str(&format!(
        "\n[jira]\nenabled = true\nwrite_back = true\ncredentials = \"{}\"\n",
        creds.display()
    ));
    std::fs::write(&cfg_path, cfg).unwrap();

    let panel = MockPanel::start(&root.0.join("katniss-panel"));
    let _daemon = Proc(root.command(&katnissd_bin(), &panel.path).spawn().unwrap());
    wait_for("katnissd's socket", 15, || {
        root.socket().exists().then_some(())
    });
    let mut ext = root.command(Path::new(env!("CARGO_BIN_EXE_katniss")), &panel.path);
    ext.arg("panel-ext");
    let _ext = Proc(ext.spawn().unwrap());
    panel
        .wait_for(Duration::from_secs(10), |v| v["op"] == "ext_register")
        .expect("ext_register");
    wait_for("the Jira todos", 40, || {
        let c = rusqlite::Connection::open(root.db()).ok()?;
        (c.query_row(
            "SELECT count(*) FROM jira_issues WHERE sprint_name IS NOT NULL",
            [],
            |r| r.get::<_, i64>(0),
        )
        .ok()?
            == 3)
            .then_some(())
    });

    // The view: a section per sprint, Jira's status words as badges, points and estimates as capsules.
    panel.push_event(
        json!({"event": "ext_view_open", "view_session": 40, "view_id": "jira", "params": {}}),
    );
    let v = wait_for("the Jira rows", 10, || {
        panel.received().into_iter().rev().find(|v| {
            v["op"] == "ext_view_rows"
                && v["view_session"] == 40
                && v["rows"].as_array().is_some_and(|r| r.len() == 3)
        })
    });
    let rows = v["rows"].as_array().unwrap();
    let groups: Vec<&str> = rows.iter().map(|r| r["group"].as_str().unwrap()).collect();
    assert!(
        groups
            .iter()
            .any(|g| g.starts_with("AD Sprint 9 \u{b7} 17 Nov"))
            && groups.iter().any(|g| g.starts_with("New Plans Cleanup")),
        "{groups:?}"
    );
    let first = rows.iter().find(|r| r["title"] == "Wire the fake").unwrap();
    let chips: Vec<&str> = first["accessories"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["text"].as_str().unwrap())
        .collect();
    // The row keeps room for the title: Jira's status is the glyph, the key is inline, and the name, points and
    // estimates are in the preview (the filter still finds them).
    assert!(chips.len() <= 1, "{chips:?}");
    assert!(!chips.contains(&"In Progress"), "{chips:?}");
    assert_eq!(first["subtitle"], "AD-9");
    assert_eq!(first["glyph"], json!({"kind": "half", "tone": "info"}));
    assert!(first["keywords"]
        .as_array()
        .unwrap()
        .contains(&json!("In Progress")));
    assert!(first["actions"]
        .as_array()
        .unwrap()
        .iter()
        .any(|a| a["id"] == "jira-edit"));
    // Filtering by the Done chip and by words.
    panel.push_event(
        json!({"event": "ext_view_query", "view_session": 40, "text": "", "filter": "done"}),
    );
    let done = wait_for("the Done rows", 10, || {
        panel.received().into_iter().rev().find(|v| {
            v["op"] == "ext_view_rows"
                && v["view_session"] == 40
                && v["rows"].as_array().is_some_and(|r| r.len() == 1)
        })
    });
    assert_eq!(done["rows"][0]["title"], "Cleanup plans");
    assert_eq!(
        done["rows"][0]["glyph"],
        json!({"kind": "tick", "tone": "success"})
    );
    assert_eq!(done["rows"][0]["accessories"], json!([]));

    // A task's preview: the summary as the title, the key as a tag, Jira's fields as properties, the description.
    let second: i64 = rusqlite::Connection::open(root.db())
        .unwrap()
        .query_row("SELECT id FROM todos WHERE jira='AD-10'", [], |r| r.get(0))
        .unwrap();
    panel.push_event(json!({"event": "ext_preview_request", "request_id": 94, "row_id": format!("t|{second}"), "view_session": 40}));
    let jp = wait_for("a Jira task's preview", 10, || {
        rows_for(&panel, "ext_preview", "request_id", 94)
    });
    assert_eq!(jp["preview"]["title"], "Second task", "{jp}");
    assert_eq!(
        jp["preview"]["tags"][0],
        json!({"text": "AD-10", "tone": "blue"})
    );
    let jmd = jp["preview"]["markdown"].as_str().unwrap();
    assert!(
        jmd.contains("## Description\n\nRetry the upload when it times out."),
        "{jmd}"
    );
    assert!(jp["preview"]["properties"]
        .as_array()
        .unwrap()
        .iter()
        .any(|x| x["label"] == "Estimate" && x["value"] == "2 h \u{b7} 1 h left"));

    // Edit AD-9: story points and labels. The form is the preview; saving makes a preview that waits.
    let todo: i64 = rusqlite::Connection::open(root.db())
        .unwrap()
        .query_row("SELECT id FROM todos WHERE jira='AD-9'", [], |r| r.get(0))
        .unwrap();
    let rid = format!("t|{todo}");
    panel.push_event(
        json!({"event": "ext_action", "row_id": rid, "action_id": "jira-edit", "view_session": 40}),
    );
    // Katniss asks for the preview as soon as the view is re-sent after the action.
    std::thread::sleep(Duration::from_millis(300));
    let asked = Instant::now();
    panel.push_event(json!({"event": "ext_preview_request", "request_id": 95, "row_id": rid, "view_session": 40}));
    let form = wait_for("the Jira form", 10, || {
        rows_for(&panel, "ext_preview", "request_id", 95)
    });
    let took = asked.elapsed();
    eprintln!(
        "jira-edit form: {} ms after the preview request (Jira answers in {} ms)",
        took.as_millis(),
        JIRA_PACE.as_millis()
    );
    assert_eq!(form["preview"]["type"], "form", "{form}");
    assert!(
        took < Duration::from_millis(700),
        "the form waits for Jira: {} ms",
        took.as_millis()
    );
    // When Jira has answered, the view is re-sent (so Katniss asks again) and the form offers what Jira allows, once each.
    wait_for("Jira's statuses", 15, || {
        panel.push_event(json!({"event": "ext_preview_request", "request_id": 98, "row_id": rid, "view_session": 40}));
        std::thread::sleep(Duration::from_millis(300));
        let f = panel
            .received()
            .into_iter()
            .rev()
            .find(|v| v["op"] == "ext_preview" && v["request_id"] == 98)?;
        let status = f["preview"]["fields"]
            .as_array()?
            .iter()
            .find(|x| x["id"] == "status")?
            .clone();
        status["options"]
            .to_string()
            .contains("Done")
            .then_some(status)
    });
    let f = panel
        .received()
        .into_iter()
        .rev()
        .find(|v| v["op"] == "ext_preview" && v["request_id"] == 98)
        .unwrap();
    let fields = f["preview"]["fields"].as_array().unwrap();
    let labels = |id: &str| -> Vec<String> {
        fields.iter().find(|x| x["id"] == id).unwrap()["options"]
            .as_array()
            .unwrap()
            .iter()
            .map(|o| o["label"].as_str().unwrap().to_string())
            .collect()
    };
    assert_eq!(
        labels("status"),
        ["In Progress", "Done"],
        "each status once"
    );
    assert!(labels("priority").contains(&"High".to_string()));
    // The move form, opened later, comes from what was already read: no wait.
    panel.push_event(
        json!({"event": "ext_action", "row_id": rid, "action_id": "jira-move", "view_session": 40}),
    );
    std::thread::sleep(Duration::from_millis(300));
    let asked = Instant::now();
    panel.push_event(json!({"event": "ext_preview_request", "request_id": 99, "row_id": rid, "view_session": 40}));
    let mv = wait_for("the move form", 10, || {
        rows_for(&panel, "ext_preview", "request_id", 99)
    });
    eprintln!("jira-move form: {} ms", asked.elapsed().as_millis());
    assert!(asked.elapsed() < Duration::from_millis(700));
    assert_eq!(mv["preview"]["fields"][0]["id"], "to", "{mv}");
    // Edit, Move and Comment say they open a form (Katniss draws its skeleton at once).
    for id in ["jira-edit", "jira-move", "jira-comment"] {
        let a = first["actions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["id"] == id)
            .unwrap();
        assert_eq!(a["opens"], "form", "{a}");
    }
    panel.push_event(
        json!({"event": "ext_action", "row_id": rid, "action_id": "jira-edit", "view_session": 40}),
    );
    std::thread::sleep(Duration::from_millis(300));
    let ids: Vec<&str> = form["preview"]["fields"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["id"].as_str().unwrap())
        .collect();
    for want in [
        "summary",
        "status",
        "priority",
        "story_points",
        "original_estimate",
        "remaining_estimate",
        "due",
        "labels",
        "description",
    ] {
        assert!(ids.contains(&want), "{want} in {ids:?}");
    }
    panel.push_event(json!({"event": "ext_action", "row_id": rid, "action_id": "jira-save", "view_session": 40,
        "form": {"summary": "Wire the fake", "status": "In Progress", "priority": "Medium", "story_points": "8", "original_estimate": "2h", "remaining_estimate": "1h", "due": "", "labels": "backend, urgent", "description": ""}}));
    toast_with(&panel, "wait for your");
    let (id, state): (i64, String) = wait_for("the pending edit", 10, || {
        let c = rusqlite::Connection::open(root.db()).ok()?;
        c.query_row(
            "SELECT id, state FROM pending_actions WHERE kind='jira_update'",
            [],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)),
        )
        .ok()
    });
    assert_eq!(state, "pending");
    assert_eq!(jira.count("PUT"), 0, "nothing is sent by preparing it");
    panel.push_event(json!({"event": "ext_preview_request", "request_id": 96, "row_id": format!("pa|{id}"), "view_session": 40}));
    let p = wait_for("the preview", 10, || {
        rows_for(&panel, "ext_preview", "request_id", 96)
    });
    let md = p["preview"]["markdown"].as_str().unwrap();
    assert!(
        md.contains("Story points**: 3 \u{2192} 8")
            && md.contains("Labels**: backend \u{2192} backend, urgent"),
        "{md}"
    );

    // Now the person presses \u{21b5}: Jira gets it, and the row shows Jira's new values.
    panel.push_event(json!({"event": "ext_action", "row_id": format!("pa|{id}"), "action_id": "send", "view_session": 40}));
    // The daemon sends it from inside its async server: this guards that a confirm over the socket does not panic there.
    wait_for("the PUT", 20, || {
        let c = rusqlite::Connection::open(root.db()).ok()?;
        let err: Option<String> = c
            .query_row("SELECT error FROM pending_actions WHERE id=?1", [id], |r| {
                r.get(0)
            })
            .ok()?;
        assert!(err.is_none(), "sending failed: {err:?}");
        (jira.count("PUT") == 1).then_some(())
    });
    let put = serde_json::from_str::<Value>(
        &jira
            .requests()
            .into_iter()
            .find(|r| r.line.starts_with("PUT"))
            .unwrap()
            .body,
    )
    .unwrap();
    assert_eq!(put["fields"]["customfield_10016"], 8.0);
    assert_eq!(put["fields"]["labels"], json!(["backend", "urgent"]));
    wait_for("the snapshot", 10, || {
        let c = rusqlite::Connection::open(root.db()).ok()?;
        (c.query_row(
            "SELECT story_points FROM jira_issues WHERE key='AD-9'",
            [],
            |r| r.get::<_, f64>(0),
        )
        .ok()?
            == 8.0)
            .then_some(())
    });
    assert_eq!(
        issues.lock().unwrap()[0]["fields"]["customfield_10016"],
        8.0
    );
    rows_follow_the_design_system(&panel);
}

/// The first request `op` for `view_session` that `pred` accepts, waiting for it.
fn first_for(
    m: &MockPanel,
    op: &str,
    session: u64,
    what: &str,
    pred: impl Fn(&Value) -> bool,
) -> Value {
    wait_for(what, 30, || {
        m.received()
            .into_iter()
            .find(|v| v["op"] == op && v["view_session"] == session && pred(v))
    })
}

/// The last request `op` for `view_session` that `pred` accepts, waiting for it.
fn last_for(
    m: &MockPanel,
    op: &str,
    session: u64,
    what: &str,
    pred: impl Fn(&Value) -> bool,
) -> Value {
    wait_for(what, 30, || {
        m.received()
            .into_iter()
            .rev()
            .find(|v| v["op"] == op && v["view_session"] == session && pred(v))
    })
}

/// A Katniss that speaks protocol v5 (`ext-ui-3`): the Ask conversation, a meeting and a Memory item are reading views
/// pushed on top of their lists, the answer streams its thinking, sources and finish, follow-ups go on in the same
/// view, an earlier answer opens without asking anything, the transcript filters, Memory has Daybooks and Meetings,
/// and the commands' toasts carry buttons that open what they made. `wl-copy` and `xdg-open` are fakes.
#[test]
fn with_protocol_v5_answers_meetings_and_memory_are_reading_views() {
    let root = Root::new("e2e-v5");
    seed(&root);
    {
        let c = katniss_core::db::open(&root.db()).unwrap();
        c.execute(
            "INSERT INTO meetings(id, title, started_at, ended_at, state, notes) VALUES('mt1','Weekly sync',?1,?2,'done',?3)",
            rusqlite::params![now() - 3600, now() - 3000, json!({"summary": ["We agreed on the plan."],
                "action_items": [{"text": "Send the mapping", "due": null}]}).to_string()],
        )
        .unwrap();
        for (n, who, text) in [
            (0, "Me", "Hello everyone"),
            (1, "Jazer", "The mandate flow works"),
        ] {
            c.execute(
                "INSERT INTO segments(meeting_id, track, start_ms, end_ms, speaker, raw) VALUES('mt1','mic',?1,?2,?3,?4)",
                rusqlite::params![n * 192_000, n * 192_000 + 900, who, text],
            )
            .unwrap();
        }
        c.execute(
            "INSERT INTO days(day, state, closed_at, standup) VALUES('2026-11-20','closed',?1,'Shipped the retry flow')",
            [now() - 100_000],
        )
        .unwrap();
    }
    install_bin(
        &root,
        "wl-copy",
        "#!/bin/bash\ncat >> \"$(dirname \"$0\")/../copied\"\n",
    );
    install_bin(
        &root,
        "xdg-open",
        "#!/bin/bash\necho \"$1\" >> \"$(dirname \"$0\")/../opened\"\n",
    );
    let panel = MockPanel::start(&root.0.join("katniss-panel"));
    panel.set_capabilities(&["extensions", "ext-ui-2", "ext-ui-3"]);
    let _daemon = Proc(root.command(&katnissd_bin(), &panel.path).spawn().unwrap());
    wait_for("katnissd's socket", 15, || {
        root.socket().exists().then_some(())
    });
    wait_for_loaded("the index", || {
        let c = rusqlite::Connection::open(root.db()).ok()?;
        (c.query_row("SELECT count(*) FROM chunks", [], |r| r.get::<_, i64>(0))
            .ok()?
            > 0)
        .then_some(())
    });
    let mut ext = root.command(Path::new(env!("CARGO_BIN_EXE_katniss")), &panel.path);
    ext.arg("panel-ext");
    let _ext = Proc(ext.spawn().unwrap());

    // 1. The reading views are registered, and each command has its own icon.
    let reg = panel
        .wait_for(Duration::from_secs(10), |v| v["op"] == "ext_register")
        .expect("ext_register");
    for id in ["answer", "meeting", "item"] {
        let v = reg["views"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["id"] == id)
            .expect(id);
        assert_eq!(v["layout"], "detail", "{v}");
    }
    let icon = |id: &str| {
        reg["commands"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == id)
            .unwrap()["icon"]
            .clone()
    };
    assert_eq!(
        (icon("todos"), icon("jira")),
        (json!("circle-check"), json!("ticket"))
    );
    // The Island's Inbox badge opens the Inbox.
    let badge = panel
        .wait_for(Duration::from_secs(10), |v| {
            v["op"] == "island_post" && v["activity"]["id"] == "katniss-inbox"
        })
        .expect("the badge");
    assert_eq!(badge["activity"]["icon"], "inbox");
    assert_eq!(badge["activity"]["actions"][0]["opens"]["view_id"], "inbox");

    // 2. The Ask row pushes the answer view; Katniss opens it with the question.
    panel.push_event(
        json!({"event": "ext_view_open", "view_session": 7, "view_id": "ask", "params": {}}),
    );
    let q = "when did I build the mandate retry flow";
    panel
        .push_event(json!({"event": "ext_view_query", "view_session": 7, "text": q, "filter": ""}));
    let rows = last_for(&panel, "ext_view_rows", 7, "the Ask row", |v| {
        v["rows"][0]["id"]
            .as_str()
            .is_some_and(|i| i.starts_with("ask|"))
    });
    assert_eq!(
        rows["rows"][0]["actions"][0]["push"],
        json!({"view_id": "answer", "params": {"question": q}})
    );
    panel.push_event(
        json!({"event": "ext_view_open", "view_session": 40, "view_id": "answer", "params": {"question": q}}),
    );
    let first = first_for(&panel, "ext_view_detail", 40, "the answer view", |_| true);
    let stream = first["preview"]["stream_id"]
        .as_str()
        .unwrap_or_else(|| panic!("a stream: {first}"))
        .to_string();
    assert_eq!(first["preview"]["question"], q);
    let on_stream = |pred: &dyn Fn(&Value) -> bool| {
        wait_for("a stream part", 30, || {
            panel
                .received()
                .into_iter()
                .find(|v| v["op"] == "ext_text" && v["stream_id"] == stream.as_str() && pred(v))
        })
    };
    assert_eq!(
        on_stream(&|v| v["status"].is_string())["status"],
        "Searching your history…"
    );
    let finish = on_stream(&|v| v["finish"].is_object());
    assert!(finish["finish"]["elapsed_ms"].is_u64(), "{finish}");
    assert_eq!(finish["done"], true);
    assert_eq!(finish["sources"][0]["n"], 1);
    assert_eq!(finish["sources"][0]["title"], "Mandate retry flow");
    assert_eq!(
        finish["replace"],
        "You built the mandate retry flow [1] and more."
    );
    let done = last_for(&panel, "ext_view_detail", 40, "the finished answer", |v| {
        v["preview"]["type"] == "markdown"
    });
    let blocks = done["preview"]["blocks"].as_array().unwrap();
    assert_eq!(blocks[0], json!({"type": "turn", "question": q}));
    assert!(
        blocks[1]["html"]
            .as_str()
            .unwrap()
            .contains("<cite>1</cite>"),
        "{done}"
    );
    assert_eq!(blocks.last().unwrap()["type"], "sources");
    assert!(
        done["status"].as_str().unwrap().starts_with("Answered in "),
        "{done}"
    );
    assert!(
        done["status"].as_str().unwrap().contains("1 source"),
        "{done}"
    );

    // 3. ↵ with text in the field is a follow-up in the same conversation.
    panel.push_event(
        json!({"event": "ext_action", "row_id": "", "action_id": "follow-up", "view_session": 40,
                             "query": "and what else"}),
    );
    let follow = first_for(&panel, "ext_view_detail", 40, "the follow-up", |v| {
        v["clear_query"] == true
    });
    assert_eq!(follow["preview"]["question"], "and what else");
    assert_eq!(follow["preview"]["blocks_before"][0]["type"], "turn");
    let both = last_for(&panel, "ext_view_detail", 40, "both turns", |v| {
        v["preview"]["type"] == "markdown"
            && v["preview"]["blocks"]
                .as_array()
                .is_some_and(|b| b.iter().filter(|x| x["type"] == "turn").count() == 2)
    });
    assert!(both["status"].as_str().unwrap().starts_with("Answered"));
    // Ctrl+1 opens source 1: its note in Obsidian, its page, or its own reading view.
    panel.push_event(
        json!({"event": "ext_action", "row_id": "", "action_id": "source:1", "view_session": 40}),
    );
    wait_for("source 1 to open", 10, || {
        let opened = std::fs::read_to_string(root.0.join("opened")).unwrap_or_default();
        let pushed = panel
            .received()
            .into_iter()
            .any(|v| v["op"] == "ext_push" && v["view_id"] == "item");
        (!opened.is_empty() || pushed).then_some(())
    });

    // 4. An earlier answer opens with its stored sources, and nothing is asked.
    let asks = |root: &Root| -> i64 {
        rusqlite::Connection::open(root.db())
            .unwrap()
            .query_row(
                "SELECT count(*) FROM llm_usage WHERE purpose='ask'",
                [],
                |r| r.get(0),
            )
            .unwrap()
    };
    let before = asks(&root);
    let id: i64 = rusqlite::Connection::open(root.db())
        .unwrap()
        .query_row(
            "SELECT id FROM asks WHERE question=?1 ORDER BY id LIMIT 1",
            [q],
            |r| r.get(0),
        )
        .unwrap();
    panel.push_event(json!({"event": "ext_view_open", "view_session": 41, "view_id": "answer", "params": {"history": id}}));
    let stored = last_for(&panel, "ext_view_detail", 41, "the stored answer", |_| true);
    assert_eq!(stored["preview"]["type"], "markdown");
    assert_eq!(stored["preview"]["blocks"][0]["question"], q);
    assert!(stored.to_string().contains("\"sources\""), "{stored}");
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(
        asks(&root),
        before,
        "opening an earlier answer asks nothing"
    );

    // 5. Meetings: ↵ reads a finished meeting; its view filters the transcript.
    panel.push_event(
        json!({"event": "ext_view_open", "view_session": 50, "view_id": "meetings", "params": {}}),
    );
    let list = last_for(&panel, "ext_view_rows", 50, "the meetings", |v| {
        v["rows"].as_array().is_some_and(|r| !r.is_empty())
    });
    assert_eq!(
        list["rows"][0]["actions"][0]["push"],
        json!({"view_id": "meeting", "params": {"id": "mt1"}})
    );
    panel.push_event(json!({"event": "ext_view_open", "view_session": 51, "view_id": "meeting", "params": {"id": "mt1"}}));
    let m = last_for(&panel, "ext_view_detail", 51, "the meeting view", |_| true);
    let mb = m["preview"]["blocks"].as_array().unwrap();
    assert!(
        mb.iter()
            .any(|b| b["type"] == "list" && b["items"][0]["checked"] == false),
        "{m}"
    );
    let t = mb
        .iter()
        .find(|b| b["type"] == "transcript")
        .expect("a transcript");
    assert_eq!(t["segments"][1]["speaker"], "Jazer");
    assert_eq!(t["segments"][1]["t"], "03:12");
    panel.push_event(
        json!({"event": "ext_view_query", "view_session": 51, "text": "mandate", "filter": ""}),
    );
    let f = last_for(
        &panel,
        "ext_view_detail",
        51,
        "the filtered transcript",
        |v| v["status"].as_str().is_some_and(|s| s.contains("match")),
    );
    assert_eq!(f["status"], "1 of 2 lines match");
    let seg = f["preview"]["blocks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["type"] == "transcript")
        .unwrap()["segments"]
        .clone();
    assert_eq!(
        (seg[0]["hit"].clone(), seg[1]["hit"].clone()),
        (Value::Null, json!(true))
    );

    // 6. Memory: Daybooks and meetings with counts; a Daybook reads in full.
    panel.push_event(
        json!({"event": "ext_view_open", "view_session": 60, "view_id": "memory", "params": {}}),
    );
    let mem = last_for(&panel, "ext_view_rows", 60, "memory", |_| true);
    let ids: Vec<&str> = mem["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|r| r["id"].as_str())
        .collect();
    assert!(
        ids.contains(&"m|day|2026-11-20") && ids.contains(&"m|meeting|mt1"),
        "{ids:?}"
    );
    assert_eq!(mem["counts"]["day"], 1);
    assert_eq!(mem["counts"]["meeting"], 1);
    panel.push_event(
        json!({"event": "ext_view_open", "view_session": 61, "view_id": "item",
                             "params": {"kind": "day", "id": "2026-11-20"}}),
    );
    let day = last_for(&panel, "ext_view_detail", 61, "the Daybook", |_| true);
    assert!(
        day["preview"]["title"]
            .as_str()
            .unwrap()
            .starts_with("Daybook · "),
        "{day}"
    );
    assert!(day.to_string().contains("Shipped the retry flow"), "{day}");
    assert!(
        !day.to_string().contains("\"type\":\"timeline\""),
        "a timeline is only for ext-ui-4: {day}"
    );

    // 7. Copy standup: a success toast whose Show opens the standup; Close the day: a progress toast.
    panel.push_event(
        json!({"event": "ext_action", "row_id": "cmd:copy-standup", "action_id": "copy-standup"}),
    );
    let t = toast_with(&panel, "Standup copied");
    assert_eq!(t["style"], "success");
    assert_eq!(
        t["action"],
        json!({"id": "show-standup:2026-11-20", "label": "Show"})
    );
    wait_for("the copy", 10, || {
        std::fs::read_to_string(root.0.join("copied"))
            .ok()
            .filter(|c| c.contains("Shipped"))
            .map(|_| ())
    });
    panel.push_event(
        json!({"event": "ext_action", "row_id": "toast", "action_id": "show-standup:2026-11-20"}),
    );
    let push = panel
        .wait_for(Duration::from_secs(10), |v| {
            v["op"] == "ext_push" && v["params"]["kind"] == "standup"
        })
        .expect("the standup pushed");
    assert_eq!(push["view_id"], "item");
    panel.push_event(
        json!({"event": "ext_action", "row_id": "cmd:close-day", "action_id": "close-day"}),
    );
    let t = toast_with(&panel, "Writing today's Daybook");
    assert_eq!(
        (t["toast_id"].clone(), t["style"].clone()),
        (json!("close-day"), json!("progress"))
    );

    // 8. This Katniss doesn't list ext-ui-4: none of its shapes was sent.
    for v in panel.received() {
        let s = v.to_string();
        assert!(v["op"] != "ext_view_state", "{s}");
        assert!(
            !s.contains("\"suggestions\"")
                && !s.contains("search_accessory")
                && !s.contains("\"type\":\"timeline\"")
                && !s.contains("\"type\":\"metrics\""),
            "an ext-ui-4 shape went to an ext-ui-3 Katniss: {s}"
        );
    }
    rows_follow_the_design_system(&panel);
}

/// A Katniss that lists `ext-ui-4` (the Phase 17 completion contract): the Work log has a "Pick a day…" date
/// accessory that shows the picked day and goes back to the chips; an answer finishes with follow-up suggestions
/// made from its sources, stays a finished stream when redrawn, and choosing one asks it as a follow-up; Usage opens
/// on a metrics summary; a Daybook starts with the timeline of its day; a loading bar that shows always ends.
#[test]
fn with_ext_ui_4_days_suggestions_metrics_and_timelines() {
    let root = Root::new("e2e-ui4");
    seed(&root);
    let noon = chrono::NaiveDate::from_ymd_opt(2026, 11, 20)
        .unwrap()
        .and_hms_opt(12, 5, 0)
        .unwrap()
        .and_utc()
        .timestamp();
    {
        let c = katniss_core::db::open(&root.db()).unwrap();
        c.execute(
            "INSERT INTO days(day, state, closed_at, standup) VALUES('2026-11-20','closed',?1,'Shipped the retry flow')",
            [now() - 100_000],
        )
        .unwrap();
        c.execute(
            "INSERT INTO commits(sha, project_id, ts, subject) VALUES('abc123',1,?1,'Retry mandates')",
            [noon],
        )
        .unwrap();
        // That day's Daybook note in the vault.
        c.execute(
            "INSERT INTO vault_files(katniss_id, path, written_at) VALUES('day:2026-11-20','Daybook/2026-11-20.md',1)",
            [],
        )
        .unwrap();
    }
    std::fs::create_dir_all(root.0.join("vault/Daybook")).unwrap();
    std::fs::write(
        root.0.join("vault/Daybook/2026-11-20.md"),
        "---\nkind: daybook\n---\n\n# 2026-11-20\n\n_Updated 18:30_\n\n## Summary\n- Shipped the retry flow. Then the PR. (`abc123`)\n\n## Standup\nShipped the retry flow\n",
    )
    .unwrap();
    let panel = MockPanel::start(&root.0.join("katniss-panel"));
    panel.set_capabilities(&["extensions", "ext-ui-2", "ext-ui-3", "ext-ui-4"]);
    let _daemon = Proc(root.command(&katnissd_bin(), &panel.path).spawn().unwrap());
    wait_for("katnissd's socket", 15, || {
        root.socket().exists().then_some(())
    });
    wait_for_loaded("the index", || {
        let c = rusqlite::Connection::open(root.db()).ok()?;
        (c.query_row("SELECT count(*) FROM chunks", [], |r| r.get::<_, i64>(0))
            .ok()?
            > 0)
        .then_some(())
    });
    let mut ext = root.command(Path::new(env!("CARGO_BIN_EXE_katniss")), &panel.path);
    ext.arg("panel-ext");
    let _ext = Proc(ext.spawn().unwrap());

    // 1. The Work log carries the date accessory.
    let reg = panel
        .wait_for(Duration::from_secs(10), |v| v["op"] == "ext_register")
        .expect("ext_register");
    let wl = reg["views"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["id"] == "worklog")
        .unwrap();
    assert_eq!(wl["search_accessory"]["kind"], "date");
    assert_eq!(wl["search_accessory"]["placeholder"], "Pick a day…");

    // 2. Picking a day shows that day; clearing it, or another chip, goes back to the chips.
    panel.push_event(
        json!({"event": "ext_view_open", "view_session": 80, "view_id": "worklog", "params": {}}),
    );
    last_for(&panel, "ext_view_rows", 80, "the work log", |_| true);
    // The footer of the newest list sent to the Work log starts with `prefix`.
    let shows = |what: &str, prefix: &str| {
        wait_for(what, 10, || {
            panel
                .received()
                .into_iter()
                .rev()
                .find(|v| v["op"] == "ext_view_rows" && v["view_session"] == 80)
                .filter(|v| v["status"].as_str().is_some_and(|s| s.starts_with(prefix)))
        })
    };
    let pick = |value: Value| {
        panel.push_event(json!({"event": "ext_action", "view_id": "worklog", "view_session": 80,
                                 "row_id": "accessory", "action_id": "day", "value": value, "query": ""}));
    };
    pick(json!("2026-11-20"));
    let st = last_for(&panel, "ext_view_state", 80, "the accessory", |v| {
        v["search_accessory"]["value"] == "2026-11-20"
    });
    assert_eq!(st["search_accessory"]["kind"], "date");
    // No scope tab is selected while a day is picked, and the empty text names the day.
    assert!(st.get("scope").is_some_and(Value::is_null), "{st}");
    assert_eq!(st["empty"]["title"], "Nothing logged on Fri 20 Nov", "{st}");
    shows("that day's entries", "Fri 20 Nov · 0 entries");
    pick(Value::Null);
    let st = last_for(&panel, "ext_view_state", 80, "the accessory cleared", |v| {
        v["search_accessory"].is_object() && v["search_accessory"]["value"].is_null()
    });
    // Back on the tab that was selected, with its own empty text.
    assert_eq!(st["scope"], "today", "{st}");
    assert!(st.get("empty").is_some_and(Value::is_null), "{st}");
    shows("today again", "0 entries");
    pick(json!("2026-11-20"));
    let picked_again = |v: &Value| v["search_accessory"]["value"] == "2026-11-20";
    wait_for("the second pick", 10, || {
        (panel
            .received()
            .iter()
            .filter(|v| v["op"] == "ext_view_state" && v["view_session"] == 80 && picked_again(v))
            .count()
            == 2)
            .then_some(())
    });
    panel.push_event(
        json!({"event": "ext_view_query", "view_session": 80, "text": "", "filter": "week"}),
    );
    wait_for("the chip to drop the day", 10, || {
        let states: Vec<Value> = panel
            .received()
            .into_iter()
            .filter(|v| v["op"] == "ext_view_state" && v["search_accessory"].is_object())
            .collect();
        (states.len() == 4 && states[3]["search_accessory"]["value"].is_null()).then_some(())
    });
    let wl_states = || -> Vec<Value> {
        panel
            .received()
            .into_iter()
            .filter(|v| {
                v["op"] == "ext_view_state"
                    && v["view_session"] == 80
                    && v["search_accessory"].is_object()
            })
            .collect()
    };
    assert_eq!(wl_states()[3]["scope"], "week");
    // Picked again, typing (no tab selected: no filter) keeps the day; choosing the tab that was selected leaves it.
    pick(json!("2026-11-20"));
    wait_for("the third pick", 10, || {
        (wl_states().len() == 5).then_some(())
    });
    panel.push_event(
        json!({"event": "ext_view_query", "view_session": 80, "text": "retry", "filter": ""}),
    );
    shows("the picked day, filtered", "Fri 20 Nov · 0 entries");
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(wl_states().len(), 5, "typing didn't leave the day");
    panel.push_event(
        json!({"event": "ext_view_query", "view_session": 80, "text": "retry", "filter": "week"}),
    );
    wait_for("the same tab to drop the day", 10, || {
        let s = wl_states();
        (s.len() == 6 && s[5]["scope"] == "week" && s[5]["search_accessory"]["value"].is_null())
            .then_some(())
    });
    shows("the week again", "0 entries");
    // Something that isn't a day is refused, and nothing changes.
    pick(json!("next tuesday"));
    toast_with(&panel, "Can't show that day");

    // 3. An answer ends with suggestions from its sources; redrawn, it stays the same finished stream.
    let q = "when did I build the mandate retry flow";
    panel.push_event(
        json!({"event": "ext_view_open", "view_session": 40, "view_id": "answer", "params": {"question": q}}),
    );
    let first = first_for(&panel, "ext_view_detail", 40, "the answer view", |_| true);
    let stream = first["preview"]["stream_id"].as_str().unwrap().to_string();
    let finish = wait_for("the finish part", 30, || {
        panel.received().into_iter().find(|v| {
            v["op"] == "ext_text" && v["stream_id"] == stream.as_str() && v["finish"].is_object()
        })
    });
    assert_eq!(
        finish["suggestions"],
        json!(["What did I do on ledger this week?"])
    );
    let done = last_for(&panel, "ext_view_detail", 40, "the finished answer", |v| {
        v["status"]
            .as_str()
            .is_some_and(|s| s.starts_with("Answered"))
    });
    assert_eq!(done["preview"]["type"], "text", "{done}");
    assert_eq!(done["preview"]["stream_id"], stream.as_str());
    assert_eq!(done["preview"]["question"], q);
    let parts = wait_for("the parts again", 10, || {
        let all: Vec<Value> = panel
            .received()
            .into_iter()
            .filter(|v| {
                v["op"] == "ext_text"
                    && v["stream_id"] == stream.as_str()
                    && v["suggestions"].is_array()
            })
            .collect();
        (all.len() >= 2).then(|| all.last().cloned().unwrap())
    });
    assert_eq!(parts["sources"][0]["title"], "Mandate retry flow");
    assert_eq!(parts["done"], true);
    // Typing in the follow-up field redraws the view on the same stream, without sending its parts again.
    let details = |m: &MockPanel| {
        m.received()
            .iter()
            .filter(|v| v["op"] == "ext_view_detail" && v["view_session"] == 40)
            .count()
    };
    let before = details(&panel);
    panel.push_event(
        json!({"event": "ext_view_query", "view_session": 40, "text": "and wh", "filter": ""}),
    );
    wait_for("the redraw", 10, || {
        (details(&panel) > before).then_some(())
    });
    let again = last_for(&panel, "ext_view_detail", 40, "the redraw", |_| true);
    assert_eq!(again["preview"]["stream_id"], stream.as_str());
    std::thread::sleep(Duration::from_millis(300));
    let sent_parts = panel
        .received()
        .iter()
        .filter(|v| {
            v["op"] == "ext_text"
                && v["stream_id"] == stream.as_str()
                && v["suggestions"].is_array()
        })
        .count();
    assert_eq!(sent_parts, 2, "the finish part, then once for the view");
    // Choosing the chip asks it as a follow-up in the same conversation.
    panel.push_event(
        json!({"event": "ext_action", "row_id": "", "action_id": "suggest:0",
                             "view_session": 40, "query": ""}),
    );
    let follow = first_for(
        &panel,
        "ext_view_detail",
        40,
        "the suggested follow-up",
        |v| v["preview"]["question"] == "What did I do on ledger this week?",
    );
    assert_eq!(follow["clear_query"], true);
    assert_eq!(follow["preview"]["blocks_before"][0]["type"], "turn");
    // A chip that isn't there says so.
    panel.push_event(
        json!({"event": "ext_action", "row_id": "", "action_id": "suggest:7",
                             "view_session": 40, "query": ""}),
    );
    toast_with(&panel, "That suggestion is gone");

    // 4. Usage opens on the summary whose preview is the metrics.
    panel.push_event(
        json!({"event": "ext_view_open", "view_session": 70, "view_id": "settings", "params": {}}),
    );
    panel.push_event(
        json!({"event": "ext_view_query", "view_session": 70, "text": "", "filter": "usage"}),
    );
    let usage = last_for(&panel, "ext_view_rows", 70, "usage", |v| {
        v["rows"][0]["id"] == "su|util"
    });
    assert_eq!(usage["rows"][0]["group"], "Now");
    panel.push_event(
        json!({"event": "ext_preview_request", "request_id": 701, "row_id": "su|util",
                             "view_session": 70}),
    );
    let p = wait_for("the usage summary", 10, || {
        panel
            .received()
            .into_iter()
            .find(|v| v["op"] == "ext_preview" && v["request_id"] == 701)
    });
    let m = &p["preview"]["blocks"][0];
    assert_eq!(m["type"], "metrics", "{p}");
    assert_eq!(m["items"][1]["label"], "Calls today");
    assert!(
        m["items"][1]["value"]
            .as_str()
            .unwrap()
            .parse::<i64>()
            .unwrap()
            >= 1,
        "the asks were counted: {m}"
    );

    // 5. A Daybook starts with the timeline of its day, then its sections; so does its row's preview.
    panel.push_event(
        json!({"event": "ext_view_open", "view_session": 61, "view_id": "item",
                             "params": {"kind": "day", "id": "2026-11-20"}}),
    );
    let day = last_for(&panel, "ext_view_detail", 61, "the Daybook", |_| true);
    let t = &day["preview"]["blocks"][0];
    assert_eq!(t["type"], "timeline", "{day}");
    assert_eq!(
        t["items"][0],
        json!({"time": "12:05", "title": "Retry mandates", "meta": "Commit · ledger", "icon": "git-commit-horizontal"})
    );
    assert!(day.to_string().contains("Shipped the retry flow"), "{day}");
    // Its note's ISO heading is gone (the title says the day) and "Updated" is a property.
    assert!(!day.to_string().contains("2026-11-20"), "{day}");
    let props = &day["preview"]["blocks"][1];
    assert_eq!(props["type"], "properties", "{day}");
    assert!(
        props.to_string().contains("\"Updated\"") && props.to_string().contains("18:30"),
        "{props}"
    );

    // 5b. The Daybooks scope: a row per day titled with it, the first sentence of its summary below, under its week.
    panel.push_event(
        json!({"event": "ext_view_open", "view_session": 62, "view_id": "memory", "params": {}}),
    );
    panel.push_event(
        json!({"event": "ext_view_query", "view_session": 62, "text": "", "filter": "day"}),
    );
    let days = last_for(&panel, "ext_view_rows", 62, "the Daybooks", |v| {
        v["rows"]
            .as_array()
            .is_some_and(|r| r.iter().any(|r| r["id"] == "m|day|2026-11-20"))
    });
    let row = days["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == "m|day|2026-11-20")
        .unwrap()
        .clone();
    assert_ne!(row["title"], "Daybook", "{row}");
    assert!(
        row["title"].as_str().unwrap().contains("20 Nov")
            || row["title"] == "Today"
            || row["title"] == "Yesterday",
        "{row}"
    );
    assert_eq!(row["subtitle"], "Shipped the retry flow.", "{row}");
    assert!(
        ["This week", "Last week", "Earlier"].contains(&row["group"].as_str().unwrap()),
        "{row}"
    );
    assert_eq!(row["actions"][0]["push"]["view_id"], "item", "{row}");
    panel.push_event(
        json!({"event": "ext_preview_request", "request_id": 611, "row_id": "m|day|2026-11-20",
                             "view_session": 60}),
    );
    let p = wait_for("the Daybook row's preview", 10, || {
        panel
            .received()
            .into_iter()
            .find(|v| v["op"] == "ext_preview" && v["request_id"] == 611)
    });
    assert_eq!(p["preview"]["blocks"][0]["type"], "timeline", "{p}");

    // 6. Every loading bar that was shown was taken down again, on the same view.
    std::thread::sleep(Duration::from_millis(500));
    let mut on: std::collections::HashMap<u64, i64> = Default::default();
    for v in panel.received() {
        if v["op"] == "ext_view_state" {
            if let Some(l) = v["loading"].as_bool() {
                *on.entry(v["view_session"].as_u64().unwrap()).or_default() +=
                    if l { 1 } else { -1 };
            }
        }
    }
    assert!(on.values().all(|n| *n == 0), "{on:?}");
    rows_follow_the_design_system(&panel);
}

/// A `claude` for Change with AI: a proposal call (its schema has `reply`) gets a recorded proposal; anything else
/// (the daemon's own background work) the plain answer.
const FAKE_CLAUDE_ACT: &str = r#"#!/bin/bash
if [[ "$*" == *'"reply"'* ]]; then
  cat > "$(dirname "$0")/../act-input.txt"
  echo '{"type":"result","subtype":"success","is_error":false,"duration_ms":5,"structured_output":{"reply":"Logs 1 h 30 min today and links the pacing fix.","changes":[{"op":"log_time","value":null,"minutes":90,"day":null,"ref":null,"note":"Pacing fix"},{"op":"link","value":null,"minutes":null,"day":null,"ref":"a1b2c3d4e5f6","note":null},{"op":"link","value":null,"minutes":null,"day":null,"ref":"ffffffffffff","note":null}]},"usage":{"input_tokens":5,"output_tokens":7}}'
  exit 0
fi
cat > /dev/null
echo '{"type":"result","subtype":"success","is_error":false,"duration_ms":5,"result":"ok","usage":{"input_tokens":1,"output_tokens":1}}'
"#;

/// Change with AI (design system: Katniss views › Change with AI): `Shift ↵` on a todo pushes the `change` view; a
/// request in its field is proposed (Thinking, then the reply and a `diff`); nothing changes before ↵ on an empty field;
/// ↵ makes it once and the todo shows the linked commit.
#[test]
fn change_with_ai_proposes_a_diff_and_enter_on_an_empty_field_makes_it_once() {
    let root = Root::new("e2e-change");
    seed(&root);
    {
        let c = katniss_core::db::open(&root.db()).unwrap();
        c.execute("INSERT INTO commits(sha, project_id, ts, subject) VALUES('a1b2c3d4e5f6a7b8', 1, ?1, 'fix: pacing rounding')", [now() - 600]).unwrap();
        c.execute("INSERT INTO todos(id, text, owner, status, project_id, created_at, updated_at) VALUES(70, 'Pacing report', 'me', 'open', 1, ?1, ?1)", [now()]).unwrap();
    }
    install_bin(&root, "claude", FAKE_CLAUDE_ACT);
    let panel = MockPanel::start(&root.0.join("katniss-panel"));
    panel.set_capabilities(&["extensions", "ext-ui-2", "ext-ui-3"]);
    let _daemon = Proc(root.command(&katnissd_bin(), &panel.path).spawn().unwrap());
    wait_for("katnissd's socket", 15, || {
        root.socket().exists().then_some(())
    });
    let mut ext = root.command(Path::new(env!("CARGO_BIN_EXE_katniss")), &panel.path);
    ext.arg("panel-ext");
    let _ext = Proc(ext.spawn().unwrap());
    let reg = panel
        .wait_for(Duration::from_secs(10), |v| v["op"] == "ext_register")
        .expect("ext_register");
    let view = reg["views"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["id"] == "change")
        .expect("the change view");
    assert_eq!(
        (view["layout"].as_str(), view["icon"].as_str()),
        (Some("detail"), Some("sparkles"))
    );

    // The todo's row has Shift ↵, which pushes the view for this todo.
    panel.push_event(
        json!({"event": "ext_view_open", "view_session": 3, "view_id": "todos", "params": {}}),
    );
    let rows = last_for(&panel, "ext_view_rows", 3, "the todos", |v| {
        v["rows"]
            .as_array()
            .is_some_and(|r| r.iter().any(|x| x["id"] == "t|70"))
    });
    let row = rows["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["id"] == "t|70")
        .unwrap()
        .clone();
    let ai = row["actions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["id"] == "ai")
        .expect("Change with AI")
        .clone();
    assert_eq!(ai["keys"], "shift+enter");
    assert_eq!(
        ai["push"],
        json!({"view_id": "change", "params": {"kind": "todo", "id": "70"}})
    );
    // Listed after ↵ (and Ctrl ↵ when the todo has a source), before the rest: the action panel's order.
    let keys: Vec<&str> = row["actions"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|a| a["keys"].as_str())
        .collect();
    assert_eq!(keys[0], "enter");
    assert!(
        keys.iter().position(|k| *k == "shift+enter") < keys.iter().position(|k| *k == "ctrl+e"),
        "{keys:?}"
    );

    // Opened: what it can do and reads, no model call yet.
    panel.push_event(json!({"event": "ext_view_open", "view_session": 50, "view_id": "change", "params": ai["push"]["params"]}));
    let first = first_for(&panel, "ext_view_detail", 50, "the intro", |v| {
        v["preview"]["blocks"].is_array()
    });
    assert_eq!(first["preview"]["title"], "Pacing report", "{first}");
    assert!(first["preview"]["blocks"][0]["html"]
        .as_str()
        .unwrap()
        .contains("nothing changes until you press ↵"));
    assert_eq!(first["actions"][0]["id"], "propose");
    assert!(
        !root.0.join("act-input.txt").exists(),
        "no call before a request"
    );

    // A request: Thinking, then the reply and the diff; ↵ now makes it.
    panel.push_event(
        json!({"event": "ext_action", "row_id": "", "action_id": "propose", "view_session": 50,
                             "query": "log 1h30 for the pacing fix and link my last commit"}),
    );
    let thinking = first_for(&panel, "ext_view_detail", 50, "Thinking", |v| {
        v["preview"]["type"] == "text"
    });
    assert_eq!(thinking["clear_query"], true);
    assert_eq!(thinking["status"], "Proposing…");
    let proposed = last_for(&panel, "ext_view_detail", 50, "the proposal", |v| {
        v["preview"]["blocks"]
            .as_array()
            .is_some_and(|b| b.iter().any(|x| x["type"] == "diff"))
    });
    let blocks = proposed["preview"]["blocks"].as_array().unwrap();
    let diff = blocks.iter().find(|b| b["type"] == "diff").unwrap();
    assert_eq!(
        diff["rows"][0],
        json!({"label": "Time · Today", "new": "+ 1 h 30 min · Pacing fix"})
    );
    assert_eq!(diff["rows"][1]["new"], "a1b2c3d fix: pacing rounding");
    assert!(
        blocks.iter().any(|b| b["tone"] == "warning"),
        "the unknown commit is not proposed"
    );
    assert_eq!(proposed["actions"][0]["id"], "apply");
    assert_eq!(proposed["actions"][0]["label"], "Make these 2 changes");
    assert!(proposed["status"]
        .as_str()
        .unwrap()
        .starts_with("2 changes in"));
    let input = std::fs::read_to_string(root.0.join("act-input.txt")).unwrap();
    assert!(input.contains("Pacing report") && input.contains("a1b2c3d4e5f6"));
    let db = rusqlite::Connection::open(root.db()).unwrap();
    let count = |sql: &str| -> i64 { db.query_row(sql, [], |r| r.get(0)).unwrap() };
    assert_eq!(
        count("SELECT count(*) FROM time_entries WHERE todo_id=70"),
        0,
        "nothing before ↵"
    );

    // ↵ on the empty field makes it, once.
    panel.push_event(json!({"event": "ext_action", "row_id": "", "action_id": "apply", "view_session": 50, "query": ""}));
    toast_with(&panel, "2 changes made");
    assert_eq!(
        count("SELECT count(*) FROM time_entries WHERE todo_id=70 AND seconds=5400"),
        1
    );
    assert_eq!(
        count("SELECT count(*) FROM todo_links WHERE todo_id=70 AND ref='a1b2c3d4e5f6a7b8'"),
        1
    );
    let made = last_for(&panel, "ext_view_detail", 50, "made", |v| {
        v["status"] == "Made 2 changes"
    });
    assert_eq!(made["actions"][0]["id"], "propose", "nothing left to make");
    panel.push_event(json!({"event": "ext_action", "row_id": "", "action_id": "apply", "view_session": 50, "query": ""}));
    toast_with(&panel, "Type what should change");
    assert_eq!(
        count("SELECT count(*) FROM time_entries WHERE todo_id=70"),
        1,
        "↵ twice makes it once"
    );

    // The todo's detail lists the linked commit.
    panel.push_event(json!({"event": "ext_preview_request", "request_id": 900, "row_id": "t|70", "view_session": 3}));
    let p = wait_for("the todo's preview", 20, || {
        rows_for(&panel, "ext_preview", "request_id", 900)
    });
    assert!(
        p.to_string().contains("Linked work")
            && p.to_string().contains("a1b2c3d fix: pacing rounding"),
        "{p}"
    );
    rows_follow_the_design_system(&panel);
}

/// Posts (A15, LinkedIn only): the composer offers the newest pictures, its submit makes a post that waits with its
/// exact preview (the text literal, the picture as an image block), nothing reaches LinkedIn before ↵, ↵ posts it
/// once (the picture uploaded once), a second ↵ posts nothing, and Settings has the LinkedIn card and the projects.
#[test]
fn a_post_is_composed_previewed_and_goes_to_linkedin_once_on_enter() {
    use katniss_connect::fake::{Reply, Server};
    let li = Server::start_full(|m, path, _| {
        let ok = |b: &str| Reply {
            status: 200,
            body: b.into(),
            headers: vec![],
        };
        match (m, path.split('?').next().unwrap_or("")) {
            ("GET", "/v2/userinfo") => ok(r#"{"sub":"P1","name":"Test Person"}"#),
            ("POST", "/rest/images") => {
                ok(r#"{"value":{"uploadUrl":"up/img","image":"urn:li:image:I1"}}"#)
            }
            ("PUT", "/up/img") => ok(""),
            ("POST", "/rest/posts") => Reply {
                status: 201,
                body: String::new(),
                headers: vec![("x-restli-id".into(), "urn:li:share:42".into())],
            },
            _ => Reply {
                status: 404,
                body: "{}".into(),
                headers: vec![],
            },
        }
    });
    let root = Root::new("e2e-posts");
    seed(&root);
    let pictures = root.0.join("home/Pictures");
    std::fs::create_dir_all(&pictures).unwrap();
    let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    png.extend_from_slice(&1200u32.to_be_bytes());
    png.extend_from_slice(&630u32.to_be_bytes());
    let shot = pictures.join("recorder.png");
    std::fs::write(&shot, &png).unwrap();
    let cfg = root.0.join("config/katniss/config.toml");
    let mut toml = std::fs::read_to_string(&cfg).unwrap();
    toml.push_str(&format!(
        "\n[social]\nsecrets = \"file\"\nmedia_dirs = [\"~/Pictures\"]\n\n[social.linkedin]\napi_base = \"{}\"\n",
        li.base
    ));
    std::fs::write(&cfg, toml).unwrap();
    let secrets = root.0.join("config/katniss/secrets");
    std::fs::create_dir_all(&secrets).unwrap();
    std::fs::write(secrets.join("social-linkedin-client-id"), "cid").unwrap();
    std::fs::write(secrets.join("social-linkedin-client-secret"), "sec").unwrap();
    std::fs::write(
        secrets.join("social-linkedin-token"),
        json!({"access_token": "tok", "expires_at": now() + 52 * 86_400}).to_string(),
    )
    .unwrap();

    let panel = MockPanel::start(&root.0.join("katniss-panel"));
    panel.set_capabilities(&["extensions", "ext-ui-2", "ext-ui-3", "ext-ui-4"]);
    let _daemon = Proc(root.command(&katnissd_bin(), &panel.path).spawn().unwrap());
    wait_for("katnissd's socket", 15, || {
        root.socket().exists().then_some(())
    });
    // Who the token belongs to, as the CLI's sign-in does.
    let who = {
        use std::io::{BufRead, Write};
        let mut s = std::os::unix::net::UnixStream::connect(root.socket()).unwrap();
        let mut r = std::io::BufReader::new(s.try_clone().unwrap());
        let mut send = |v: Value| -> Value {
            writeln!(s, "{v}").unwrap();
            let mut l = String::new();
            r.read_line(&mut l).unwrap();
            serde_json::from_str(&l).unwrap()
        };
        send(
            json!({"id": 1, "op": "hello", "protocol": katniss_core::proto::PROTOCOL, "client": "test"}),
        );
        send(json!({"id": 2, "op": "social_refresh", "platform": "linkedin"}))
    };
    assert_eq!(who["account"], "Test Person", "{who}");
    let mut ext = root.command(Path::new(env!("CARGO_BIN_EXE_katniss")), &panel.path);
    ext.arg("panel-ext");
    let _ext = Proc(ext.spawn().unwrap());
    let reg = panel
        .wait_for(Duration::from_secs(10), |v| v["op"] == "ext_register")
        .expect("ext_register");
    assert!(reg["commands"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c["id"] == "posts" && c["icon"] == "send"));
    let media_view = reg["views"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["id"] == "media")
        .expect("the Recent media grid");
    assert_eq!(media_view["layout"], "grid");

    // Write: the composer, its Media offering the newest picture.
    panel.push_event(
        json!({"event": "ext_view_open", "view_session": 3, "view_id": "posts", "params": {}}),
    );
    let rows = last_for(&panel, "ext_view_rows", 3, "the Write rows", |v| {
        v["rows"]
            .as_array()
            .is_some_and(|r| r.iter().any(|x| x["id"] == "pn|new"))
    });
    assert!(
        rows["rows"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["id"] != "pn|signin"),
        "signed in: no sign-in row"
    );
    assert!(rows["status"]
        .as_str()
        .unwrap()
        .contains("LinkedIn sign-in lasts 5"));
    panel.push_event(json!({"event": "ext_preview_request", "request_id": 801, "row_id": "pn|new", "view_session": 3}));
    let form = wait_for("the composer", 20, || {
        rows_for(&panel, "ext_preview", "request_id", 801)
    });
    let fields = form["preview"]["fields"].as_array().unwrap().clone();
    let media = fields.iter().find(|f| f["id"] == "media").unwrap();
    assert_eq!(media["kind"], "tags");
    assert_eq!(
        media["options"][0],
        json!({"id": shot.display().to_string(), "label": "recorder.png"})
    );

    // Show the preview: the post waits, the scope moves to Waiting.
    let text = "Shipped the recorder (finally) #rust\n\n*not bold*";
    panel.push_event(json!({"event": "ext_action", "row_id": "pn|new", "action_id": "post-preview", "view_session": 3,
        "form": {"text": text, "media": [shot.display().to_string()], "alt": "The recorder's window", "visibility": "public"}}));
    toast_with(&panel, "exactly what goes to LinkedIn");
    wait_for("the scope moves to Waiting", 20, || {
        panel.received().into_iter().find(|v| {
            v["op"] == "ext_view_state" && v["view_session"] == 3 && v["scope"] == "waiting"
        })
    });
    let waiting = last_for(&panel, "ext_view_rows", 3, "the waiting post", |v| {
        v["rows"].as_array().is_some_and(|r| {
            r.iter()
                .any(|x| x["id"].as_str().is_some_and(|i| i.starts_with("po|")))
        })
    });
    let row = waiting["rows"][0].clone();
    assert_eq!(row["title"], "Shipped the recorder (finally) #rust");
    assert_eq!(row["actions"][0]["id"], "post");
    assert_eq!(row["accessories"][0]["text"], "1 image");
    let id = row["id"].as_str().unwrap().to_string();
    panel.push_event(
        json!({"event": "ext_preview_request", "request_id": 802, "row_id": id, "view_session": 3}),
    );
    let p = wait_for("the post's preview", 20, || {
        rows_for(&panel, "ext_preview", "request_id", 802)
    });
    let blocks = p["preview"]["blocks"].as_array().unwrap();
    assert_eq!(
        blocks[0]["html"], "Shipped the recorder (finally) #rust",
        "{p}"
    );
    assert_eq!(
        blocks[1]["html"], "*not bold*",
        "nothing is read as Markdown"
    );
    let image = blocks.iter().find(|b| b["type"] == "image").unwrap();
    assert_eq!(image["path"], shot.display().to_string());
    assert_eq!(image["alt"], "The recorder's window");
    assert_eq!(p["preview"]["title"], "LinkedIn post");
    assert_eq!(li.count("POST /rest/posts"), 0, "nothing before ↵");

    // ↵ posts it once; the picture is uploaded once; a second ↵ sends nothing.
    panel.push_event(
        json!({"event": "ext_action", "row_id": id, "action_id": "post", "view_session": 3}),
    );
    toast_with(&panel, "Posting to LinkedIn");
    let db = rusqlite::Connection::open(root.db()).unwrap();
    wait_for("the post on LinkedIn", 30, || {
        let st: String = db
            .query_row(
                "SELECT state FROM posts ORDER BY id DESC LIMIT 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        (st == "posted").then_some(())
    });
    assert_eq!(li.count("POST /rest/posts"), 1);
    assert_eq!(li.count("PUT /up/img"), 1);
    let url: String = db
        .query_row("SELECT url FROM post_targets", [], |r| r.get(0))
        .unwrap();
    assert_eq!(url, "https://www.linkedin.com/feed/update/urn:li:share:42/");
    panel.push_event(
        json!({"event": "ext_action", "row_id": id, "action_id": "post", "view_session": 3}),
    );
    wait_for("the second ↵ answered", 20, || {
        panel.received().into_iter().find(|v| {
            v["op"] == "ext_toast"
                && v["text"].as_str().is_some_and(|t| {
                    t.starts_with("Not posted again: It was posted to LinkedIn today")
                })
        })
    });
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(li.count("POST /rest/posts"), 1, "↵ twice posts once");

    // Sent: the post with its link.
    panel.push_event(
        json!({"event": "ext_view_query", "view_session": 3, "text": "", "filter": "sent"}),
    );
    let sent = last_for(&panel, "ext_view_rows", 3, "the Sent scope", |v| {
        v["rows"]
            .as_array()
            .is_some_and(|r| r.iter().any(|x| x["glyph"]["kind"] == "tick"))
    });
    assert_eq!(sent["rows"][0]["actions"][0]["id"], "open");

    // Settings › Integrations: the LinkedIn card and the projects posts may use.
    panel.push_event(
        json!({"event": "ext_view_open", "view_session": 9, "view_id": "settings", "params": {}}),
    );
    panel.push_event(
        json!({"event": "ext_view_query", "view_session": 9, "text": "", "filter": "integrations"}),
    );
    let s = last_for(&panel, "ext_view_rows", 9, "the LinkedIn card", |v| {
        v["rows"]
            .as_array()
            .is_some_and(|r| r.iter().any(|x| x["id"] == "sl|linkedin"))
    });
    let card = s["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["id"] == "sl|linkedin")
        .unwrap();
    assert_eq!(card["accessories"][0]["text"], "On");
    assert_eq!(card["subtitle"], "as Test Person");
    let project = s["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["id"] == "pp|1")
        .expect("ledger");
    assert_eq!(project["actions"][0]["id"], "public");
    panel.push_event(
        json!({"event": "ext_action", "row_id": "pp|1", "action_id": "public", "view_session": 9}),
    );
    toast_with(&panel, "ledger is public");
    let public: i64 = db
        .query_row("SELECT public FROM projects WHERE id=1", [], |r| r.get(0))
        .unwrap();
    assert_eq!(public, 1);
    rows_follow_the_design_system(&panel);
}

/// A26.8 (the canvas's 3A–3B): the Routines view lists routines needs-you first, its detail says what it watches, what
/// waits, today and what it may do; Pause is the daemon's op and Undo from its toast resumes it; the log is pushed.
#[test]
fn routines_are_listed_detailed_paused_with_undo_and_their_log_is_pushed() {
    let root = Root::new("e2e-rt");
    seed(&root);
    {
        let c = katniss_core::db::open(&root.db()).unwrap();
        let card = json!({"name": "Slack desk", "purpose": "Answer payout questions.",
            "trigger": {"kind": "source", "source": "slack", "where": "#artist-support", "conversations": [], "check_minutes": 2},
            "rules": ["FAQ answers: reply in the thread.", "Anything else: ask the person."],
            "on_its_own": [{"tool": "slack_post_message", "when": "rule 1"}], "asks_first": [], "never": ["Promise a date."],
            "digest": [], "hours": null, "daily_requests": 150});
        c.execute(
            "INSERT INTO routines(id, name, state, version, card, started_version, checked_version, check_ok, cursor_at,
                                  fired_at, created_at, updated_at) VALUES(1, 'Slack desk', 'live', 1, ?1, 1, 1, 1, ?2, ?2, ?2, ?2)",
            rusqlite::params![card.to_string(), now()],
        )
        .unwrap();
        c.execute(
            "INSERT INTO routines(id, name, state, version, card, created_at, updated_at) VALUES(2, 'Morning brief', 'paused', 1, ?1, ?2, ?2)",
            rusqlite::params![json!({"name": "Morning brief", "purpose": "Say what is due.", "rules": ["Due first."],
                "trigger": {"kind": "schedule", "times": ["09:30"], "days": ["mon","tue","wed","thu","fri"], "every_minutes": null},
                "on_its_own": [], "asks_first": [], "never": [], "digest": [], "hours": null, "daily_requests": 20}).to_string(), now()],
        )
        .unwrap();
        let v1 = json!({"name": "Slack desk", "rules": ["FAQ answers: reply in the thread."], "on_its_own": [], "trigger": {"kind": "source", "source": "slack"}});
        c.execute(
            "INSERT INTO routine_versions(routine, version, card, why, at) VALUES(1, 1, ?1, NULL, ?3), (1, 2, ?2, 'a rule from your answer', ?3)",
            rusqlite::params![v1.to_string(), card.to_string(), now()],
        )
        .unwrap();
        c.execute(
            "INSERT INTO routine_events(routine, kind, level, title, detail, state, at) VALUES
               (1, 'asked', 'needs_you', 'Who answers Kabir''s zero payout?', '{\"would\": \"Tell him December\"}', 'open', ?1),
               (1, 'acted', 'routine', 'Answered Mara about the payout date', '{\"why\": \"rule 1\"}', NULL, ?1)",
            [now()],
        )
        .unwrap();
    }
    let panel = MockPanel::start(&root.0.join("katniss-panel"));
    panel.set_capabilities(&["extensions", "ext-ui-2", "ext-ui-3"]);
    let _daemon = Proc(root.command(&katnissd_bin(), &panel.path).spawn().unwrap());
    wait_for("katnissd's socket", 15, || {
        root.socket().exists().then_some(())
    });
    let mut ext = root.command(Path::new(env!("CARGO_BIN_EXE_katniss")), &panel.path);
    ext.arg("panel-ext");
    let _ext = Proc(ext.spawn().unwrap());
    let reg = panel
        .wait_for(Duration::from_secs(10), |v| v["op"] == "ext_register")
        .expect("ext_register");
    let view = reg["views"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["id"] == "routines")
        .expect("the view")
        .clone();
    assert_eq!(view["layout"], "list-detail", "{view}");
    assert!(reg["commands"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c["id"] == "routines" && c["icon"] == "refresh-cw"));

    panel.push_event(
        json!({"event": "ext_view_open", "view_session": 41, "view_id": "routines", "params": {}}),
    );
    let v = wait_for("the routines", 10, || {
        rows_for(&panel, "ext_view_rows", "view_session", 41)
    });
    let rows = v["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 2, "{v}");
    assert_eq!(rows[0]["title"], "Slack desk", "needs you first");
    assert_eq!(rows[0]["group"], "Needs you");
    assert_eq!(rows[0]["accessories"][0]["text"], "1 waiting");
    assert_eq!(rows[1]["group"], "Paused");
    assert!(
        v["status"]
            .as_str()
            .unwrap_or("")
            .contains("2 routines · 1 need you"),
        "{v}"
    );
    rows_follow_the_design_system(&panel);

    panel.push_event(json!({"event": "ext_preview_request", "request_id": 4101, "row_id": "rt|1", "view_session": 41}));
    let p = wait_for("its detail", 10, || {
        rows_for(&panel, "ext_preview", "request_id", 4101)
    });
    let labels: Vec<String> = p["preview"]["properties"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|x| x["label"].as_str().map(String::from))
        .collect();
    for want in ["Status", "Watches", "Asks", "Today", "On its own", "Costs"] {
        assert!(labels.iter().any(|l| l == want), "{want}: {labels:?}");
    }
    assert!(
        p["preview"]["markdown"]
            .as_str()
            .unwrap()
            .contains("1. FAQ answers"),
        "{p}"
    );

    panel.push_event(
        json!({"event": "ext_action", "row_id": "rt|1", "action_id": "pause", "view_session": 41}),
    );
    let t = toast_with(&panel, "Slack desk is paused");
    assert_eq!(t["action"]["id"], "undo", "{t}");
    let state = || {
        rusqlite::Connection::open(root.db())
            .unwrap()
            .query_row("SELECT state FROM routines WHERE id = 1", [], |r| {
                r.get::<_, String>(0)
            })
            .unwrap()
    };
    assert_eq!(state(), "paused");
    panel.push_event(
        json!({"event": "ext_action", "row_id": "toast", "action_id": "undo", "view_session": 41}),
    );
    wait_for("undo resumed it", 10, || (state() == "live").then_some(()));

    // Its rules, numbered, and its history: what each version changed (3C).
    panel.push_event(json!({"event": "ext_view_open", "view_session": 43, "view_id": "routine_rules", "params": {"routine": 1}}));
    let rules = wait_for("its rules", 10, || {
        rows_for(&panel, "ext_view_rows", "view_session", 43)
    });
    assert_eq!(
        rules["rows"][1]["title"], "2. Anything else: ask the person.",
        "{rules}"
    );
    panel.push_event(
        json!({"event": "ext_view_query", "view_session": 43, "text": "", "filter": "history"}),
    );
    let hist = wait_for("its history", 10, || {
        panel.received().into_iter().rev().find(|v| {
            v["op"] == "ext_view_rows" && v["view_session"] == 43 && v["rows"][0]["id"] == "rv|1|2"
        })
    });
    assert!(
        hist["rows"][0]["title"]
            .as_str()
            .unwrap()
            .contains("a rule from your answer"),
        "{hist}"
    );
    panel.push_event(json!({"event": "ext_preview_request", "request_id": 4301, "row_id": "rv|1|2", "view_session": 43}));
    let d = wait_for("a version's changes", 10, || {
        rows_for(&panel, "ext_preview", "request_id", 4301)
    });
    let md = d["preview"]["markdown"].as_str().unwrap();
    assert!(
        md.contains("+ rule: Anything else: ask the person.")
            && md.contains("+ on its own: slack post message (rule 1)"),
        "{md}"
    );
    // Settings → Agents carries a row that opens them (3D).
    panel.push_event(
        json!({"event": "ext_view_open", "view_session": 44, "view_id": "settings", "params": {}}),
    );
    let st = wait_for("settings", 10, || {
        rows_for(&panel, "ext_view_rows", "view_session", 44)
    });
    let row = st["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == "rtset")
        .expect("Your routines")
        .clone();
    assert_eq!(row["actions"][0]["push"]["view_id"], "routines");
    assert_eq!(row["accessories"][0]["text"], "1 need you");
    panel.push_event(json!({"event": "ext_view_open", "view_session": 42, "view_id": "routine_log", "params": {"routine": 1}}));
    let log = wait_for("its log", 10, || {
        rows_for(&panel, "ext_view_rows", "view_session", 42)
    });
    let titles: Vec<&str> = log["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|r| r["title"].as_str())
        .collect();
    assert!(
        titles.contains(&"Answered Mara about the payout date"),
        "{titles:?}"
    );
    rows_follow_the_design_system(&panel);
}
