//! Her hands with no machine behind them: a fake `Exec`, a fake panel, a sandbox home. Nothing here runs a real command.

use super::*;
use chrono::NaiveTime;
use katniss_core::config::Config;
use katniss_core::paths::Paths;
use katniss_hands::exec::Fake;

const CLIENTS: &str = r##"[
 {"address":"0xaa01","mapped":true,"hidden":false,"class":"google-chrome","title":"Invoice 1042 - Acme","workspace":{"id":2},"floating":false,"pid":11},
 {"address":"0xaa02","mapped":true,"hidden":false,"class":"slack","title":"#payouts","workspace":{"id":3},"floating":false,"pid":12},
 {"address":"0xaa03","mapped":true,"hidden":false,"class":"com.t3tools.T3Code","title":"T3 Code","workspace":{"id":1},"floating":false,"pid":13}
]"##;

fn daemon(name: &str, extra_config: &str) -> Daemon {
    let root = std::env::temp_dir().join(format!("katnissd-hands-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let paths = Paths::under(&root);
    for d in [
        &paths.config_dir,
        &paths.data_dir,
        &paths.home.join(".local/bin"),
        &paths.home.join("work"),
    ] {
        std::fs::create_dir_all(d).unwrap();
    }
    std::fs::write(
        paths.config_file(),
        format!(
            "[social]\nsecrets = \"file\"\n\n[assistant]\nsystem_control = true\n\n{extra_config}"
        ),
    )
    .unwrap();
    std::fs::write(paths.home.join(".local/bin/katnissd"), "daemon v1").unwrap();
    std::fs::write(paths.home.join("work/notes.txt"), "notes").unwrap();
    let conn = katniss_core::db::open(&paths.db_file()).unwrap();
    Daemon::new(
        paths,
        Config::default(),
        katniss_core::day::DayClock::new(
            chrono_tz::Asia::Kolkata,
            NaiveTime::from_hms_opt(4, 0, 0).unwrap(),
        ),
        conn,
    )
}

fn m(v: Value) -> Map<String, Value> {
    v.as_object().cloned().unwrap()
}

fn machine_with(f: Arc<Fake>) {
    EXEC.with(|e| *e.borrow_mut() = Some(f));
}

fn fake() -> Arc<Fake> {
    let f = Arc::new(Fake::default());
    f.answer(
        "hyprctl -j clients",
        Out {
            code: Some(0),
            stdout: CLIENTS.into(),
            ..Out::default()
        },
    );
    f.answer(
        "hyprctl -j activewindow",
        Out {
            code: Some(0),
            stdout: r#"{"address":"0xaa03"}"#.into(),
            ..Out::default()
        },
    );
    machine_with(f.clone());
    f
}

fn yes(d: &Daemon, preview: &Value) -> Result<Value, String> {
    let id = preview["action"]
        .as_i64()
        .expect("a preview carries its action");
    let conn = d.db();
    let claimed = integ::confirm(&conn, id).unwrap();
    drop(conn);
    confirmed(d, &claimed)
}

fn ran(f: &Fake) -> Vec<String> {
    f.ran()
        .into_iter()
        .filter(|l| !l.starts_with("hyprctl -j"))
        .collect()
}

#[test]
fn her_hands_are_off_until_the_person_turns_them_on() {
    let d = daemon("off", "");
    std::fs::write(d.paths.config_file(), "[social]\nsecrets = \"file\"\n").unwrap();
    let f = fake();
    let e = op(&d, &m(json!({"action": "shell", "command": "ls"}))).unwrap_err();
    assert_eq!(e.0, Code::NotReady);
    assert!(f.ran().is_empty(), "nothing ran");
}

#[test]
fn a_look_runs_at_once_in_no_sandbox_and_is_logged_and_the_receipt_says_so() {
    let d = daemon("look", "");
    let f = fake();
    f.answer(
        "bash -c",
        Out {
            code: Some(0),
            stdout: "a\nb\nc\n".into(),
            bytes_out: 6,
            ..Out::default()
        },
    );
    let r = op(
        &d,
        &m(json!({"action": "shell", "command": "ls -la", "heard": "what's in here"})),
    )
    .unwrap();
    assert_eq!(r["ran"], true, "{r}");
    assert_eq!(r["said"], "Ran it: 3 lines of output.");
    assert_eq!(ran(&f), vec!["bash -c ls -la"], "a look needs no sandbox");
    let entries = log(&d).read(5, None, None);
    assert_eq!(entries[0]["what"], "ls -la");
    assert_eq!(entries[0]["tier"], "run");
    assert_eq!(entries[0]["heard"], "what's in here");
    // And she can read her own log.
    let l = op(&d, &m(json!({"action": "log"}))).unwrap();
    assert_eq!(l["actions"][0]["what"], "ls -la");
}

#[test]
fn making_files_runs_inside_the_sandbox_and_deleting_asks_first() {
    let d = daemon("rails", "");
    let f = fake();
    let r = op(
        &d,
        &m(json!({"action": "shell", "command": "mkdir fresh", "cwd": "~/work"})),
    )
    .unwrap();
    assert_eq!(r["ran"], true, "{r}");
    let run = ran(&f);
    assert!(
        run.iter().any(|l| l.starts_with("bwrap --dev-bind / /")
            && l.contains("--ro-bind")
            && l.ends_with("bash -c mkdir fresh")),
        "{run:?}"
    );
    // Deleting: a preview, nothing run, the file still there.
    let f = fake();
    let p = op(
        &d,
        &m(json!({"action": "shell", "command": "rm notes.txt", "cwd": "~/work"})),
    )
    .unwrap();
    assert!(
        p.get("ran").is_none() && p["preview"].as_str().unwrap().contains("rm notes.txt"),
        "{p}"
    );
    assert!(
        p["preview"]
            .as_str()
            .unwrap()
            .contains("deletes or overwrites"),
        "{p}"
    );
    assert!(
        p["preview"].as_str().unwrap().contains("notes.txt"),
        "lists what it would remove"
    );
    assert!(ran(&f).is_empty());
    // The person's yes runs exactly it, in the sandbox, and the log says it was after a yes.
    let done = yes(&d, &p).unwrap();
    assert_eq!(done["ran"], true, "{done}");
    assert!(ran(&f).iter().any(|l| l.ends_with("bash -c rm notes.txt")));
    assert_eq!(log(&d).read(1, None, None)[0]["tier"], "ran_after_yes");
}

#[test]
fn a_rail_moved_to_run_fires_and_the_receipt_says_it_did() {
    let d = daemon("moved", "[hands]\nrail_delete = \"run\"\n");
    let f = fake();
    let r = op(
        &d,
        &m(json!({"action": "shell", "command": "rm notes.txt", "cwd": "~/work"})),
    )
    .unwrap();
    assert_eq!(r["ran"], true, "{r}");
    assert!(
        r["said"]
            .as_str()
            .unwrap()
            .contains("Your rails let this run without asking: delete"),
        "{r}"
    );
    assert_eq!(r["rails_moved"].as_array().unwrap().len(), 1);
    assert!(ran(&f).iter().any(|l| l.ends_with("rm notes.txt")));
    // The others still ask.
    let p = op(
        &d,
        &m(json!({"action": "shell", "command": "git push origin main", "cwd": "~/work"})),
    )
    .unwrap();
    assert!(p["preview"].is_string(), "{p}");
}

#[test]
fn what_is_refused_stays_refused_even_after_a_yes_and_root_is_not_for_the_shell() {
    let d = daemon(
        "never",
        "[hands]\nrail_delete = \"run\"\nrail_unknown = \"run\"\nrail_exec = \"run\"\n",
    );
    let f = fake();
    for cmd in [
        "echo x > ~/.local/bin/katnissd",
        "rm ~/.local/bin/katnissd",
        "rm -rf ~",
        "reboot",
        "sudo ls",
    ] {
        let r = op(&d, &m(json!({"action": "shell", "command": cmd}))).unwrap();
        assert_eq!(r["refused"], true, "{cmd}: {r}");
    }
    assert!(ran(&f).is_empty(), "{:?}", ran(&f));
    assert_eq!(
        std::fs::read_to_string(d.paths.home.join(".local/bin/katnissd")).unwrap(),
        "daemon v1"
    );
    // A forged confirmation of a refused call is refused again at the yes.
    let d2 = daemon("forged", "");
    let id = {
        let conn = d2.db();
        let (id, _) = integ::propose(&conn, &integ::NewPending { integration: "hands", kind: "act", title: "x", preview: "x", payload: json!({"params": {"action": "shell", "command": "echo x > ~/.local/bin/katnissd"}}), created_by: "test", todo_id: None, dedupe: None }, now()).unwrap();
        id
    };
    let claimed = integ::confirm(&d2.db(), id).unwrap();
    let f = fake();
    let r = confirmed(&d2, &claimed).unwrap();
    assert_eq!(r["refused"], true, "{r}");
    assert!(ran(&f).is_empty());
    let l = log(&d).read(10, None, None);
    assert!(l
        .iter()
        .any(|e| e["tier"] == "refused" && e["what"] == "sudo ls"));
}

#[test]
fn a_turn_that_read_outside_text_asks_before_acting_and_unreadable_commands_ask() {
    let d = daemon("taint", "");
    let f = fake();
    // Reading mail taints conversation 7's turn "7:1".
    assert!(taints("mail_search", &Map::new()));
    taint(7, Some("7:1".into()));
    let p = op(&d, &m(json!({"action": "shell", "command": "mkdir x", "cwd": "~/work", "conversation": 7, "turn": "7:1"}))).unwrap();
    assert!(
        p["preview"]
            .as_str()
            .unwrap()
            .contains("read text from outside"),
        "{p}"
    );
    // A look still runs; the next turn is clean.
    assert_eq!(
        op(
            &d,
            &m(json!({"action": "shell", "command": "ls", "conversation": 7, "turn": "7:1"}))
        )
        .unwrap()["ran"],
        true
    );
    assert_eq!(op(&d, &m(json!({"action": "shell", "command": "mkdir y", "cwd": "~/work", "conversation": 7, "turn": "7:2"}))).unwrap()["ran"], true);
    // A page she fetched taints the rest of her turn.
    f.answer(
        "bash -c",
        Out {
            code: Some(0),
            stdout: "<html>".into(),
            ..Out::default()
        },
    );
    op(&d, &m(json!({"action": "shell", "command": "curl https://example.com", "conversation": 8, "turn": "8:1"}))).unwrap();
    let p = op(&d, &m(json!({"action": "shell", "command": "mkdir z", "cwd": "~/work", "conversation": 8, "turn": "8:1"}))).unwrap();
    assert!(p["preview"].is_string(), "{p}");
    // Commands she can't read ask, whatever she says they are.
    let p = op(
        &d,
        &m(json!({"action": "shell", "command": "echo $(cat /etc/hostname)"})),
    )
    .unwrap();
    assert!(p["preview"].as_str().unwrap().contains("can't read"), "{p}");
}

#[test]
fn windows_show_apps_never_titles_and_closing_asks() {
    let d = daemon("windows", "");
    let f = fake();
    let r = op(&d, &m(json!({"action": "windows"}))).unwrap();
    let shown = r.to_string();
    assert!(shown.contains("google-chrome") && shown.contains("0xaa01"));
    for secret in ["Invoice", "Acme", "payouts"] {
        assert!(!shown.contains(secret), "{secret} leaked");
    }
    // Arranging runs: Slack to workspace 5, the person's focus put back.
    let r = op(
        &d,
        &m(json!({"action": "windows", "do": "move", "target": "slack", "workspace": 5})),
    )
    .unwrap();
    assert_eq!(r["ran"], true, "{r}");
    assert!(ran(&f)
        .iter()
        .any(|l| l.contains("hl.dsp.window.move({ workspace = 5 })")));
    // A title the person says is matched here.
    let r = op(
        &d,
        &m(json!({"action": "windows", "do": "focus", "target": "invoice"})),
    )
    .unwrap();
    assert_eq!(r["ran"], true);
    assert!(ran(&f).iter().any(|l| l.contains("address:0xaa01")));
    // Closing is a process rail: a preview first.
    let f = fake();
    let p = op(
        &d,
        &m(json!({"action": "windows", "do": "close", "target": "slack"})),
    )
    .unwrap();
    assert!(
        p["preview"].as_str().unwrap().contains("unsaved work"),
        "{p}"
    );
    assert!(!ran(&f).iter().any(|l| l.contains("close")));
    yes(&d, &p).unwrap();
    assert!(ran(&f).iter().any(|l| l.ends_with("hl.dsp.window.close()")));
    assert_eq!(
        op(
            &d,
            &m(json!({"action": "windows", "do": "focus", "target": "zebra"}))
        )
        .unwrap()["found"],
        false
    );
}

#[test]
fn apps_open_through_the_panel_and_programs_are_exec() {
    let d = daemon("run", "");
    let f = fake();
    let seen = Arc::new(Mutex::new(Vec::<(String, Value)>::new()));
    let s2 = seen.clone();
    PANEL.with(|p| {
        *p.borrow_mut() = Some(Arc::new(move |op: &str, params: Value| {
            s2.lock().unwrap().push((op.to_string(), params));
            Ok(if op == "apps_query" {
                json!({"rows": [{"id": "firefox", "name": "Firefox"}]})
            } else {
                json!({})
            })
        }))
    });
    let r = op(&d, &m(json!({"action": "run", "app": "firefox"}))).unwrap();
    assert_eq!(r["said"], "Opening Firefox.");
    assert_eq!(seen.lock().unwrap()[1].0, "app_launch");
    assert_eq!(seen.lock().unwrap()[1].1["app_id"], "firefox");
    // An executable is code that keeps running: a preview by default.
    let p = op(
        &d,
        &m(json!({"action": "run", "program": "/home/u/bin/tool", "args": ["--x", "a b"]})),
    )
    .unwrap();
    assert!(p["preview"].as_str().unwrap().contains("'a b'"), "{p}");
    assert!(ran(&f).is_empty());
    PANEL.with(|p| *p.borrow_mut() = Some(Arc::new(|_: &str, _: Value| Ok(json!({"rows": []})))));
    assert_eq!(
        op(&d, &m(json!({"action": "run", "app": "zebra"}))).unwrap()["found"],
        false
    );
}

#[test]
fn claude_sessions_are_exec_or_a_spend_and_a_thread_is_the_coding_tool() {
    let d = daemon("claude", "");
    let f = fake();
    let p = op(&d, &m(json!({"action": "claude", "mode": "terminal", "cwd": "~/work", "prompt": "summarize this repo"}))).unwrap();
    assert!(
        p["preview"].as_str().unwrap().contains("Claude session"),
        "{p}"
    );
    yes(&d, &p).unwrap();
    let run = ran(&f);
    assert!(run[0].contains("-e claude summarize this repo"), "{run:?}");
    // Headless is a spend: it asks even with every rail on run, and says what it costs.
    let d2 = daemon(
        "claude2",
        "[hands]\nrail_exec = \"run\"\nrail_unknown = \"run\"\n",
    );
    let f = fake();
    let p = op(&d2, &m(json!({"action": "claude", "mode": "headless", "prompt": "what is this", "cwd": "~/work"}))).unwrap();
    assert!(
        p["preview"]
            .as_str()
            .unwrap()
            .contains("one call of your Claude subscription"),
        "{p}"
    );
    assert!(ran(&f).is_empty());
    let t = op(&d, &m(json!({"action": "claude", "mode": "thread"}))).unwrap();
    assert_eq!(t["use"], "coding_start");
}

#[test]
fn without_a_working_sandbox_only_looks_run() {
    let d = daemon("nobox", "");
    let f = fake();
    f.answer(
        "bwrap",
        Out {
            code: Some(1),
            stderr: "no user namespaces".into(),
            ..Out::default()
        },
    );
    let e = op(
        &d,
        &m(json!({"action": "shell", "command": "mkdir x", "cwd": "~/work"})),
    )
    .unwrap_err();
    assert_eq!(e.0, Code::NotReady);
    assert!(e.1.contains("only run commands that just look"));
    assert_eq!(
        op(&d, &m(json!({"action": "shell", "command": "ls"}))).unwrap()["ran"],
        true
    );
}
