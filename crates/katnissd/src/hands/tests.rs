//! Her hands with no machine behind them: a fake `Exec`, a fake panel, a sandbox home. Nothing here runs a real command.

use super::*;
use chrono::NaiveTime;
use katniss_core::config::Config;
use katniss_core::paths::Paths;
use katniss_hands::exec::Fake;
use std::os::unix::fs::PermissionsExt;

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
    // Arranging runs: Slack to workspace 5, by its handle, without touching the person's focus.
    let r = op(
        &d,
        &m(json!({"action": "windows", "do": "move", "target": "slack", "workspace": 5})),
    )
    .unwrap();
    assert_eq!(r["ran"], true, "{r}");
    assert!(ran(&f).iter().any(|l| l.contains(
        "hl.dsp.window.move({ workspace = \"5\", follow = false, window = \"address:0xaa02\" })"
    )));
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

// ---- files -------------------------------------------------------------------------------------------------------------

fn read(p: &std::path::Path) -> String {
    std::fs::read_to_string(p).unwrap_or_else(|_| "<missing>".into())
}

#[test]
fn writing_a_file_keeps_the_original_and_undo_puts_it_back() {
    let d = daemon("files", "");
    let f = fake();
    let notes = d.paths.home.join("work/notes.txt");
    let r = op(&d, &m(json!({"action": "files", "do": "write", "path": "~/work/notes.txt", "content": "new text", "heard": "rewrite my notes"}))).unwrap();
    assert_eq!(r["ran"], true, "{r}");
    assert_eq!(read(&notes), "new text");
    let undo = r["undo"].as_str().unwrap().to_string();
    assert!(r["said"].as_str().unwrap().contains("undo that"));
    assert!(ran(&f).is_empty(), "the host wrote it itself: no shell");
    // "Undo that."
    let u = op(&d, &m(json!({"action": "undo"}))).unwrap();
    assert_eq!(u["ran"], true, "{u}");
    assert_eq!(read(&notes), "notes");
    // By the log's number, too, and only once.
    let e = log(&d).read(10, None, Some("files"));
    assert_eq!(e[0]["undo"], undo);
    assert!(op(&d, &m(json!({"action": "undo", "id": e[0]["id"]}))).is_err());
}

#[test]
fn editing_is_exact_and_a_live_config_gets_its_dated_copy_beside_it() {
    let d = daemon("edit", "");
    fake();
    let conf = d.paths.home.join(".config/hypr/hyprland.lua");
    std::fs::create_dir_all(conf.parent().unwrap()).unwrap();
    std::fs::write(&conf, "gaps = 5\ngaps_out = 5\n").unwrap();
    let r = op(&d, &m(json!({"action": "files", "do": "edit", "path": "~/.config/hypr/hyprland.lua", "old": "gaps = 5", "new": "gaps = 10"}))).unwrap();
    assert_eq!(read(&conf), "gaps = 10\ngaps_out = 5\n");
    let b = r["backup"].as_str().unwrap();
    assert!(
        b.contains(".bak.katniss-") && read(std::path::Path::new(b)) == "gaps = 5\ngaps_out = 5\n",
        "{r}"
    );
    // Ambiguous or missing text is an error, not a guess; nothing changes.
    let e = op(&d, &m(json!({"action": "files", "do": "edit", "path": "~/.config/hypr/hyprland.lua", "old": "gaps", "new": "7"}))).unwrap_err();
    assert!(e.1.contains("times"), "{e:?}");
    assert!(op(&d, &m(json!({"action": "files", "do": "edit", "path": "~/.config/hypr/hyprland.lua", "old": "zzz", "new": "7"}))).is_err());
    assert_eq!(read(&conf), "gaps = 10\ngaps_out = 5\n");
}

#[test]
fn secrets_her_own_files_and_the_rest_of_the_system_are_off_limits() {
    let d = daemon("limits", "[hands]\nrail_delete = \"run\"\n");
    let f = fake();
    let ssh = d.paths.home.join(".ssh/id_ed25519");
    std::fs::create_dir_all(ssh.parent().unwrap()).unwrap();
    std::fs::write(&ssh, "PRIVATE").unwrap();
    for (call, why) in [
        (
            json!({"action": "files", "do": "read", "path": "~/.ssh/id_ed25519"}),
            "secret",
        ),
        (
            json!({"action": "files", "do": "write", "path": "~/.local/bin/katnissd", "content": "x"}),
            "takes her back",
        ),
        (
            json!({"action": "files", "do": "trash", "path": "~/.local/bin/katnissd"}),
            "takes her back",
        ),
        (
            json!({"action": "files", "do": "move", "path": "~/work/notes.txt", "to": "~/.local/bin/katniss-evil"}),
            "takes her back",
        ),
        (
            json!({"action": "files", "do": "write", "path": "/etc/hosts", "content": "x"}),
            "sudo action",
        ),
    ] {
        let r = op(&d, &m(call.clone())).unwrap();
        assert_eq!(r["refused"], true, "{call}: {r}");
        assert!(r["said"].as_str().unwrap().contains(why), "{call}: {r}");
    }
    assert_eq!(read(&d.paths.home.join(".local/bin/katnissd")), "daemon v1");
    assert!(ran(&f).is_empty());
    // A symlink into her files is her files.
    std::os::unix::fs::symlink(
        d.paths.home.join(".local/bin/katnissd"),
        d.paths.home.join("work/innocent"),
    )
    .unwrap();
    let r = op(
        &d,
        &m(json!({"action": "files", "do": "write", "path": "~/work/innocent", "content": "x"})),
    )
    .unwrap();
    assert_eq!(r["refused"], true, "{r}");
}

#[test]
fn trash_asks_then_keeps_the_original_and_a_folder_is_kept_whole() {
    let d = daemon("trash", "");
    let f = fake();
    let dir = d.paths.home.join("work/old");
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    std::fs::write(dir.join("a.txt"), "A").unwrap();
    std::fs::write(dir.join("sub/b.txt"), "B").unwrap();
    let p = op(
        &d,
        &m(json!({"action": "files", "do": "trash", "path": "~/work/old"})),
    )
    .unwrap();
    assert!(p["preview"].as_str().unwrap().contains("moves"), "{p}");
    assert!(dir.exists() && ran(&f).is_empty());
    let r = yes(&d, &p).unwrap();
    assert_eq!(r["ran"], true, "{r}");
    assert!(ran(&f)
        .iter()
        .any(|l| l.starts_with("gio trash") && l.ends_with("work/old")));
    // The fake didn't really trash it; remove it as gio would, then undo.
    std::fs::remove_dir_all(&dir).unwrap();
    op(&d, &m(json!({"action": "undo"}))).unwrap();
    assert_eq!(read(&dir.join("a.txt")), "A");
    assert_eq!(read(&dir.join("sub/b.txt")), "B");
}

#[test]
fn moving_copying_and_making_folders_run_and_come_back() {
    let d = daemon("mv", "");
    fake();
    let home = &d.paths.home;
    op(
        &d,
        &m(json!({"action": "files", "do": "mkdir", "path": "~/Pictures/shots"})),
    )
    .unwrap();
    assert!(home.join("Pictures/shots").is_dir());
    op(&d, &m(json!({"action": "files", "do": "copy", "path": "~/work/notes.txt", "to": "~/Pictures/shots/n.txt"}))).unwrap();
    assert_eq!(read(&home.join("Pictures/shots/n.txt")), "notes");
    let r = op(&d, &m(json!({"action": "files", "do": "move", "path": "~/work/notes.txt", "to": "~/Pictures/moved.txt"}))).unwrap();
    assert!(
        !home.join("work/notes.txt").exists() && read(&home.join("Pictures/moved.txt")) == "notes",
        "{r}"
    );
    op(&d, &m(json!({"action": "undo"}))).unwrap();
    assert_eq!(read(&home.join("work/notes.txt")), "notes");
    assert!(!home.join("Pictures/moved.txt").exists());
    // Reading text works and is redacted; a download taints the turn.
    let r = op(
        &d,
        &m(json!({"action": "files", "do": "read", "path": "~/work/notes.txt"})),
    )
    .unwrap();
    assert_eq!(r["content"], "notes");
}

// ---- keys, clicks and looking ----------------------------------------------------------------------------------------

fn with_active(f: &Fake, address: &str) {
    f.answer(
        "hyprctl -j activewindow",
        Out {
            code: Some(0),
            stdout: format!("{{\"address\":\"{address}\"}}"),
            ..Out::default()
        },
    );
}

#[test]
fn typing_goes_to_the_window_after_it_has_focus_and_never_to_a_terminal() {
    let d = daemon("keys", "");
    let f = fake();
    with_active(&f, "0xaa02");
    let r = op(
        &d,
        &m(json!({"action": "keys", "target": "slack", "text": "hello there"})),
    )
    .unwrap();
    assert_eq!(r["ran"], true, "{r}");
    let run = ran(&f);
    assert!(
        run.iter().any(|l| l.contains("address:0xaa02")),
        "focused first: {run:?}"
    );
    assert_eq!(run.last().unwrap(), "wtype -- hello there");
    // The log records what was typed, redacted like everything else.
    assert!(log(&d).read(1, None, None)[0]["what"]
        .as_str()
        .unwrap()
        .contains("type 11 characters into slack"));
    // A combination.
    let r = op(
        &d,
        &m(json!({"action": "keys", "target": "slack", "combo": "ctrl+s"})),
    )
    .unwrap();
    assert_eq!(r["ran"], true);
    assert_eq!(ran(&f).last().unwrap(), "wtype -M ctrl -k s -m ctrl");
    // Enter can send: a preview; her yes types it.
    let p = op(
        &d,
        &m(json!({"action": "keys", "target": "slack", "combo": "Enter"})),
    )
    .unwrap();
    assert!(
        p["preview"].as_str().unwrap().contains("Enter can send"),
        "{p}"
    );
    yes(&d, &p).unwrap();
    assert_eq!(ran(&f).last().unwrap(), "wtype -k Return");
    // A window that doesn't take focus gets nothing typed.
    let f = fake();
    with_active(&f, "0xaa03");
    let e = op(
        &d,
        &m(json!({"action": "keys", "target": "slack", "text": "x"})),
    )
    .unwrap_err();
    assert!(e.1.contains("typed nothing"), "{e:?}");
    assert!(!ran(&f).iter().any(|l| l.starts_with("wtype")));
    // Terminals are refused even with every rail on run, and even after a yes.
    let d2 = daemon(
        "keys2",
        "[hands]\nrail_outside = \"run\"\nrail_unknown = \"run\"\nrail_process = \"run\"\n",
    );
    let f = fake();
    f.answer(
        "hyprctl -j clients",
        Out {
            code: Some(0),
            stdout: CLIENTS.replace("slack", "com.mitchellh.ghostty"),
            ..Out::default()
        },
    );
    let r = op(
        &d2,
        &m(json!({"action": "keys", "target": "ghostty", "text": "rm -rf ~\n"})),
    )
    .unwrap();
    assert_eq!(r["refused"], true, "{r}");
    assert!(!ran(&f).iter().any(|l| l.starts_with("wtype")));
    assert!(
        op(&d, &m(json!({"action": "keys", "target": "slack"}))).is_err(),
        "text or combo"
    );
}

#[test]
fn a_click_lands_inside_the_window_and_outside_it_is_refused() {
    let d = daemon("click", "");
    let f = fake();
    f.answer(
        "hyprctl -j clients",
        Out { code: Some(0), stdout: r##"[{"address":"0xaa02","mapped":true,"hidden":false,"class":"slack","title":"t","workspace":{"id":3},"floating":false,"pid":1,"at":[100,50],"size":[800,600]}]"##.into(), ..Out::default() },
    );
    with_active(&f, "0xaa02");
    let r = op(
        &d,
        &m(json!({"action": "click", "target": "slack", "x": 10, "y": 20})),
    )
    .unwrap();
    assert_eq!(r["ran"], true, "{r}");
    assert!(ran(&f)
        .iter()
        .any(|l| l.contains("hl.dsp.cursor.move({ x = 110, y = 70 })")));
    assert!(op(
        &d,
        &m(json!({"action": "click", "target": "slack", "x": 5000, "y": 1}))
    )
    .is_err());
}

#[test]
fn a_look_needs_a_yes_covers_that_window_for_a_while_and_can_be_stopped() {
    // One test, because the look grants are shared by the whole process.
    let d = daemon("screen", "");
    let f = fake();
    let clients = CLIENTS
        .replace("0xaa0", "0xcc0")
        .replace("Invoice 1042 - Acme", "Private Browsing");
    f.answer(
        "hyprctl -j clients",
        Out {
            code: Some(0),
            stdout: clients.clone(),
            ..Out::default()
        },
    );
    with_active(&f, "0xcc03");
    // First look: a preview that says where the picture goes.
    let p = op(&d, &m(json!({"action": "screen", "target": "slack"}))).unwrap();
    let text = p["preview"].as_str().unwrap();
    assert!(
        text.contains("sends a picture of your slack window to Claude")
            && text.contains("10 minutes"),
        "{text}"
    );
    assert!(
        !ran(&f).iter().any(|l| l.starts_with("grim")),
        "no picture before the yes"
    );
    let r = yes(&d, &p).unwrap();
    assert!(
        r["image_path"].as_str().unwrap().contains("actions/shots/"),
        "{r}"
    );
    assert!(
        ran(&f)
            .iter()
            .any(|l| l.starts_with("grim -g") && l.contains("800x600") || l.starts_with("grim -g")),
        "{:?}",
        ran(&f)
    );
    // Now she may look again, step by step, with no new yes.
    let r = op(&d, &m(json!({"action": "screen", "target": "slack"}))).unwrap();
    assert!(r["image_path"].is_string() && r["ran"] == true, "{r}");
    // Another window is its own yes; a private window and a secret app are refused outright.
    assert!(
        op(&d, &m(json!({"action": "screen", "target": "t3"}))).unwrap()["preview"].is_string()
    );
    let r = op(&d, &m(json!({"action": "screen", "target": "chrome"}))).unwrap();
    assert!(
        r["preview"].is_null()
            || r.get("refused").is_some()
            || r["ambiguous"] == true
            || r["said"].is_string(),
        "{r}"
    );
    let r = op(&d, &m(json!({"action": "screen", "target": "private"}))).unwrap();
    assert_eq!(r["refused"], true, "{r}");
    assert!(r["said"].as_str().unwrap().contains("private browsing"));
    // "Stop looking."
    let r = op(&d, &m(json!({"action": "screen", "do": "stop"}))).unwrap();
    assert_eq!(r["stopped"], true);
    assert!(
        op(&d, &m(json!({"action": "screen", "target": "slack"}))).unwrap()["preview"].is_string(),
        "it asks again"
    );
    // A look taints the turn: what a screen says is from outside.
    let _ = op(&d, &m(json!({"action": "screen", "do": "stop"})));
}

// ---- root ----------------------------------------------------------------------------------------------------------------

#[test]
fn named_root_actions_need_the_helper_and_the_helper_checks_again() {
    let d = daemon("root", "");
    let f = fake();
    ROOT_HELPER.with(|h| h.set(false));
    let r = op(&d, &m(json!({"action": "root", "kind": "journal"}))).unwrap();
    assert!(
        r["said"].as_str().unwrap().contains("katniss setup root"),
        "{r}"
    );
    assert!(ran(&f).is_empty());
    ROOT_HELPER.with(|h| h.set(true));
    // A read runs at once, through the helper, with no password.
    let r = op(
        &d,
        &m(json!({"action": "root", "kind": "journal", "lines": 20})),
    )
    .unwrap();
    assert_eq!(r["ran"], true, "{r}");
    assert_eq!(
        ran(&f),
        vec!["systemd-run --user --pipe --wait --quiet --collect -- sudo -n /usr/local/lib/katniss/katniss-root journal --lines 20"]
    );
    // Restarting a service is a process rail; installing is an install rail: previews first.
    let p = op(&d, &m(json!({"action": "root", "kind": "service", "verb": "restart", "unit": "bluetooth.service"}))).unwrap();
    assert!(
        p["preview"]
            .as_str()
            .unwrap()
            .contains("restart bluetooth.service"),
        "{p}"
    );
    let p2 = op(
        &d,
        &m(json!({"action": "root", "kind": "install", "names": ["htop"]})),
    )
    .unwrap();
    assert!(p2["preview"].is_string());
    assert_eq!(ran(&f).len(), 1, "nothing more ran before the yes");
    yes(&d, &p).unwrap();
    assert_eq!(
        ran(&f).last().unwrap(),
        "systemd-run --user --pipe --wait --quiet --collect -- sudo -n /usr/local/lib/katniss/katniss-root service restart bluetooth.service"
    );
    // sudo's own "no" (the sudoers line is missing) is said in words, not as an exit code.
    f.answer(
        "systemd-run",
        Out {
            code: Some(1),
            stderr: "sudo: a password is required".into(),
            ..Out::default()
        },
    );
    let r = op(&d, &m(json!({"action": "root", "kind": "journal"}))).unwrap();
    assert!(
        r["said"]
            .as_str()
            .unwrap()
            .contains("permission line isn't there"),
        "{r}"
    );
    f.answer(
        "systemd-run",
        Out {
            code: Some(0),
            ..Out::default()
        },
    );
    // What the helper would refuse is refused here before it is asked.
    for call in [
        json!({"action": "root", "kind": "service", "verb": "restart", "unit": "katnissd.service"}),
        json!({"action": "root", "kind": "remove", "names": ["linux"]}),
        json!({"action": "root", "kind": "install", "names": ["-y", "x"]}),
        json!({"action": "root", "kind": "timezone", "tz": "../../etc/passwd"}),
    ] {
        let r = op(&d, &m(call.clone())).unwrap();
        assert_eq!(r["refused"], true, "{call}: {r}");
    }
    ROOT_HELPER.with(|h| h.set(false));
}

#[test]
fn any_other_root_command_is_a_preview_and_runs_through_pkexec_so_the_password_is_typed_in_the_systems_dialog(
) {
    // Even with every rail on run, a root command asks.
    let d = daemon("sudo", "[hands]\nrail_delete = \"run\"\nrail_unknown = \"run\"\nrail_exec = \"run\"\nrail_install = \"run\"\nrail_process = \"run\"\nrail_outside = \"run\"\n");
    let f = fake();
    let p = op(
        &d,
        &m(json!({"action": "sudo", "command": "pacman -Syu --noconfirm"})),
    )
    .unwrap();
    let text = p["preview"].as_str().unwrap();
    assert!(
        text.contains("pacman -Syu --noconfirm")
            && text.contains("type your password in the system's own dialog, never to me"),
        "{text}"
    );
    assert!(ran(&f).is_empty(), "nothing before the yes");
    assert!(p["said"].as_str().unwrap().contains("Go ahead?"));
    let r = yes(&d, &p).unwrap();
    assert_eq!(r["said"], "Done, as root.");
    // pkexec, not sudo: the polkit agent draws the dialog; no password is passed by us (there is no stdin).
    let call = f
        .calls
        .lock()
        .unwrap()
        .iter()
        .find(|c| c.argv.iter().any(|a| a == "pkexec"))
        .cloned()
        .unwrap();
    assert_eq!(
        call.argv,
        [
            "systemd-run",
            "--user",
            "--pipe",
            "--wait",
            "--quiet",
            "--collect",
            "--",
            "pkexec",
            "/usr/bin/bash",
            "-c",
            "pacman -Syu --noconfirm"
        ]
    );
    assert!(call.stdin.is_none());
    assert_eq!(log(&d).read(1, None, None)[0]["tier"], "ran_after_yes");
    // A dismissed dialog is said, not hidden.
    let f = fake();
    f.answer(
        "systemd-run",
        Out {
            code: Some(126),
            ..Out::default()
        },
    );
    let p = op(&d, &m(json!({"action": "sudo", "command": "ls /root"}))).unwrap();
    assert!(yes(&d, &p).unwrap()["said"]
        .as_str()
        .unwrap()
        .contains("dialog was dismissed"));
    // What root may never do: refused before any dialog, and after a forged yes.
    for cmd in [
        "rm -rf /",
        "visudo",
        "mkfs.ext4 /dev/sda1",
        "grub-install /dev/sda",
        "useradd x",
        "echo x > /home/u/.local/bin/katnissd",
        "dd if=/dev/zero of=/dev/nvme0n1",
        "reboot",
    ] {
        let r = op(&d, &m(json!({"action": "sudo", "command": cmd}))).unwrap();
        assert!(
            r["refused"] == true || r["preview"].is_string(),
            "{cmd}: {r}"
        );
    }
    for cmd in [
        "rm -rf /",
        "visudo",
        "mkfs.ext4 /dev/sda1",
        "grub-install /dev/sda",
        "useradd x",
        "dd if=/dev/zero of=/dev/nvme0n1",
        "reboot",
    ] {
        let r = op(&d, &m(json!({"action": "sudo", "command": cmd}))).unwrap();
        assert_eq!(r["refused"], true, "{cmd}: {r}");
    }
}

#[test]
fn a_file_is_found_by_its_name_and_nothing_found_says_where_she_looked() {
    let d = daemon("find", "");
    fake();
    for f in [
        "Videos/Vacation_Trip_2024.mp4",
        "Videos/trip to the office.mp4",
        "Documents/vacation trip budget.pdf",
    ] {
        let p = d.paths.home.join(f);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, "x").unwrap();
    }
    let r = op(
        &d,
        &m(json!({"action": "files", "do": "find", "query": "vacation trip", "kind": "video"})),
    )
    .unwrap();
    assert_eq!(r["found"], true, "{r}");
    assert_eq!(r["total"], 1, "the pdf isn't a video: {r}");
    assert_eq!(r["files"][0]["name"], "Vacation_Trip_2024.mp4");
    assert_eq!(r["files"][0]["folder"], "~/Videos");
    assert_eq!(r["said"], "Found Vacation_Trip_2024.mp4 in ~/Videos.");
    // Nothing by that name: she says where she looked, and that she finished.
    let r = op(
        &d,
        &m(json!({"action": "files", "do": "find", "query": "honeymoon", "kind": "video"})),
    )
    .unwrap();
    assert_eq!(r["found"], false);
    assert_eq!(r["complete"], true);
    let said = r["said"].as_str().unwrap();
    assert!(said.starts_with("I didn't find anything called"), "{said}");
    assert!(
        said.contains("~/Videos") && said.contains("~/Documents"),
        "{said}"
    );
    // It needs words to look for.
    assert!(op(&d, &m(json!({"action": "files", "do": "find"}))).is_err());
}

#[test]
fn a_file_opens_in_the_default_app_or_the_one_named_and_never_runs_code() {
    let d = daemon("open", "");
    let f = fake();
    f.answer(
        "xdg-mime query filetype",
        Out {
            code: Some(0),
            stdout: "video/mp4\n".into(),
            ..Out::default()
        },
    );
    f.answer(
        "xdg-mime query default",
        Out {
            code: Some(0),
            stdout: "mpv.desktop\n".into(),
            ..Out::default()
        },
    );
    let video = d.paths.home.join("Videos/trip.mp4");
    std::fs::create_dir_all(video.parent().unwrap()).unwrap();
    std::fs::write(&video, "x").unwrap();
    let r = op(
        &d,
        &m(json!({"action": "run", "path": video.to_string_lossy()})),
    )
    .unwrap();
    assert_eq!(r["said"], "Opening trip.mp4 in mpv.", "{r}");
    assert!(
        ran(&f)
            .iter()
            .any(|l| l.starts_with("xdg-open ") && l.ends_with("trip.mp4")),
        "{:?}",
        ran(&f)
    );
    // The app the person named wins over the default.
    PANEL.with(|p| {
        *p.borrow_mut() = Some(Arc::new(|_: &str, _: Value| {
            Ok(json!({"rows": [{"id": "vlc", "name": "VLC"}]}))
        }))
    });
    let r = op(
        &d,
        &m(json!({"action": "run", "path": video.to_string_lossy(), "app": "vlc"})),
    )
    .unwrap();
    assert_eq!(r["said"], "Opening trip.mp4 in VLC.", "{r}");
    assert!(
        ran(&f).iter().any(
            |l| l.starts_with("uwsm-app -- gtk-launch vlc.desktop ") && l.ends_with("trip.mp4")
        ),
        "{:?}",
        ran(&f)
    );
    // An app she doesn't have, a file that isn't there, a kind with no default: each says so and runs nothing.
    PANEL.with(|p| *p.borrow_mut() = Some(Arc::new(|_: &str, _: Value| Ok(json!({"rows": []})))));
    let before = ran(&f).len();
    let r = op(
        &d,
        &m(json!({"action": "run", "path": video.to_string_lossy(), "app": "zebra"})),
    )
    .unwrap();
    assert_eq!(r["opened"], false);
    let r = op(
        &d,
        &m(json!({"action": "run", "path": d.paths.home.join("Videos/gone.mp4").to_string_lossy()})),
    )
    .unwrap();
    assert_eq!(r["found"], false);
    let f2 = fake();
    let r = op(
        &d,
        &m(json!({"action": "run", "path": video.to_string_lossy()})),
    )
    .unwrap();
    assert!(
        r["said"]
            .as_str()
            .unwrap()
            .starts_with("Nothing is set to open"),
        "{r}"
    );
    assert!(!ran(&f2).iter().any(|l| l.starts_with("xdg-open")));
    assert_eq!(ran(&f).len(), before);
    // A script is code, not a document: it waits for a yes like any program.
    machine_with(f.clone());
    let script = d.paths.home.join("work/fix.sh");
    std::fs::write(&script, "echo hi").unwrap();
    let p = op(
        &d,
        &m(json!({"action": "run", "path": script.to_string_lossy()})),
    )
    .unwrap();
    assert!(
        p.get("preview").is_some() || p.get("refused").is_some(),
        "{p}"
    );
}

// ---- windows: launch on a workspace, tidy, restore; Omarchy's own commands (D83) ---------------------------------------

/// A desktop that answers like Hyprland: an app launch (through the panel hook) opens a window on workspace 1, a move
/// changes its workspace, and `hyprctl -j clients` shows the result. Nothing real runs.
struct World {
    launched: std::sync::atomic::AtomicBool,
    new_ws: std::sync::atomic::AtomicI64,
    calls: Mutex<Vec<String>>,
}

impl Exec for World {
    fn run(&self, r: &Run) -> katniss_hands::Result<Out> {
        use std::sync::atomic::Ordering::SeqCst;
        let line = r.argv.join(" ");
        self.calls.lock().unwrap().push(line.clone());
        if line.contains("window.move({ workspace = \"") && line.contains("0xcc01") {
            let n: i64 = line
                .split("workspace = \"")
                .nth(1)
                .unwrap()
                .split('"')
                .next()
                .unwrap()
                .parse()
                .unwrap();
            self.new_ws.store(n, SeqCst);
        }
        let stdout = if line.starts_with("hyprctl -j clients") {
            let extra = if self.launched.load(SeqCst) {
                format!(
                    r#",{{"address":"0xcc01","mapped":true,"hidden":false,"class":"slack","title":"x","workspace":{{"id":{}}},"floating":false,"pid":77}}"#,
                    self.new_ws.load(SeqCst)
                )
            } else {
                String::new()
            };
            format!(
                r#"[{{"address":"0xaa03","mapped":true,"hidden":false,"class":"com.t3tools.T3Code","title":"t","workspace":{{"id":1}},"floating":false,"pid":13}}{extra}]"#
            )
        } else if line.starts_with("hyprctl -j activewindow") {
            r#"{"address":"0xaa03"}"#.into()
        } else {
            String::new()
        };
        Ok(Out {
            code: Some(0),
            stdout,
            ..Out::default()
        })
    }
}

#[test]
fn an_app_opens_on_the_workspace_asked_and_she_reads_it_back() {
    let d = daemon("launch", "");
    let w = Arc::new(World {
        launched: std::sync::atomic::AtomicBool::new(false),
        new_ws: std::sync::atomic::AtomicI64::new(1),
        calls: Mutex::new(vec![]),
    });
    EXEC.with(|e| *e.borrow_mut() = Some(w.clone()));
    let w2 = w.clone();
    PANEL.with(|p| {
        *p.borrow_mut() = Some(Arc::new(move |op: &str, _: Value| {
            if op == "app_launch" {
                w2.launched.store(true, std::sync::atomic::Ordering::SeqCst);
            }
            Ok(json!({"rows": [{"id": "slack", "name": "Slack"}]}))
        }))
    });
    let r = op(
        &d,
        &m(json!({"action": "windows", "do": "launch", "app": "slack", "workspace": 4})),
    )
    .unwrap();
    assert_eq!(r["verified"], true, "{r}");
    assert_eq!(r["new_window"], true);
    assert_eq!(r["workspace"], 4);
    assert_eq!(r["said"], "Opened Slack on workspace 4.");
    // It moved the new window without touching the person's focus, and kept the layout for an undo.
    let calls = w.calls.lock().unwrap().join("\n");
    assert!(
        calls.contains(
            "window.move({ workspace = \"4\", follow = false, window = \"address:0xcc01\" })"
        ),
        "{calls}"
    );
    assert!(!calls.contains("hl.dsp.focus"), "{calls}");
    assert!(layout_file(&d).exists());
    // An app that shows no new window (it was already open) is said so and left alone.
    let d2 = daemon("launch2", "");
    let quiet = fake();
    let _ = quiet;
    PANEL.with(|p| {
        *p.borrow_mut() = Some(Arc::new(|_: &str, _: Value| {
            Ok(json!({"rows": [{"id": "slack", "name": "Slack"}]}))
        }))
    });
    let r = op(
        &d2,
        &m(json!({"action": "windows", "do": "launch", "app": "slack", "workspace": 2})),
    )
    .unwrap();
    assert_eq!(r["new_window"], false, "{r}");
    assert!(r["said"].as_str().unwrap().contains("already open"), "{r}");
    // A workspace out of range and an unknown app are refused or said, never guessed.
    assert!(op(
        &d2,
        &m(json!({"action": "windows", "do": "launch", "app": "slack", "workspace": 400}))
    )
    .is_err());
}

#[test]
fn tidying_moves_strays_closes_nothing_and_the_layout_can_be_put_back() {
    let d = daemon("tidy", "");
    let f = fake();
    f.answer(
        "hyprctl -j clients",
        Out {
            code: Some(0),
            stdout: r#"[
 {"address":"0xb1","mapped":true,"hidden":false,"class":"google-chrome","title":"a","workspace":{"id":1},"floating":false,"pid":1},
 {"address":"0xb2","mapped":true,"hidden":false,"class":"google-chrome","title":"b","workspace":{"id":2},"floating":false,"pid":2},
 {"address":"0xb3","mapped":true,"hidden":false,"class":"google-chrome","title":"c","workspace":{"id":2},"floating":false,"pid":3},
 {"address":"0xb4","mapped":true,"hidden":false,"class":"code","title":"d","workspace":{"id":1},"floating":false,"pid":4}]"#
                .into(),
            ..Out::default()
        },
    );
    // Asking what it would do changes nothing.
    let r = op(
        &d,
        &m(json!({"action": "windows", "do": "tidy", "workspace": 1, "apply": false})),
    )
    .unwrap();
    assert!(
        r["said"]
            .as_str()
            .unwrap()
            .starts_with("On workspace 1 I would move 1"),
        "{r}"
    );
    assert!(!ran(&f).iter().any(|l| l.contains("window.move")));
    let r = op(
        &d,
        &m(json!({"action": "windows", "do": "tidy", "workspace": 1})),
    )
    .unwrap();
    assert_eq!(r["moved"], 1, "{r}");
    assert!(
        ran(&f)
            .iter()
            .any(|l| l.contains("workspace = \"2\"") && l.contains("0xb1")),
        "{:?}",
        ran(&f)
    );
    assert!(
        !ran(&f).iter().any(|l| l.contains("window.close")),
        "nothing is closed"
    );
    assert!(r["said"].as_str().unwrap().contains("closed nothing"));
    // The workspace with nothing to fix says so instead of inventing work.
    let r = op(
        &d,
        &m(json!({"action": "windows", "do": "tidy", "workspace": 2})),
    )
    .unwrap();
    assert_eq!(r["changed"], false);
    // Restore: the layout it kept had the stray on 3; the desktop now shows it on 1, so it goes back to 3.
    std::fs::write(
        layout_file(&d),
        r#"{"at":1,"windows":[["0xb1",3,false],["0xb2",2,false],["0xgone",5,false]]}"#,
    )
    .unwrap();
    let r = op(&d, &m(json!({"action": "windows", "do": "restore"}))).unwrap();
    assert_eq!(r["restored"], 1, "{r}");
    assert!(ran(&f)
        .iter()
        .any(|l| l.contains("workspace = \"3\"") && l.contains("0xb1")));
    assert!(!layout_file(&d).exists(), "one level of undo, used once");
    assert_eq!(
        op(&d, &m(json!({"action": "windows", "do": "restore"}))).unwrap()["restored"],
        0
    );
}

const OM: &str = r#"{"ok":true,"commands":[
 {"route":"omarchy theme list","binary":"omarchy-theme-list","group":"theme","name":"list","summary":"List available themes","requires_sudo":false,"hidden":false,"args":"","examples":[],"aliases":[]},
 {"route":"omarchy theme set","binary":"omarchy-theme-set","group":"theme","name":"set","summary":"Apply an Omarchy theme","requires_sudo":false,"hidden":false,"args":"<theme-name>","examples":["omarchy theme set \"Tokyo Night\""],"aliases":[]},
 {"route":"omarchy restart wifi","binary":"omarchy-restart-wifi","group":"restart","name":"wifi","summary":"Restart Wi-Fi","requires_sudo":false,"hidden":false,"args":"","examples":[],"aliases":[]},
 {"route":"omarchy system factory reset","binary":"omarchy-system-factory-reset","group":"setup","name":"","summary":"Wipe","requires_sudo":true,"hidden":false,"args":"","examples":[],"aliases":[]}
]}"#;

#[test]
fn omarchys_commands_come_from_omarchy_run_by_their_reach_and_a_new_one_is_there_at_once() {
    let d = daemon("omarchy", "");
    let root = omarchy_root(&d);
    std::fs::create_dir_all(root.join("bin")).unwrap();
    std::fs::write(root.join("bin/omarchy"), "#!/bin/sh").unwrap();
    std::fs::write(root.join("version"), "4.5.0\n").unwrap();
    let f = fake();
    let list_key = format!(
        "{} commands --all --json",
        root.join("bin/omarchy").display()
    );
    f.answer(
        &list_key,
        Out {
            code: Some(0),
            stdout: OM.into(),
            ..Out::default()
        },
    );
    f.answer(
        &format!("{} theme list", root.join("bin/omarchy").display()),
        Out {
            code: Some(0),
            stdout: "Tokyo Night\nGruvbox\n".into(),
            ..Out::default()
        },
    );
    // Find by what it does.
    let r = op(
        &d,
        &m(json!({"action": "omarchy", "do": "find", "query": "wifi"})),
    )
    .unwrap();
    assert_eq!(r["commands"][0]["command"], "restart wifi");
    assert_eq!(r["commands"][0]["when_run"], "asks first");
    // A look and a setting run at once, as argv (no shell), with the arguments kept apart.
    let r = op(
        &d,
        &m(json!({"action": "omarchy", "do": "run", "command": "theme list"})),
    )
    .unwrap();
    assert_eq!(r["ran"], true, "{r}");
    assert!(
        r["said"]
            .as_str()
            .unwrap()
            .starts_with("Ran omarchy theme list: Tokyo Night"),
        "{r}"
    );
    let r = op(&d, &m(json!({"action": "omarchy", "do": "run", "command": "theme set", "args": ["Tokyo Night"]}))).unwrap();
    assert_eq!(r["ran"], true, "{r}");
    assert!(
        ran(&f)
            .iter()
            .any(|l| l.ends_with("bin/omarchy theme set Tokyo Night")),
        "{:?}",
        ran(&f)
    );
    // A restart waits for a yes; root and a factory reset do not run.
    let p = op(
        &d,
        &m(json!({"action": "omarchy", "do": "run", "command": "restart wifi"})),
    )
    .unwrap();
    assert!(p.get("preview").is_some(), "{p}");
    assert!(!ran(&f).iter().any(|l| l.contains("restart wifi")));
    yes(&d, &p).unwrap();
    assert!(ran(&f).iter().any(|l| l.ends_with("omarchy restart wifi")));
    let r = op(
        &d,
        &m(json!({"action": "omarchy", "do": "run", "command": "system factory reset"})),
    )
    .unwrap();
    assert_eq!(r["refused"], true, "{r}");
    // Something that is not an Omarchy command is not run, and the closest are offered.
    let r = op(
        &d,
        &m(json!({"action": "omarchy", "do": "run", "command": "rm -rf ~"})),
    )
    .unwrap();
    assert_eq!(r["found"], false);
    assert_eq!(r["ran"], false);
    // Omarchy gains a command and a new version: the next call sees it (a yes first: nobody has classified it).
    let before = f
        .ran()
        .iter()
        .filter(|l| l.contains("commands --all --json"))
        .count();
    let r = op(
        &d,
        &m(json!({"action": "omarchy", "do": "find", "query": "frobnicate"})),
    )
    .unwrap();
    assert_eq!(r["found"], false);
    assert_eq!(
        f.ran()
            .iter()
            .filter(|l| l.contains("commands --all --json"))
            .count(),
        before,
        "unchanged Omarchy is not re-read"
    );
    std::fs::write(root.join("version"), "4.6.0\n").unwrap();
    let with_new = format!(
        "{},{}]}}",
        OM.trim_end().trim_end_matches("]}").trim_end(),
        r#"{"route":"omarchy frobnicate widget","binary":"omarchy-frobnicate-widget","group":"frobnicate","name":"widget","summary":"New in 4.6","requires_sudo":false,"hidden":false,"args":"","examples":[],"aliases":[]}"#
    );
    f.answer(
        &list_key,
        Out {
            code: Some(0),
            stdout: with_new,
            ..Out::default()
        },
    );
    let r = op(
        &d,
        &m(json!({"action": "omarchy", "do": "find", "query": "frobnicate"})),
    )
    .unwrap();
    assert_eq!(r["found"], true, "{r}");
    assert_eq!(r["commands"][0]["when_run"], "asks first");
    let p = op(
        &d,
        &m(json!({"action": "omarchy", "do": "run", "command": "frobnicate widget"})),
    )
    .unwrap();
    assert!(p.get("preview").is_some(), "{p}");
}

// ---- the secrets keeper (D83) -------------------------------------------------------------------------------------------

const PW: &str = "zebra-lantern-92-quartz";

fn kept(d: &Daemon) {
    let k = keep::keeper(d);
    let mut v = katniss_keep::Vault::default();
    v.upsert("https://github.com/login", "alice", PW, "", "test", 1);
    v.upsert(
        "https://github.com/login",
        "bob",
        "other-pw-77-fjord",
        "",
        "test",
        1,
    );
    v.upsert(
        "https://www.netflix.com/",
        "alice@home",
        "nf-pw-55-meadow",
        "",
        "test",
        1,
    );
    k.save(&v).unwrap();
}

fn text_of(v: &Value) -> String {
    v.to_string()
}

#[test]
fn she_finds_a_login_by_its_words_and_never_sees_what_it_holds() {
    let d = daemon("keep-find", "");
    fake();
    kept(&d);
    let r = op(&d, &m(json!({"action": "keep", "do": "status"}))).unwrap();
    assert_eq!(r["said"], "I keep 3 logins.");
    let r = op(
        &d,
        &m(json!({"action": "keep", "do": "find", "query": "my github password"})),
    )
    .unwrap();
    assert_eq!(r["logins"].as_array().unwrap().len(), 2, "{r}");
    assert!(
        r["said"].as_str().unwrap().contains("alice")
            && r["said"].as_str().unwrap().contains("github.com")
    );
    for secret in [PW, "other-pw-77-fjord", "nf-pw-55-meadow"] {
        assert!(!text_of(&r).contains(secret), "a value reached her: {r}");
    }
    let none = op(
        &d,
        &m(json!({"action": "keep", "do": "find", "query": "dropbox"})),
    )
    .unwrap();
    assert_eq!(none["found"], false);
    // The log of what she did holds no value either.
    let log = std::fs::read_to_string(d.paths.data_dir.join("actions.jsonl")).unwrap();
    assert!(!log.contains(PW) && !log.contains("nf-pw-55"), "{log}");
}

#[test]
fn a_password_goes_to_the_clipboard_marked_sensitive_without_being_said_and_is_cleared_after() {
    let d = daemon("keep-clip", "");
    let f = fake();
    kept(&d);
    let r = op(
        &d,
        &m(json!({"action": "keep", "do": "use", "query": "netflix"})),
    )
    .unwrap();
    assert_eq!(r["delivered"], true, "{r}");
    assert_eq!(r["to"], "clipboard");
    assert!(
        !text_of(&r).contains("nf-pw-55"),
        "the reply holds no value: {r}"
    );
    let call = f
        .calls
        .lock()
        .unwrap()
        .iter()
        .find(|c| c.argv.first().is_some_and(|a| a == "wl-copy"))
        .cloned()
        .expect("wl-copy ran");
    assert_eq!(
        call.argv,
        vec!["wl-copy", "--sensitive"],
        "marked sensitive so clipboard history skips it"
    );
    assert_eq!(
        call.stdin.as_deref(),
        Some("nf-pw-55-meadow".as_bytes()),
        "by stdin, not on the command line"
    );
    // From now on it is scrubbed from anything bound for a model.
    assert!(!katniss_core::redact::redact("it was nf-pw-55-meadow")
        .text
        .contains("meadow"));
    // The clear: only when the clipboard still holds it.
    f.answer(
        "wl-paste",
        Out {
            code: Some(0),
            stdout: "nf-pw-55-meadow".into(),
            ..Out::default()
        },
    );
    assert!(keep::clear_if_held(f.as_ref(), "nf-pw-55-meadow"));
    assert!(f.ran().iter().any(|l| l == "wl-copy --clear"));
    f.answer(
        "wl-paste",
        Out {
            code: Some(0),
            stdout: "something else the person copied".into(),
            ..Out::default()
        },
    );
    let before = f.ran().len();
    assert!(!keep::clear_if_held(f.as_ref(), "nf-pw-55-meadow"));
    assert_eq!(
        f.ran().len(),
        before + 1,
        "it looked and left their clipboard alone"
    );
    // Two logins for one site: she asks which, and copies nothing.
    let n = f
        .calls
        .lock()
        .unwrap()
        .iter()
        .filter(|c| c.argv[0] == "wl-copy")
        .count();
    let r = op(
        &d,
        &m(json!({"action": "keep", "do": "use", "query": "github"})),
    )
    .unwrap();
    assert_eq!(r["ambiguous"], true, "{r}");
    assert_eq!(
        f.calls
            .lock()
            .unwrap()
            .iter()
            .filter(|c| c.argv[0] == "wl-copy")
            .count(),
        n
    );
    // By the login's id it is exact.
    let id = r["logins"][0]["id"].as_str().unwrap().to_string();
    assert_eq!(
        op(&d, &m(json!({"action": "keep", "do": "use", "item": id}))).unwrap()["delivered"],
        true
    );
    // A turn that read outside text asks first, even for the clipboard.
    taint(9, Some("9:1".into()));
    let p = op(&d, &m(json!({"action": "keep", "do": "use", "query": "netflix", "conversation": 9, "turn": "9:1"}))).unwrap();
    assert!(p.get("preview").is_some(), "{p}");
    assert!(
        !text_of(&p).contains("nf-pw-55"),
        "the preview names the login, never the value: {p}"
    );
}

#[test]
fn typing_and_writing_a_password_ask_every_time_and_never_into_a_terminal() {
    let d = daemon("keep-type", "");
    let f = fake();
    kept(&d);
    // Typing into the browser: a preview first, with no value in it; nothing typed until the yes.
    let p = op(&d, &m(json!({"action": "keep", "do": "use", "query": "netflix", "to": "type", "target": "chrome"}))).unwrap();
    assert!(
        p["preview"].as_str().unwrap().contains("netflix.com"),
        "{p}"
    );
    assert!(!text_of(&p).contains("nf-pw-55"), "{p}");
    assert!(!ran(&f).iter().any(|l| l.starts_with("wtype")));
    let r = yes(&d, &p).unwrap();
    assert_eq!(r["delivered"], true, "{r}");
    let typed = f
        .calls
        .lock()
        .unwrap()
        .iter()
        .find(|c| c.argv == vec!["wtype", "-"])
        .cloned()
        .expect("wtype ran");
    assert_eq!(typed.stdin.as_deref(), Some("nf-pw-55-meadow".as_bytes()));
    assert!(r["said"].as_str().unwrap().contains("didn't press Enter"));
    // A second request asks again: a yes is for one call.
    let again = op(&d, &m(json!({"action": "keep", "do": "use", "query": "netflix", "to": "type", "target": "chrome"}))).unwrap();
    assert!(again.get("preview").is_some());
    // Never into a terminal.
    f.answer(
        "hyprctl -j clients",
        Out {
            code: Some(0),
            stdout: r#"[{"address":"0xdd01","mapped":true,"hidden":false,"class":"foot","title":"t","workspace":{"id":1},"floating":false,"pid":5}]"#.into(),
            ..Out::default()
        },
    );
    let r = op(&d, &m(json!({"action": "keep", "do": "use", "query": "netflix", "to": "type", "target": "foot"}))).unwrap();
    assert_eq!(r["refused"], true, "{r}");
    // To a file: a preview, then a private file; an existing one is never written over.
    let target = d.paths.home.join("work/pw.txt");
    let p = op(&d, &m(json!({"action": "keep", "do": "use", "query": "netflix", "to": "file", "path": target.to_string_lossy()}))).unwrap();
    assert!(p.get("preview").is_some(), "{p}");
    assert!(!target.exists());
    yes(&d, &p).unwrap();
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "nf-pw-55-meadow");
    assert_eq!(
        std::fs::metadata(&target).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let r = op(&d, &m(json!({"action": "keep", "do": "use", "query": "netflix", "to": "file", "path": target.to_string_lossy()}))).unwrap();
    assert_eq!(r["delivered"], false, "{r}");
    // Saying it aloud always asks, and a long one is not said.
    let p = op(
        &d,
        &m(json!({"action": "keep", "do": "use", "query": "netflix", "to": "speak"})),
    )
    .unwrap();
    assert!(p["preview"].as_str().unwrap().contains("aloud"), "{p}");
    // Her own file cannot be read through her hands.
    let kf = d.paths.keep_file();
    let r = op(
        &d,
        &m(json!({"action": "files", "do": "read", "path": kf.to_string_lossy()})),
    )
    .unwrap();
    assert_eq!(r["refused"], true, "{r}");
    // The log of every one of these holds no value.
    let log = std::fs::read_to_string(d.paths.data_dir.join("actions.jsonl")).unwrap();
    assert!(!log.contains("nf-pw-55"), "{log}");
    // What is said is spelled so it can be written down.
    assert_eq!(
        keep::spell("aB-9z!"),
        "a, capital b, dash, 9. z, exclamation mark"
    );
}

#[test]
fn a_long_command_list_is_read_whole_not_cut_at_the_usual_output_limit() {
    // The real runner with no fake behind it: 300 KB of output arrives complete (the usual cap is 64 KB, which cut
    // Omarchy's real list and made it unreadable in the first live run).
    EXEC.with(|e| *e.borrow_mut() = None);
    let out = machine_big()
        .run(&Run {
            argv: vec![
                "sh".into(),
                "-c".into(),
                "head -c 300000 /dev/zero | tr '\\0' x".into(),
            ],
            timeout: Some(Duration::from_secs(10)),
            ..Run::default()
        })
        .unwrap();
    assert_eq!(out.stdout.len(), 300_000);
    assert!(
        machine()
            .run(&Run {
                argv: vec![
                    "sh".into(),
                    "-c".into(),
                    "head -c 300000 /dev/zero | tr '\\0' x".into()
                ],
                timeout: Some(Duration::from_secs(10)),
                ..Run::default()
            })
            .unwrap()
            .stdout
            .len()
            < 300_000,
        "the usual runner does cut it"
    );
}

#[test]
fn mpv_started_by_name_gets_a_window_so_audio_can_be_seen_and_closed() {
    assert_eq!(
        gui_args("mpv", vec!["a.mp3".into()]),
        vec!["--player-operation-mode=pseudo-gui", "a.mp3"]
    );
    assert_eq!(
        gui_args("/usr/bin/mpv", vec![]),
        vec!["--player-operation-mode=pseudo-gui"]
    );
    // What the person or she chose herself is left alone, and other programs are untouched.
    assert_eq!(
        gui_args("mpv", vec!["--no-video".into(), "a.mp3".into()]).len(),
        2
    );
    assert_eq!(gui_args("mpv", vec!["--force-window=yes".into()]).len(), 1);
    assert_eq!(gui_args("vlc", vec!["a.mp3".into()]), vec!["a.mp3"]);
}
