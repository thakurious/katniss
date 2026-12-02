//! The self-care ops with no machine behind them: a sandbox home, a fake T3, and the detached commands recorded instead
//! of started (nothing here restarts anything or touches the real home).

use super::*;
use crate::t3_ops::Tools;
use chrono::NaiveTime;
use katniss_core::config::Config;
use katniss_core::paths::Paths;
use katniss_safe::layout::Part;

fn daemon(name: &str) -> Daemon {
    let root = std::env::temp_dir().join(format!("katnissd-heal-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let paths = Paths::under(&root);
    for d in [
        &paths.config_dir,
        &paths.data_dir,
        &paths.home.join(".local/bin"),
        &paths.home.join(".config/systemd/user"),
    ] {
        std::fs::create_dir_all(d).unwrap();
    }
    std::fs::write(
        paths.config_file(),
        "[social]\nsecrets = \"file\"\n\n[assistant]\nself_care = true\n",
    )
    .unwrap();
    std::fs::write(paths.home.join(".local/bin/katnissd"), "daemon v1").unwrap();
    std::fs::write(paths.home.join(".local/bin/katniss"), "cli v1").unwrap();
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

/// Records the detached commands for the test thread; returns what was started.
fn recording() {
    SPAWNED.with(|s| *s.borrow_mut() = Some(Vec::new()));
}

fn spawned() -> Vec<Vec<String>> {
    SPAWNED.with(|s| s.borrow().clone().unwrap_or_default())
}

fn confirm(d: &Daemon, t: Option<&dyn Tools>, preview: &Value) -> Result<Value, String> {
    let id = preview["action"]
        .as_i64()
        .expect("a preview carries its action");
    let conn = d.db();
    let claimed = integ::confirm(&conn, id).unwrap();
    drop(conn);
    confirmed_with(d, t, &claimed)
}

struct Fake(std::sync::Mutex<Vec<(String, Value)>>);

impl Tools for Fake {
    fn call(&self, tool: &str, args: Value) -> Result<Value, String> {
        self.0
            .lock()
            .unwrap()
            .push((tool.to_string(), args.clone()));
        Ok(match tool {
            "t3_project_list" => {
                json!({"projects": [{"id": "p-k", "title": "katniss", "workspaceRoot": "/home/u/Projects/katniss", "deletedAt": null,
                "repositoryIdentity": {"displayName": "thakurious/katniss", "owner": "thakurious", "name": "katniss"}}], "nextCursor": null})
            }
            "t3_thread_launch" => {
                json!({"threadId": "11111111-1111-4111-8111-111111111111", "runId": "run-1"})
            }
            "t3_thread_read" => {
                json!({"thread": {"threadId": "11111111-1111-4111-8111-111111111111", "worktreePath": "/home/u/.t3/worktrees/katniss/self-x"}})
            }
            _ => json!({"ok": true}),
        })
    }
}

#[test]
fn a_backup_on_request_is_local_and_listed_and_a_rollback_is_a_preview_that_starts_nothing() {
    let d = daemon("backup");
    recording();
    let r = snapshot(&d, &m(json!({"label": "before the demo"}))).unwrap();
    assert!(
        r["said"].as_str().unwrap().starts_with("Backed up 3 files"),
        "{r}"
    );
    let id = r["snapshot"]["id"].as_str().unwrap().to_string();
    assert!(id.ends_with("before-the-demo"));
    let s = status(&d, &m(json!({}))).unwrap();
    assert_eq!(s["snapshots"][0]["id"], id);
    assert!(
        s["said"]
            .as_str()
            .unwrap()
            .starts_with("1 backup; the newest is just now"),
        "{s}"
    );
    // Break something, then ask to roll back: a preview, and nothing was started.
    std::fs::write(d.paths.home.join(".local/bin/katnissd"), "daemon BROKEN").unwrap();
    let p = rollback(&d, &m(json!({}))).unwrap();
    assert_eq!(p["new"], true, "{p}");
    assert!(
        p["preview"]
            .as_str()
            .unwrap()
            .contains("1 file(s) differ from it now"),
        "{p}"
    );
    assert!(p["preview"]
        .as_str()
        .unwrap()
        .contains("The database stays as it is"));
    assert!(p["said"].as_str().unwrap().contains("Go ahead?"));
    assert!(spawned().is_empty(), "a preview runs nothing");
    assert_eq!(
        std::fs::read_to_string(d.paths.home.join(".local/bin/katnissd")).unwrap(),
        "daemon BROKEN"
    );
    // The person's yes starts the restore, detached, once.
    let done = confirm(&d, None, &p).unwrap();
    assert!(done["said"].as_str().unwrap().starts_with("Going back now"));
    assert_eq!(
        spawned(),
        vec![vec!["heal", "restore", &id, "--who", "assistant"]
            .into_iter()
            .map(String::from)
            .collect::<Vec<_>>()]
    );
    // The same question twice is one preview.
    let again = rollback(&d, &m(json!({}))).unwrap();
    assert_eq!(again["action"], p["action"]);
}

#[test]
fn a_rollback_names_its_backup_by_words_and_asks_when_unsure_and_the_database_needs_a_backup_that_has_it(
) {
    let d = daemon("pick");
    recording();
    assert!(rollback(&d, &m(json!({}))).unwrap()["said"]
        .as_str()
        .unwrap()
        .contains("haven't backed anything up"));
    snapshot(&d, &m(json!({"label": "morning"}))).unwrap();
    snapshot(&d, &m(json!({"label": "morning again"}))).unwrap();
    let r = rollback(&d, &m(json!({"snapshot": "morning"}))).unwrap();
    assert_eq!(r["ambiguous"], true, "{r}");
    assert_eq!(r["threads"].as_array().unwrap().len(), 2);
    let r = rollback(&d, &m(json!({"snapshot": "morning again"}))).unwrap();
    assert!(
        r["preview"]
            .as_str()
            .unwrap()
            .contains("Go back to morning again"),
        "{r}"
    );
    let r = rollback(&d, &m(json!({"snapshot": "zebra"}))).unwrap();
    assert_eq!(r["found"], false);
    // Asked for the database from a backup that has none.
    let r = rollback(
        &d,
        &m(json!({"snapshot": "morning again", "with_data": true})),
    )
    .unwrap();
    assert!(
        r["said"].as_str().unwrap().contains("without the database"),
        "{r}"
    );
    // With the database: the preview says it loudly.
    snapshot(&d, &m(json!({"label": "full", "everything": true}))).unwrap();
    let r = rollback(&d, &m(json!({"snapshot": "full", "with_data": true}))).unwrap();
    assert!(
        r["preview"]
            .as_str()
            .unwrap()
            .contains("everything recorded since is lost"),
        "{r}"
    );
    assert!(r["said"]
        .as_str()
        .unwrap()
        .contains("you lose what's been recorded since"));
}

#[test]
fn restarting_herself_is_a_preview() {
    let d = daemon("restart");
    recording();
    let p = restart_self(&d, &m(json!({}))).unwrap();
    assert!(p["said"].as_str().unwrap().contains("Go ahead?"));
    assert!(spawned().is_empty());
    confirm(&d, None, &p).unwrap();
    assert_eq!(
        spawned()[0],
        vec!["systemctl", "--user", "restart", "katnissd.service"]
    );
}

fn sample_change(d: &Daemon, state_after: State) -> Change {
    let st = store(d);
    let mut c = Change::new("c-test-flicker", "the flicker fix", now());
    c.advance(State::Snapshotted, now(), "").unwrap();
    if state_after == State::Verified {
        let stage = st.staging_dir(&c.id);
        std::fs::create_dir_all(&stage).unwrap();
        let f = stage.join("0-katnissd");
        std::fs::write(&f, "daemon v2").unwrap();
        c.staged.push(katniss_safe::change::StagedFile {
            part: Part::Bin,
            target: d.paths.home.join(".local/bin/katnissd"),
            stage: f.clone(),
            sha256: katniss_safe::store::hash_file(&f).unwrap(),
        });
        c.gate = vec![katniss_safe::change::GateStep {
            name: "tests".into(),
            ok: true,
            output: String::new(),
            secs: 0,
        }];
        c.diffstat = "3 files; 3 files changed".into();
        c.notices = vec!["Cargo.toml changes the project's dependencies or members".into()];
        c.advance(State::Verified, now(), "").unwrap();
    }
    c.save(&st).unwrap();
    c
}

#[test]
fn an_unchecked_change_cannot_even_be_offered_and_a_checked_one_is_a_preview_with_its_facts() {
    let d = daemon("apply");
    recording();
    sample_change(&d, State::Snapshotted);
    let r = apply(&d, &m(json!({}))).unwrap();
    assert_eq!(r["code"], "not_verified", "{r}");
    assert!(r["said"].as_str().unwrap().contains("check it first"));
    assert!(r.get("action").is_none(), "no preview was made");
    let d = daemon("apply2");
    sample_change(&d, State::Verified);
    let p = apply(&d, &m(json!({}))).unwrap();
    let preview = p["preview"].as_str().unwrap();
    assert!(
        preview.contains("katnissd (binaries)")
            && preview.contains("Checks passed: tests")
            && preview.contains("**Note:** Cargo.toml"),
        "{preview}"
    );
    assert!(preview.contains("go back by myself"));
    assert!(spawned().is_empty());
    let done = confirm(&d, None, &p).unwrap();
    assert!(done["said"]
        .as_str()
        .unwrap()
        .starts_with("Applying it now"));
    assert_eq!(
        spawned(),
        vec![
            vec!["heal", "apply", "c-test-flicker", "--who", "assistant"]
                .into_iter()
                .map(String::from)
                .collect::<Vec<_>>()
        ]
    );
}

#[test]
fn an_apply_is_refused_in_words_while_another_holds_the_lock_instead_of_failing_unseen() {
    let d = daemon("apply-busy");
    recording();
    sample_change(&d, State::Verified);
    let p = apply(&d, &m(json!({}))).unwrap();
    assert!(p.get("action").is_some(), "a preview while nothing runs");
    let _held = katniss_safe::apply::Lock::take(&store(&d), now(), "applying c-other").unwrap();
    let r = apply(&d, &m(json!({}))).unwrap();
    assert_eq!(r["code"], "busy", "{r}");
    assert!(
        r["said"].as_str().unwrap().contains("applying c-other"),
        "{r}"
    );
    let e = confirm(&d, None, &p).unwrap_err();
    assert!(e.starts_with("busy:"), "{e}");
    assert!(spawned().is_empty(), "nothing was started");
}

#[test]
fn the_apply_is_checked_again_at_the_yes_in_case_the_change_was_abandoned_meanwhile() {
    let d = daemon("apply3");
    recording();
    sample_change(&d, State::Verified);
    let p = apply(&d, &m(json!({}))).unwrap();
    let ab = change_abandon(&d, &m(json!({"change": "flicker"}))).unwrap();
    assert!(ab["said"].as_str().unwrap().starts_with("Dropped"), "{ab}");
    let e = confirm(&d, None, &p).unwrap_err();
    assert!(e.contains("not_verified"), "{e}");
    assert!(spawned().is_empty());
}

#[test]
fn starting_a_change_records_it_previews_a_thread_on_a_self_branch_and_backs_up_only_at_the_yes() {
    let d = daemon("start");
    recording();
    let t = Fake(Default::default());
    let r = change_start_with(
        &d,
        &t,
        &m(json!({"goal": "the console flickers when I resize it"})),
    )
    .unwrap();
    let id = r["change"].as_str().unwrap().to_string();
    assert!(
        r["said"]
            .as_str()
            .unwrap()
            .contains("Nothing of mine changes until it's checked"),
        "{r}"
    );
    let preview = r["preview"].as_str().unwrap();
    assert!(
        preview.contains("self/")
            && preview.contains("crates/katniss-safe")
            && preview.contains("the console flickers"),
        "{preview}"
    );
    assert!(
        t.0.lock()
            .unwrap()
            .iter()
            .all(|(tool, _)| tool != "t3_thread_launch"),
        "nothing started before the yes"
    );
    assert!(
        snapshot::list(&store(&d)).is_empty(),
        "and nothing backed up yet"
    );
    assert_eq!(
        Change::load(&store(&d), &id).unwrap().state,
        State::Proposed
    );
    // The thread starts in a worktree off the LOCAL main (what is installed), not origin's.
    let done = confirm(&d, Some(&t), &r).unwrap();
    assert!(
        done["said"]
            .as_str()
            .unwrap()
            .starts_with("Backed up, and started"),
        "{done}"
    );
    let calls = t.0.lock().unwrap().clone();
    let launch = &calls
        .iter()
        .find(|(tool, _)| tool == "t3_thread_launch")
        .unwrap()
        .1;
    assert_eq!(launch["workspaceStrategy"]["type"], "worktree");
    assert_eq!(launch["workspaceStrategy"]["baseRef"], "main");
    assert_eq!(launch["workspaceStrategy"]["startFromOrigin"], false);
    assert!(launch["workspaceStrategy"]["branch"]
        .as_str()
        .unwrap()
        .starts_with("self/"));
    let c = Change::load(&store(&d), &id).unwrap();
    assert_eq!(c.state, State::Snapshotted);
    assert!(
        c.snapshot.is_some() && c.thread.as_deref() == Some("11111111-1111-4111-8111-111111111111")
    );
    assert_eq!(snapshot::list(&store(&d)).len(), 1);
}

#[test]
fn a_change_for_a_project_that_isnt_there_is_not_left_recorded() {
    let d = daemon("noproject");
    recording();
    let t = Fake(Default::default());
    let r = change_start_with(&d, &t, &m(json!({"goal": "x", "project": "zebra farm"}))).unwrap();
    assert!(r.get("action").is_none(), "{r}");
    assert!(Change::list(&store(&d))
        .iter()
        .all(|c| c.state == State::Abandoned));
}

#[test]
fn checking_a_change_finds_its_worktree_from_its_thread_and_starts_the_gate_detached() {
    let d = daemon("verify");
    recording();
    let t = Fake(Default::default());
    let st = store(&d);
    let mut c = Change::new("c-v", "x", now());
    c.advance(State::Snapshotted, now(), "").unwrap();
    c.thread = Some("11111111-1111-4111-8111-111111111111".into());
    c.save(&st).unwrap();
    let r = change_verify_with(&d, Some(&t), &m(json!({}))).unwrap();
    assert_eq!(r["started"], true, "{r}");
    assert_eq!(
        spawned()[0],
        vec![
            "heal",
            "verify",
            "c-v",
            "--worktree",
            "/home/u/.t3/worktrees/katniss/self-x"
        ]
    );
    assert_eq!(
        Change::load(&st, "c-v").unwrap().worktree.as_deref(),
        Some("/home/u/.t3/worktrees/katniss/self-x")
    );
    // Nothing waiting to be checked: said.
    let d = daemon("verify2");
    let r = change_verify_with(&d, Some(&t), &m(json!({}))).unwrap();
    assert_eq!(r["found"], false);
}

#[test]
fn every_self_care_action_is_routed_and_none_can_confirm_itself() {
    // One op, `heal`, routed to `op`, and every variant of the registry is an action it answers.
    assert!(include_str!("../server.rs").contains("\"heal\" => done("));
    let d = daemon("routed");
    for c in katniss_core::capabilities::CAPABILITIES
        .iter()
        .filter(|c| c.op == "heal")
    {
        let action = c.variant.unwrap();
        // Previews that need arguments or a project say so; what matters is that none is "isn't a heal action".
        let r = op(&d, &m(json!({"action": action, "goal": "x"})));
        let said = match &r {
            Ok(v) => v.to_string(),
            Err((_, e)) => e.clone(),
        };
        assert!(!said.contains("isn't a heal action"), "{action}: {said}");
    }
    assert!(op(&d, &m(json!({"action": "format-the-disk"}))).is_err());
    assert!(op(&d, &m(json!({}))).is_err());
    // The apply, the rollback, the restart and the start of a change are previews: the model's call makes a pending
    // action, and only the person's confirm (which she can't call) runs them.
    use katniss_core::capabilities::Class;
    for variant in ["apply", "rollback", "restart", "build"] {
        let c = katniss_core::capabilities::CAPABILITIES
            .iter()
            .find(|c| c.op == "heal" && c.variant == Some(variant))
            .unwrap();
        assert_eq!(c.class, Class::Outside, "{variant}");
    }
    // The gate reads the class from the action: a preview-maker runs (and makes its preview), a read runs.
    let g = |a: &str| {
        crate::assistant::gate(
            katniss_core::capabilities::Target::Katniss,
            "heal",
            &m(json!({"action": a})),
        )
    };
    assert!(
        matches!(g("status"), crate::assistant::Gate::Run)
            && matches!(g("apply"), crate::assistant::Gate::Run)
    );
    assert!(matches!(g("nonsense"), crate::assistant::Gate::Refuse(_)));
    // And she can't confirm: the confirm is held for the person.
    assert!(matches!(
        crate::assistant::gate(
            katniss_core::capabilities::Target::Katniss,
            "pending_confirm",
            &m(json!({"action": 1}))
        ),
        crate::assistant::Gate::Confirm(..)
    ));
}

#[test]
fn self_care_is_off_until_the_person_turns_it_on() {
    let d = daemon("off");
    std::fs::write(d.paths.config_file(), "[social]\nsecrets = \"file\"\n").unwrap();
    let e = op(&d, &m(json!({"action": "status"}))).unwrap_err();
    assert_eq!(e.0, Code::NotReady);
    assert!(e.1.contains("self-care is off"), "{e:?}");
    assert!(
        snapshot::list(&store(&d)).is_empty(),
        "and nothing was done"
    );
}
