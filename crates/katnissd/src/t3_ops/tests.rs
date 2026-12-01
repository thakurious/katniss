//! A19.12's cases that need no A18: a recorded stand-in for T3 (no model, no T3) that fails the test on any write
//! made before the person's yes.

use super::*;
use chrono::NaiveTime;
use katniss_core::config::Config;
use katniss_core::paths::Paths;
use std::sync::Mutex;

const WRITES: &[&str] = &[
    "t3_thread_launch",
    "t3_thread_send",
    "t3_thread_interrupt",
    "t3_thread_update",
    "t3_thread_organize",
    "t3_thread_configure_set",
    "t3_queue_write",
    "t3_pending_request_respond",
    "t3_project_create",
    "t3_project_clone",
    "t3_project_update",
    "t3_project_delete",
    "pull_request_respond",
    "ci_rerun",
    "watch_pull_request",
    "unwatch_pull_request",
    "link_issue",
    "unlink_issue",
];

type Answer = dyn Fn(&str, &Value) -> Result<Value, String> + Send + Sync;

/// T3, recorded: answers each tool from `answer`, logs every call, and refuses writes until `allow_writes`.
struct Fake {
    log: Mutex<Vec<(String, Value)>>,
    writes_ok: std::sync::atomic::AtomicBool,
    answer: Box<Answer>,
}

impl Fake {
    fn new(answer: impl Fn(&str, &Value) -> Result<Value, String> + Send + Sync + 'static) -> Self {
        Self {
            log: Mutex::new(Vec::new()),
            writes_ok: std::sync::atomic::AtomicBool::new(false),
            answer: Box::new(answer),
        }
    }
    fn calls(&self, tool: &str) -> Vec<Value> {
        self.log
            .lock()
            .unwrap()
            .iter()
            .filter(|(t, _)| t == tool)
            .map(|(_, a)| a.clone())
            .collect()
    }
    fn wrote(&self) -> Vec<String> {
        self.log
            .lock()
            .unwrap()
            .iter()
            .filter(|(t, a)| is_write(t, a))
            .map(|(t, _)| t.clone())
            .collect()
    }
    fn yes(&self) {
        self.writes_ok
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }
}

fn is_write(tool: &str, a: &Value) -> bool {
    let named = match tool {
        "t3_thread_configure" if a.get("modelSelection").is_some() => "t3_thread_configure_set",
        "t3_queue" if a["action"] != "list" && a["action"] != "read" => "t3_queue_write",
        "t3_pending_request" if a["action"] == "respond" => "t3_pending_request_respond",
        t => t,
    };
    WRITES.contains(&named)
}

impl Tools for Fake {
    fn call(&self, tool: &str, args: Value) -> Result<Value, String> {
        self.log
            .lock()
            .unwrap()
            .push((tool.to_string(), args.clone()));
        (self.answer)(tool, &args)
    }
}

/// A fake for a local change: writes are allowed (local changes run at once, by design).
fn local(f: Fake) -> Fake {
    f.yes();
    f
}

fn daemon(name: &str) -> Daemon {
    let root = std::env::temp_dir().join(format!("katnissd-t3-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let paths = Paths::under(&root);
    std::fs::create_dir_all(&paths.config_dir).unwrap();
    std::fs::create_dir_all(&paths.data_dir).unwrap();
    std::fs::write(paths.config_file(), "[social]\nsecrets = \"file\"\n").unwrap();
    let conn = katniss_core::db::open(&paths.db_file()).unwrap();
    let d = Daemon::new(
        paths,
        Config::default(),
        katniss_core::day::DayClock::new(
            chrono_tz::Asia::Kolkata,
            NaiveTime::from_hms_opt(4, 0, 0).unwrap(),
        ),
        conn,
    );
    // The collector's copy of T3 (A2.3): three threads, two about authentication in acme-platform.
    for (id, title, project, branch, at) in [
        (
            T_WEB,
            "Keycloak web login",
            "acme-platform",
            "feat/keycloak-web",
            100,
        ),
        (
            T_MOB,
            "Keycloak mobile authentication",
            "acme-platform",
            "feat/keycloak-mobile",
            90,
        ),
        (
            T_OTP,
            "OTP retry backoff",
            "acme-platform",
            "fix/otp-retry",
            80,
        ),
    ] {
        d.db()
            .execute(
                "INSERT INTO sessions(id, tool, title, branch, last_at, meta) VALUES(?1, 'claude', ?2, ?3, ?4, ?5)",
                rusqlite::params![
                    format!("claude:{id}"),
                    title,
                    branch,
                    at,
                    json!({"t3": {"thread_id": id, "title": title, "project": project, "branch": branch, "deleted": false}}).to_string()
                ],
            )
            .unwrap();
    }
    d
}

const T_WEB: &str = "11111111-1111-4111-8111-111111111111";
const T_MOB: &str = "22222222-2222-4222-8222-222222222222";
const T_OTP: &str = "33333333-3333-4333-8333-333333333333";
const P_MAD: &str = "4b62e798-1397-44c1-816e-3deef03bde0c";

fn thread_json(id: &str) -> Value {
    let (title, status, pending, prs) = match id {
        T_WEB => ("Keycloak web login", "completed", 0, 1),
        T_MOB => ("Keycloak mobile authentication", "running", 0, 0),
        T_OTP => ("OTP retry backoff", "waiting", 1, 0),
        _ => ("Unknown", "idle", 0, 0),
    };
    // An hour or two ago, whatever day the tests run (a fixed date aged into "yesterday" on 2026-11-30).
    let at = |h: i64| {
        (chrono::Utc::now() - chrono::Duration::hours(h))
            .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
    };
    json!({"threadId": id, "projectId": P_MAD, "title": title, "status": status, "pendingRequestCount": pending,
           "openPullRequestCount": prs, "providerInstanceId": "claudeAgent_team", "model": "claude-opus-5-5",
           "latestRunId": format!("run:{id}:1"), "activeRunId": if status == "running" { json!(format!("run:{id}:1")) } else { Value::Null },
           "parentThreadId": null, "runCount": 1, "createdAt": at(2), "updatedAt": at(1)})
}

fn projects() -> Value {
    json!({"projects": [
        {"id": P_MAD, "title": "acme-platform", "workspaceRoot": "/home/u/Work/acme-platform", "deletedAt": null, "archivedAt": null,
         "repositoryIdentity": {"displayName": "Acme-co/acme-platform", "owner": "Acme-co", "name": "acme-platform"}},
        {"id": "p-katniss", "title": "katniss", "workspaceRoot": "/home/u/Projects/katniss", "deletedAt": null, "archivedAt": null,
         "repositoryIdentity": {"displayName": "thakurious/katniss", "owner": "thakurious", "name": "katniss"}}
    ], "nextCursor": null})
}

fn caps() -> Value {
    let claude = |instance: &str, name: &str| {
        json!({"providerInstanceId": instance, "driverKind": "claudeAgent", "displayName": name, "constraints": [], "models": [
            {"id": "claude-opus-5-5", "label": "Claude Opus 5.5", "options": [{"id": "effort", "values": ["low", "medium", "high", "xhigh", "max"], "default": "medium"}]},
            {"id": "claude-sonnet-5-5", "label": "Claude Sonnet 5.5", "options": [{"id": "effort", "values": ["low", "medium", "high"], "default": "high"}]}]})
    };
    json!({"providers": [
        claude("claudeAgent_personal", "Claude Personal Pro"),
        claude("claudeAgent_team", "Claude Personal Team"),
        {"providerInstanceId": "codex", "driverKind": "codex", "displayName": "Codex", "models": [], "constraints": ["Codex CLI is not authenticated."]},
    ]})
}

/// T3 as recorded for these cases: the three threads, the two projects, a question on the OTP thread.
fn t3(tool: &str, a: &Value) -> Result<Value, String> {
    Ok(match tool {
        "t3_thread_read" => {
            json!({"thread": thread_json(a["threadId"].as_str().unwrap_or("")), "items": [
            {"type": "assistant_message", "text": "MFA is behind a flag and the tests pass. Next I would open a PR.", "status": "completed"}]})
        }
        "t3_thread_list" => {
            let want: Vec<&str> = a["statuses"]
                .as_array()
                .map(|s| s.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            let all: Vec<Value> = [T_WEB, T_MOB, T_OTP]
                .iter()
                .map(|id| thread_json(id))
                .collect();
            let contains = a["titleContains"].as_str().unwrap_or("").to_lowercase();
            let threads: Vec<Value> = all
                .into_iter()
                .filter(|t| want.is_empty() || want.contains(&t["status"].as_str().unwrap_or("")))
                .filter(|t| {
                    t["title"]
                        .as_str()
                        .unwrap_or("")
                        .to_lowercase()
                        .contains(&contains)
                })
                .collect();
            json!({"total": threads.len(), "threads": threads, "nextCursor": null})
        }
        "t3_thread_search" => json!({"threads": []}),
        "t3_project_list" => projects(),
        "orchestrator_capabilities" => caps(),
        "t3_pending_request" => match a["action"].as_str() {
            Some("list") if a["threadId"] == T_OTP => json!({"requestIds": ["req-1"]}),
            Some("list") => json!({"requestIds": []}),
            Some("read") => {
                json!({"requestId": "req-1", "questions": [{"id": "store", "header": "Store", "question": "Redis or Postgres for the retry counter?",
                "options": [{"label": "Redis", "description": "fast, it expires keys"}, {"label": "Postgres", "description": "one store less"}]}]})
            }
            _ => json!({"sequence": 7}),
        },
        "t3_thread_launch" => {
            json!({"threadId": "44444444-4444-4444-8444-444444444444", "link": "[x](t3-thread://v2/e/4)"})
        }
        _ => json!({"ok": true}),
    })
}

fn m(v: Value) -> Map<String, Value> {
    v.as_object().cloned().unwrap()
}

#[test]
fn several_matches_are_a_question_and_nothing_is_done() {
    let d = daemon("ambiguous");
    let f = Fake::new(t3);
    let r = thread_with(
        &d,
        &f,
        &m(json!({"thread": "keycloak", "project": "acme"})),
    )
    .unwrap();
    assert_eq!(r["ambiguous"], true, "{r}");
    let choices: Vec<&str> = r["choices"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert_eq!(choices.len(), 2, "{choices:?}");
    // Running before done (A19.4's tie rule), each with its state.
    assert!(
        choices[0].starts_with("Keycloak mobile authentication, running"),
        "{choices:?}"
    );
    assert!(choices[1].contains("done, PR open"), "{choices:?}");
    assert!(r["said"].as_str().unwrap().starts_with("Which one? 1. "));
    assert!(f.wrote().is_empty());
    // The same question stops an organize, a stop, a start: nothing is touched.
    let r = organize_with(
        &d,
        &local(Fake::new(t3)),
        &m(json!({"thread": "keycloak", "action": "settle"})),
    )
    .unwrap();
    assert_eq!(r["ambiguous"], true);
}

#[test]
fn one_match_reads_its_state_in_one_line() {
    let d = daemon("one");
    let f = Fake::new(t3);
    let r = thread_with(&d, &f, &m(json!({"thread": "the OTP one"}))).unwrap();
    assert_eq!(r["state"], "waiting for you");
    let said = r["said"].as_str().unwrap();
    assert!(
        said.starts_with("OTP retry backoff is waiting for you, ") && said.ends_with(" ago."),
        "{said}"
    );
    let r = thread_with(
        &d,
        &f,
        &m(json!({"thread": "keycloak web", "show": "reply"})),
    )
    .unwrap();
    assert_eq!(
        r["said"],
        "Keycloak web login said: MFA is behind a flag and the tests pass."
    );
    let r = thread_with(
        &d,
        &f,
        &m(json!({"thread": "otp retry", "show": "question"})),
    )
    .unwrap();
    assert_eq!(
        r["said"],
        "OTP retry backoff asks: Redis or Postgres for the retry counter? (Redis, Postgres)"
    );
    assert_eq!(r["choices"], json!(["Redis", "Postgres"]));
    // By branch, too.
    let r = thread_with(&d, &f, &m(json!({"thread": "keycloak mobile branch"}))).unwrap();
    assert_eq!(r["title"], "Keycloak mobile authentication");
    assert!(f.wrote().is_empty());
}

#[test]
fn an_unknown_thread_or_project_is_said_not_an_error() {
    let d = daemon("unknown");
    let f = Fake::new(t3);
    let r = thread_with(&d, &f, &m(json!({"thread": "quantum billing"}))).unwrap();
    assert_eq!(r["found"], false);
    assert!(
        r["said"]
            .as_str()
            .unwrap()
            .contains("I don't see a coding thread"),
        "{r}"
    );
    // Names didn't settle it, so T3's own message search was asked once.
    assert_eq!(f.calls("t3_thread_search").len(), 1);
    let r = start_with(
        &d,
        &f,
        &m(json!({"project": "zebra farm", "text": "add MFA"})),
    )
    .unwrap();
    assert!(
        r["said"]
            .as_str()
            .unwrap()
            .contains("T3 has no project like"),
        "{r}"
    );
    assert!(r.get("action").is_none());
}

#[test]
fn a_start_is_a_preview_and_starts_once_on_the_yes() {
    let d = daemon("start");
    let f = Fake::new(t3);
    let r = start_with(&d, &f, &m(json!({"project": "acme platform", "text": "Fix Robin's OTP bug: the retry counter resets. api_key=sk-live-123456789012345678901234",
        "model": "Opus 5.5", "effort": "high", "plan": true}))).unwrap();
    let preview = r["preview"].as_str().unwrap();
    for part in [
        "**New thread in acme-platform**",
        "Claude Opus 5.5 (high)",
        "plans first",
        "full access",
        "Fix Robin's OTP bug",
    ] {
        assert!(preview.contains(part), "{part} in {preview}");
    }
    assert!(
        !preview.contains("sk-live-1234"),
        "redacted before it reaches a model through T3: {preview}"
    );
    assert!(r["said"].as_str().unwrap().ends_with("Start it?"));
    assert!(
        f.wrote().is_empty(),
        "nothing written before the yes: {:?}",
        f.wrote()
    );
    // The same request twice is one preview.
    let again = start_with(&d, &f, &m(json!({"project": "acme platform", "text": "Fix Robin's OTP bug: the retry counter resets. api_key=sk-live-123456789012345678901234",
        "model": "Opus 5.5", "effort": "high", "plan": true}))).unwrap();
    assert_eq!(again["action"], r["action"]);
    // The yes: launched once, with its own request id, the spoken-summary schema, plan mode and the model.
    f.yes();
    let id = r["action"].as_i64().unwrap();
    let c = integ::confirm(&d.db(), id).unwrap();
    let out = confirmed_with(&f, &d, &c).unwrap();
    assert!(out["said"].as_str().unwrap().starts_with("Started"));
    let launches = f.calls("t3_thread_launch");
    assert_eq!(launches.len(), 1);
    let l = &launches[0];
    assert_eq!(l["projectId"], P_MAD);
    assert_eq!(l["interactionMode"], "plan");
    assert_eq!(l["runtimeMode"], "full-access");
    assert_eq!(l["clientRequestId"], format!("katniss-action-{id}"));
    assert_eq!(l["modelSelection"]["model"], "claude-opus-5-5");
    assert_eq!(
        l["modelSelection"]["instanceId"], "claudeAgent_team",
        "the account the person used last"
    );
    assert_eq!(
        l["modelSelection"]["options"],
        json!([{"id": "effort", "value": "high"}])
    );
    // No output schema (D61): the thread writes for the person.
    assert!(l.get("outputSchema").is_none(), "{l}");
    // Twice confirmed sends once.
    assert!(integ::confirm(&d.db(), id).is_err());
}

#[test]
fn a_question_is_answered_with_the_persons_pick_once() {
    let d = daemon("answer");
    let f = Fake::new(t3);
    let r = answer_with(
        &d,
        &f,
        &m(json!({"thread": "otp", "answers": "the first one"})),
    )
    .unwrap();
    assert_eq!(r["said"], "I'll answer OTP retry backoff: Redis. Send it?");
    assert!(f.wrote().is_empty());
    f.yes();
    let c = integ::confirm(&d.db(), r["action"].as_i64().unwrap()).unwrap();
    confirmed_with(&f, &d, &c).unwrap();
    let responds: Vec<Value> = f
        .calls("t3_pending_request")
        .into_iter()
        .filter(|a| a["action"] == "respond")
        .collect();
    assert_eq!(responds.len(), 1);
    assert_eq!(responds[0]["answers"], json!({"store": "Redis"}));
    assert_eq!(responds[0]["requestId"], "req-1");
    // An open answer goes as said; a thread with no question says so.
    let r = answer_with(
        &d,
        &Fake::new(t3),
        &m(json!({"thread": "otp", "answers": "Postgres, and keep the TTL short"})),
    )
    .unwrap();
    assert!(r["said"].as_str().unwrap().contains("Postgres"), "{r}");
    let r = answer_with(
        &d,
        &Fake::new(t3),
        &m(json!({"thread": "keycloak web", "answers": "yes"})),
    )
    .unwrap();
    assert!(r["said"]
        .as_str()
        .unwrap()
        .contains("isn't asking anything"));
}

#[test]
fn picks_are_heard_by_number_ordinal_or_label() {
    let opts = vec![json!({"label": "Redis"}), json!({"label": "Postgres"})];
    assert_eq!(
        pick_option(&opts, "the first one").unwrap()["label"],
        "Redis"
    );
    assert_eq!(pick_option(&opts, "2").unwrap()["label"], "Postgres");
    assert_eq!(pick_option(&opts, "postgres").unwrap()["label"], "Postgres");
    assert_eq!(
        pick_option(&opts, "Redis, please").unwrap()["label"],
        "Redis"
    );
    assert!(pick_option(&opts, "neither, use a file").is_none());
}

#[test]
fn bulk_organizing_is_one_preview_and_a_few_run_with_their_undo() {
    let d = daemon("organize");
    // Five done threads in a project: a preview listing them, nothing archived before the yes.
    let five = Fake::new(|tool, a| match tool {
        "t3_thread_list" => Ok(
            json!({"threads": (0..5).map(|i| json!({"threadId": format!("t{i}"), "title": format!("Done thing {i}"), "status": "completed", "parentThreadId": null, "updatedAt": "2026-11-01T10:00:00Z"})).collect::<Vec<_>>()}),
        ),
        _ => t3(tool, a),
    });
    let r = organize_with(
        &d,
        &five,
        &m(json!({"project": "katniss", "status": "done", "older_days": 7, "action": "archive"})),
    )
    .unwrap();
    assert!(
        r["preview"].as_str().unwrap().contains("- Done thing 4"),
        "{r}"
    );
    assert_eq!(r["said"], "That's 5 threads to archive. Go ahead?");
    assert!(five.wrote().is_empty());
    five.yes();
    let c = integ::confirm(&d.db(), r["action"].as_i64().unwrap()).unwrap();
    let out = confirmed_with(&five, &d, &c).unwrap();
    assert_eq!(out["count"], 5);
    assert_eq!(five.calls("t3_thread_organize").len(), 5);
    // One thread: runs at once, and its undo is the inverse, which the assistant's undo picks up.
    let f = local(Fake::new(t3));
    let p = m(json!({"thread": "otp retry", "action": "pin"}));
    let r = organize_with(&d, &f, &p).unwrap();
    assert_eq!(r["said"], "Pinned OTP retry backoff.");
    let u = crate::assistant::undo::recipe(
        katniss_core::capabilities::Target::Katniss,
        "t3_organize",
        &p,
        &r,
        None,
    )
    .unwrap();
    assert_eq!(u.op, "t3_organize");
    assert_eq!(u.params, json!({"threads": [T_OTP], "action": "unpin"}));
    // Snoozing needs a day in words, and comes back at 09:00 local.
    let r = organize_with(
        &d,
        &local(Fake::new(t3)),
        &m(json!({"thread": "otp retry", "action": "snooze"})),
    );
    assert!(r.is_err());
    let f = local(Fake::new(t3));
    organize_with(
        &d,
        &f,
        &m(json!({"thread": "otp retry", "action": "snooze", "until": "2026-12-07"})),
    )
    .unwrap();
    assert_eq!(
        f.calls("t3_thread_organize")[0]["snoozedUntil"],
        "2026-12-07T03:30:00Z"
    );
}

#[test]
fn rename_and_configure_take_back_exactly_what_they_changed() {
    let d = daemon("rename");
    let f = local(Fake::new(t3));
    let r = rename_with(
        &d,
        &f,
        &m(json!({"thread": "otp retry", "title": "OTP retry with backoff"})),
    )
    .unwrap();
    assert_eq!(
        f.calls("t3_thread_update")[0],
        json!({"threadId": T_OTP, "action": "rename", "title": "OTP retry with backoff"})
    );
    assert_eq!(
        r["undo"]["params"],
        json!({"thread": T_OTP, "title": "OTP retry backoff"})
    );
    let f = local(Fake::new(|tool, a| match tool {
        "t3_thread_configure" if a.get("modelSelection").is_none() => Ok(
            json!({"modelSelection": {"instanceId": "claudeAgent_team", "model": "claude-opus-5-5"}}),
        ),
        _ => t3(tool, a),
    }));
    let r = configure_with(
        &d,
        &f,
        &m(json!({"thread": "otp retry", "model": "sonnet"})),
    )
    .unwrap();
    assert_eq!(
        r["said"],
        "OTP retry backoff now runs on Claude Sonnet 5.5."
    );
    let set = f
        .calls("t3_thread_configure")
        .into_iter()
        .find(|a| a.get("modelSelection").is_some())
        .unwrap();
    assert_eq!(
        set["modelSelection"]["instanceId"], "claudeAgent_team",
        "the thread's own account"
    );
    assert_eq!(r["undo"]["params"]["selection"]["model"], "claude-opus-5-5");
}

#[test]
fn models_resolve_as_said_and_ask_when_the_account_is_unclear() {
    let c = caps();
    let m1 = pick_model(&c, "Opus 5.5", Some("high"), Some("claudeAgent_team")).unwrap();
    assert_eq!(
        (m1["instanceId"].as_str(), m1["model"].as_str()),
        (Some("claudeAgent_team"), Some("claude-opus-5-5"))
    );
    assert_eq!(m1["label"], "Claude Opus 5.5 (high)");
    let e = pick_model(&c, "sonnet", Some("max"), Some("claudeAgent_team")).unwrap_err();
    assert!(
        e.contains("doesn't take") && e.contains("low, medium, high"),
        "{e}"
    );
    let e = pick_model(&c, "opus", None, None).unwrap_err();
    assert!(e.starts_with("Which account for Claude Opus 5.5?"), "{e}");
    // Naming the account settles it; a provider that can't run is never picked.
    let m2 = pick_model(&c, "opus on pro", None, None).unwrap();
    assert_eq!(m2["instanceId"], "claudeAgent_personal");
    assert!(pick_model(&c, "codex", None, None).is_err());
}

#[test]
fn the_overview_counts_needs_you_first() {
    let d = daemon("overview");
    let f = Fake::new(|tool, a| match tool {
        "t3_thread_list" => {
            let s = a["statuses"].to_string();
            Ok(if s.contains("running") {
                json!({"threads": [thread_json(T_MOB), thread_json(T_OTP)]})
            } else {
                // Finished just now: today.
                let mut t = thread_json(T_WEB);
                t["updatedAt"] = json!(chrono::Utc::now().to_rfc3339());
                json!({"threads": [t]})
            })
        }
        _ => t3(tool, a),
    });
    let r = overview_with(&d, &f, &Map::new()).unwrap();
    assert_eq!(
        r["said"],
        "One waiting for you, one running, one done today."
    );
    assert_eq!(r["waiting"][0]["title"], "OTP retry backoff");
    assert!(f.wrote().is_empty());
}

#[test]
fn changes_are_read_from_the_threads_folder() {
    let d = daemon("changes");
    let repo = d.paths.data_dir.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    let git = |args: &[&str]| {
        assert!(std::process::Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(args)
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@t")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@t")
            .output()
            .unwrap()
            .status
            .success());
    };
    git(&["init", "-q"]);
    std::fs::write(repo.join("a.txt"), "one\ntwo\n").unwrap();
    git(&["add", "."]);
    git(&["commit", "-qm", "first"]);
    std::fs::write(repo.join("a.txt"), "one\nthree\nfour\n").unwrap();
    std::fs::write(repo.join("b.txt"), "new\n").unwrap();
    let path = repo.to_string_lossy().into_owned();
    let f = Fake::new(move |tool, a| match tool {
        "t3_thread_read" => {
            let mut t = thread_json(a["threadId"].as_str().unwrap_or(""));
            t["worktreePath"] = json!(path);
            Ok(json!({"thread": t}))
        }
        _ => t3(tool, a),
    });
    let r = thread_with(
        &d,
        &f,
        &m(json!({"thread": "otp retry", "show": "changes"})),
    )
    .unwrap();
    assert_eq!(r["said"], "OTP retry backoff: 2 uncommitted files (+2 −1).");
}

/// 2026-11-30: T3 pages the newest items oldest first; the last reply is the page's last, and the activity is told
/// newest first.
#[test]
fn the_last_reply_is_the_newest_and_activity_is_newest_first() {
    let d = daemon("newest");
    let f = Fake::new(|tool, a| match tool {
        "t3_thread_read" if a["view"] == "messages" => Ok(
            json!({"thread": thread_json(a["threadId"].as_str().unwrap_or("")), "items": [
            {"type": "assistant_message", "text": "The ticket is thin, so I'll read the webhook code.", "status": "completed"},
            {"type": "tool", "title": "Edit callback.ts", "status": "completed"},
            {"type": "assistant_message", "text": "Committed the fix: late delivery failures are now recorded.", "status": "completed"}]}),
        ),
        "t3_thread_read" => Ok(
            json!({"thread": thread_json(a["threadId"].as_str().unwrap_or("")), "items": [
            {"type": "tool", "title": "Read webhook.ts", "status": "completed"},
            {"type": "tool", "title": "Run the tests", "status": "completed"}]}),
        ),
        _ => t3(tool, a),
    });
    let r = thread_with(&d, &f, &m(json!({"thread": "otp retry", "show": "reply"}))).unwrap();
    assert!(
        r["reply"]
            .as_str()
            .unwrap()
            .starts_with("Committed the fix"),
        "{r}"
    );
    let r = thread_with(
        &d,
        &f,
        &m(json!({"thread": "otp retry", "show": "activity"})),
    )
    .unwrap();
    assert_eq!(r["activity"][0]["title"], "Run the tests", "{r}");
}

/// 2026-11-30: a thread that committed its work on its branch has changes (it read as "no changes").
#[test]
fn a_thread_s_commits_on_its_branch_are_its_changes() {
    let d = daemon("branch");
    let repo = std::env::temp_dir().join(format!("katniss-t3-branch-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&repo);
    std::fs::create_dir_all(&repo).unwrap();
    let git = |args: &[&str]| {
        let ok = std::process::Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(args)
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@example.com")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@example.com")
            .status()
            .unwrap()
            .success();
        assert!(ok, "git {args:?}");
    };
    git(&["init", "-q", "-b", "main"]);
    std::fs::write(repo.join("a.txt"), "one\n").unwrap();
    git(&["add", "."]);
    git(&["commit", "-qm", "first"]);
    git(&["checkout", "-qb", "fix/webhooks"]);
    std::fs::write(repo.join("a.txt"), "one\ntwo\nthree\n").unwrap();
    git(&["commit", "-qam", "Record late delivery failures"]);
    git(&["checkout", "-q", "main"]);
    let path = repo.to_string_lossy().into_owned();
    let f = Fake::new(move |tool, a| match tool {
        "t3_thread_read" => {
            let mut t = thread_json(a["threadId"].as_str().unwrap_or(""));
            t["worktreePath"] = json!(path);
            t["branch"] = json!("fix/webhooks");
            Ok(json!({"thread": t}))
        }
        _ => t3(tool, a),
    });
    let r = thread_with(
        &d,
        &f,
        &m(json!({"thread": "otp retry", "show": "changes"})),
    )
    .unwrap();
    let said = r["said"].as_str().unwrap();
    assert!(said.contains("1 commit on fix/webhooks"), "{said}");
    assert_eq!(
        r["changes"]["committed"]["subjects"][0],
        "Record late delivery failures"
    );
    let _ = std::fs::remove_dir_all(&repo);
}

#[test]
fn a_new_tool_and_a_running_out_sign_in_reach_the_inbox() {
    let d = daemon("inbox");
    let mut r = katniss_connect::t3_tools::Review::default();
    r.new.push("t3_thread_fork".into());
    record_review(&d, &r);
    let s = secrets(&d);
    signin::store(
        s.as_ref(),
        &signin::Token {
            access: "tok".into(),
            expires_at: 10 * 86_400,
            scope: String::new(),
        },
    )
    .unwrap();
    assert_eq!(check_signin(&d, 9 * 86_400), SignIn::Valid { days_left: 1 });
    assert_eq!(check_signin(&d, 0), SignIn::Valid { days_left: 10 });
    let titles: Vec<String> = d
        .db()
        .prepare("SELECT title FROM inbox ORDER BY id")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .flatten()
        .collect();
    assert_eq!(
        titles,
        vec![
            "T3 has a new ability: t3_thread_fork",
            "Sign in to T3 again soon"
        ]
    );
    // Expired: one item, made once however often it is checked.
    check_signin(&d, 11 * 86_400);
    check_signin(&d, 12 * 86_400);
    let n: i64 = d
        .db()
        .query_row(
            "SELECT count(*) FROM inbox WHERE key='t3:signin'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(n, 1);
}

#[test]
fn every_t3_capability_is_dispatched_and_every_tool_place_names_a_real_capability() {
    let server = include_str!("../server.rs");
    for c in katniss_core::capabilities::CAPABILITIES
        .iter()
        .filter(|c| c.op.starts_with("t3_"))
    {
        assert!(
            server.contains(&format!("\"{}\" =>", c.op)),
            "{} isn't dispatched",
            c.op
        );
    }
    let ours: Vec<&str> = katniss_core::capabilities::CAPABILITIES
        .iter()
        .map(|c| c.op)
        .collect();
    // A18's three (t3_threads, t3_send, t3_pr_merge) join when the branches merge.
    for cap in katniss_connect::t3_tools::capabilities() {
        if matches!(cap, "t3_threads" | "t3_send" | "t3_pr_merge") {
            continue;
        }
        assert!(
            ours.contains(&cap),
            "t3_tools places a tool in {cap}, which isn't a capability"
        );
    }
}

/// 2026-11-30 (the analytics thread): a run answers with its table, then, asked for an output, "I've submitted the
/// output". The reply is the whole run (an earlier run's message left out), and what it submitted is read with
/// `t3_thread_wait`; she had read only the last line and thought the numbers were hidden.
#[test]
fn a_finished_run_is_read_whole_with_its_output() {
    let d = daemon("whole");
    let f = Fake::new(|tool, a| match tool {
        "t3_thread_read" if a["view"] == "messages" => {
            let id = a["threadId"].as_str().unwrap_or("");
            let mut th = thread_json(id);
            th["status"] = json!("completed");
            let run = th["latestRunId"].as_str().unwrap_or("").to_string();
            Ok(json!({"thread": th, "items": [
                {"type": "assistant_message", "runId": "run:older", "text": "All seven runs succeeded.", "status": "completed"},
                {"type": "user_message", "runId": run, "text": "Give me the numbers.", "status": "completed"},
                {"type": "assistant_message", "runId": run, "text": "| Run | Read |\n|---|---|\n| 11-23 | 6,517,280 |", "status": "completed"},
                {"type": "assistant_message", "runId": run, "text": "I've submitted the output.", "status": "completed"}]}))
        }
        "t3_thread_wait" => Ok(
            json!({"threadId": a["threadId"], "status": "completed", "timedOut": false,
                                      "output": {"said": "Tabulated the rows for Nov 23 to 29.", "needs_you": false}}),
        ),
        _ => t3(tool, a),
    });
    let r = thread_with(&d, &f, &m(json!({"thread": "otp retry", "show": "reply"}))).unwrap();
    let reply = r["reply"].as_str().unwrap();
    assert!(
        reply.contains("6,517,280") && reply.contains("submitted the output"),
        "{r}"
    );
    assert!(
        !reply.contains("All seven runs"),
        "only the latest run: {r}"
    );
    assert_eq!(
        r["output"]["said"], "Tabulated the rows for Nov 23 to 29.",
        "{r}"
    );
}

/// T3's app link to a thread, from the thread's own link (2026-11-30: "Open in T3" only started the app).
#[test]
fn a_thread_opens_by_its_app_link() {
    let link = "[Analytics ETL health check](t3-thread://v2/c710c377-79fd-4ed8-9c4a-1360c24a3965/mcp:launch:3acc)";
    assert_eq!(
        deep_link(link, "mcp:launch:3acc").as_deref(),
        Some("t3code://threads/c710c377-79fd-4ed8-9c4a-1360c24a3965/mcp%3Alaunch%3A3acc")
    );
    assert_eq!(deep_link("", "t1"), None);
}

// ---- duplicates, ids and "the first one" ----------------------------------------------------------------------

const SUB_A: &str = "thread:subagent:c9f03587f6633a38";
const SUB_B: &str = "thread:subagent:91a447332526b20b";
const LAUNCH: &str = "mcp:launch:9d0bc97211bcb6e632bac7f2e11ed1ff481644e68fed87f04862ee8ba9e5aff0";

/// Two threads with one title (the ones T3's subagents leave), and the collector holding the first one twice.
fn twins(name: &str) -> Daemon {
    let d = daemon(name);
    for (row, id, at) in [("a", SUB_A, 200), ("a2", SUB_A, 200), ("b", SUB_B, 190)] {
        d.db()
            .execute(
                "INSERT INTO sessions(id, tool, title, branch, last_at, meta) VALUES(?1, 'claude', ?2, '', ?3, ?4)",
                rusqlite::params![
                    format!("claude:{row}"),
                    "Pixel-compare Settings UI to Figma",
                    at,
                    json!({"t3": {"thread_id": id, "title": "Pixel-compare Settings UI to Figma", "project": "acme-platform", "deleted": false}}).to_string()
                ],
            )
            .unwrap();
    }
    d
}

fn twin_t3(tool: &str, a: &Value) -> Result<Value, String> {
    let sub = |id: &str, h: i64| {
        let at = (chrono::Utc::now() - chrono::Duration::hours(h))
            .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        json!({"threadId": id, "projectId": P_MAD, "title": "Pixel-compare Settings UI to Figma", "status": "idle",
               "openPullRequestCount": 0, "parentThreadId": "2dd85f9b-4827-42f0-b488-06e907d0d539", "updatedAt": at})
    };
    Ok(match tool {
        "t3_thread_read" => match a["threadId"].as_str() {
            Some(SUB_A) => json!({"thread": sub(SUB_A, 1), "items": []}),
            Some(SUB_B) => json!({"thread": sub(SUB_B, 2), "items": []}),
            _ => json!({"thread": null, "items": []}),
        },
        "t3_thread_list"
            if a["titleContains"]
                .as_str()
                .is_some_and(|c| c.to_lowercase().contains("pixel")) =>
        {
            json!({"threads": [sub(SUB_A, 1), sub(SUB_B, 2)], "nextCursor": null})
        }
        _ => t3(tool, a)?,
    })
}

fn archived(f: &Fake) -> Vec<String> {
    f.calls("t3_thread_organize")
        .iter()
        .filter(|a| a["action"] == "archive")
        .filter_map(|a| a["threadId"].as_str().map(str::to_string))
        .collect()
}

#[test]
fn every_shape_of_thread_id_is_an_id() {
    for id in [T_WEB, SUB_A, LAUNCH] {
        assert_eq!(thread_id_of(id).as_deref(), Some(id), "{id}");
    }
    // The link T3 writes, with or without the markdown around it.
    let link = format!("t3-thread://v2/c710c377-79fd-4ed8-9c4a-1360c24a3965/{SUB_A}");
    assert_eq!(thread_id_of(&link).as_deref(), Some(SUB_A));
    assert_eq!(
        thread_id_of(&format!("[x]({link})")).as_deref(),
        Some(SUB_A)
    );
    for not in [
        "Keycloak web login",
        "feat/keycloak-web",
        "the first one",
        "1",
        "thread:subagent",
    ] {
        assert_eq!(thread_id_of(not), None, "{not}");
    }
}

#[test]
fn answers_to_which_one_are_places_or_all() {
    for (said, want) in [
        ("the first one", Pick::Nth(1)),
        ("First", Pick::Nth(1)),
        ("2", Pick::Nth(2)),
        ("number two", Pick::Nth(2)),
        ("the 3rd one", Pick::Nth(3)),
        ("the last one", Pick::Last),
        ("both", Pick::All),
        ("both of them", Pick::All),
        ("all of them", Pick::All),
    ] {
        assert_eq!(answer_of(said), Some(want), "{said}");
    }
    for not in [
        "Keycloak web login",
        "one",
        "archive the first",
        "the OTP one",
    ] {
        assert_eq!(answer_of(not), None, "{not}");
    }
}

#[test]
fn a_thread_id_names_a_thread_even_a_subagents() {
    let d = twins("by-id");
    let f = local(Fake::new(twin_t3));
    let r = organize_with(&d, &f, &m(json!({"thread": SUB_B, "action": "archive"}))).unwrap();
    assert_eq!(archived(&f), vec![SUB_B.to_string()], "{r}");
    assert_eq!(r["said"], "Archived Pixel-compare Settings UI to Figma.");
    // An id T3 doesn't know is said, and nothing is archived.
    let f = local(Fake::new(twin_t3));
    let r = organize_with(
        &d,
        &f,
        &m(json!({"thread": "thread:subagent:00000000deadbeef", "action": "archive"})),
    )
    .unwrap();
    assert_eq!(r["found"], false, "{r}");
    assert!(
        r["said"]
            .as_str()
            .unwrap()
            .contains("I don't see a coding thread with the id"),
        "{r}"
    );
    assert!(archived(&f).is_empty());
}

#[test]
fn the_same_thread_twice_is_one_and_two_with_one_title_are_asked_by_id() {
    let d = twins("same-title");
    let f = local(Fake::new(twin_t3));
    let r = organize_with(
        &d,
        &f,
        &m(json!({"thread": "Pixel-compare Settings UI to Figma", "action": "archive"})),
    )
    .unwrap();
    // The collector's duplicate row of SUB_A doesn't make a third choice.
    assert_eq!(r["ambiguous"], true, "{r}");
    assert_eq!(r["threads"].as_array().unwrap().len(), 2, "{r}");
    let ids: Vec<&str> = r["threads"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| t["thread"].as_str())
        .collect();
    assert_eq!(ids, vec![SUB_A, SUB_B]);
    assert!(r["answer_with"].as_str().unwrap().contains("id"));
    assert!(archived(&f).is_empty());
}

#[test]
fn the_first_one_answers_which_one() {
    let d = twins("first-one");
    let f = local(Fake::new(twin_t3));
    let ask = m(json!({"thread": "Pixel-compare Settings UI to Figma", "action": "archive"}));
    organize_with(&d, &f, &ask).unwrap();
    let r = organize_with(
        &d,
        &f,
        &m(json!({"thread": "the second one", "action": "archive"})),
    )
    .unwrap();
    assert_eq!(archived(&f), vec![SUB_B.to_string()], "{r}");
    assert_eq!(r["undo"]["params"]["threads"], json!([SUB_B]));
    // Asked again, answered "both": the two, each once.
    let f = local(Fake::new(twin_t3));
    organize_with(&d, &f, &ask).unwrap();
    organize_with(&d, &f, &m(json!({"thread": "both", "action": "archive"}))).unwrap();
    assert_eq!(archived(&f), vec![SUB_A.to_string(), SUB_B.to_string()]);
    // A place she wasn't offered is said.
    let f = local(Fake::new(twin_t3));
    organize_with(&d, &f, &ask).unwrap();
    let r = organize_with(
        &d,
        &f,
        &m(json!({"thread": "the fifth one", "action": "archive"})),
    )
    .unwrap();
    assert!(r["said"].as_str().unwrap().contains("only two"), "{r}");
    assert!(archived(&f).is_empty());
}

#[test]
fn all_archives_every_match_and_a_stale_answer_is_nothing() {
    let d = twins("all");
    let f = local(Fake::new(twin_t3));
    let r = organize_with(
        &d,
        &f,
        &m(json!({"thread": "Pixel-compare Settings UI to Figma", "all": true, "action": "archive"})),
    )
    .unwrap();
    assert_eq!(
        archived(&f),
        vec![SUB_A.to_string(), SUB_B.to_string()],
        "{r}"
    );
    assert_eq!(r["said"], "Archived 2 threads.");
    // No question was asked, so "the first one" names nothing.
    let d = twins("stale");
    let f = local(Fake::new(twin_t3));
    let r = organize_with(
        &d,
        &f,
        &m(json!({"thread": "the first one", "action": "archive"})),
    )
    .unwrap();
    assert!(
        r["said"]
            .as_str()
            .unwrap()
            .contains("I don't see a coding thread"),
        "{r}"
    );
    assert!(archived(&f).is_empty());
}

#[test]
fn a_subagent_thread_the_collector_hasnt_seen_is_found_by_title() {
    // Search skips subagents; the list sees them.
    let d = daemon("subagent-list");
    let f = Fake::new(twin_t3);
    let r = thread_with(&d, &f, &m(json!({"thread": "pixel compare lyrics"}))).unwrap();
    assert_eq!(r["ambiguous"], true, "{r}");
    assert_eq!(f.calls("t3_thread_list").len(), 1);
}
