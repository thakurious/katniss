//! Jira, Slack and Gmail inside the daemon (A12): a thread looks every few seconds at which enabled integration is
//! due, reads only what the human picked, understands new items with the agent Settings names, announces important
//! mail, and keeps the pending actions. Writes to an outside service leave only through [`confirm`], which needs the
//! human's ↵ (a socket op or an Inbox button) and the integration's write switch.

use std::collections::HashMap;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use katniss_connect::gmail::{self, Gmail};
use katniss_connect::google;
use katniss_connect::jira::{Creds, Jira};
use katniss_connect::jira_sync::{self, Opts};
use katniss_connect::remote;
use katniss_connect::slack::{self, Slack};
use katniss_connect::slack_files::Files;
use katniss_connect::triage::{self, Ask, ClientModel};
use katniss_connect::Error as ConnectError;
use katniss_core::config::Config;
use katniss_core::integrations as integ;
use katniss_core::proto::Code;
use katniss_core::settings;
use rusqlite::{params, Connection};
use serde_json::{json, Map, Value};

use crate::ops::OpResult;
use crate::state::{now, Daemon};

/// A notice for mail that arrived in the last this many seconds; older important mail is marked announced quietly.
const FRESH_SECS: i64 = 2 * 3600;

fn due() -> &'static Mutex<HashMap<&'static str, i64>> {
    static D: OnceLock<Mutex<HashMap<&'static str, i64>>> = OnceLock::new();
    D.get_or_init(Mutex::default)
}

/// Runs an integration's next pass as soon as possible.
pub fn sync_now(which: &str) {
    let mut d = due().lock().unwrap_or_else(|e| e.into_inner());
    for k in ["jira", "slack", "gmail"] {
        if which == "all" || which == k {
            d.insert(k, 0);
        }
    }
}

fn internal(e: impl std::fmt::Display) -> (Code, String) {
    (Code::Internal, e.to_string())
}

fn bad(m: impl Into<String>) -> (Code, String) {
    (Code::BadRequest, m.into())
}

fn config(d: &Daemon) -> Config {
    settings::load(&d.paths).unwrap_or_else(|_| d.live_config())
}

fn open_db(d: &Daemon) -> Result<Connection, String> {
    katniss_core::db::open(&d.paths.db_file()).map_err(|e| e.to_string())
}

fn say(what: &str, e: &ConnectError) {
    // The errors of the connectors never carry a token; still, only the message is printed.
    eprintln!("katnissd: {what}: {e}");
}

pub fn spawn(d: Arc<Daemon>) {
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(5));
        tick(&d);
    });
}

fn ready(d: &Daemon) -> bool {
    let sys = d.sys();
    !sys.sleeping && sys.online != Some(false)
}

pub fn tick(d: &Daemon) {
    if !ready(d) {
        return;
    }
    let cfg = config(d);
    let t = now();
    let next = |key: &'static str, minutes: u32| -> bool {
        let mut m = due().lock().unwrap_or_else(|e| e.into_inner());
        let at = m.entry(key).or_insert(0);
        if t >= *at {
            *at = t + i64::from(minutes) * 60;
            true
        } else {
            false
        }
    };
    if cfg.jira.enabled && next("jira", cfg.jira.sync_minutes) {
        if let Err(e) = run_jira(d, &cfg) {
            say("Jira", &e);
        }
    }
    if cfg.slack.enabled && next("slack", cfg.slack.sync_minutes) {
        if let Err(e) = run_slack(d, &cfg) {
            say("Slack", &e);
        }
    }
    if cfg.gmail.enabled && next("gmail", cfg.gmail.sync_minutes) {
        if let Err(e) = run_gmail(d, &cfg) {
            say("Gmail", &e);
        }
    }
}

pub(crate) fn jira_client(d: &Daemon, cfg: &Config) -> Result<Jira, ConnectError> {
    Ok(Jira::new(&Creds::load(
        &d.paths.expand(&cfg.jira.credentials),
    )?))
}

fn run_jira(d: &Daemon, cfg: &Config) -> Result<(), ConnectError> {
    let conn = open_db(d).map_err(ConnectError::Other)?;
    let jira = jira_client(d, cfg)?;
    let rep = jira_sync::sync(
        &conn,
        &jira,
        &Opts {
            jql: &cfg.jira.jql,
            active_sprint_only: cfg.jira.active_sprint_only,
            worklog_days: cfg.jira.worklog_days,
            write_back: cfg.jira.write_back,
            clock: &d.clock,
        },
        now(),
    )?;
    if rep.todos_added + rep.worklogs_in + rep.proposed > 0 {
        eprintln!(
            "katnissd: Jira: {} issues, {} new todos, {} worklogs read, {} proposals",
            rep.issues, rep.todos_added, rep.worklogs_in, rep.proposed
        );
    }
    Ok(())
}

/// The model for triage: Settings' primary agent, the backup behind it.
pub(crate) fn with_model<T>(
    d: &Daemon,
    conn: &Connection,
    f: impl FnOnce(&ClientModel<'_>) -> T,
) -> Option<T> {
    let llm = d.llm();
    if !llm.enabled {
        return None;
    }
    let client = katniss_llm::Client::new(&llm, &d.paths);
    let stop = AtomicBool::new(false);
    let model = ClientModel {
        client: &client,
        conn,
        stop: &stop,
        now: now(),
    };
    Some(f(&model))
}

fn run_slack(d: &Daemon, cfg: &Config) -> Result<(), ConnectError> {
    let conn = open_db(d).map_err(ConnectError::Other)?;
    if integ::selected(&conn, "slack")
        .map_err(|e| ConnectError::Other(e.to_string()))?
        .is_empty()
    {
        return Ok(()); // nothing is read, and the server isn't even started, until a conversation is picked
    }
    let mut s = Slack::start(&cfg.slack.uv_bin, &d.paths.expand(&cfg.slack.server_dir))?;
    let rep = slack::sync_with(
        &conn,
        &mut s,
        Some(&Files::new(cfg, &d.paths)),
        cfg.slack.first_days,
        now(),
    )?;
    drop(s);
    if rep.new_messages > 0 {
        eprintln!(
            "katnissd: Slack: {} new messages in {} conversations",
            rep.new_messages, rep.conversations
        );
    }
    let today = d.clock.day_key(now());
    if let Some(Err(Ask::Failed(e))) =
        with_model(d, &conn, |m| triage::triage_slack(&conn, m, &today, now()))
    {
        eprintln!("katnissd: Slack triage: {e}");
    }
    Ok(())
}

pub fn gmail_client(d: &Daemon, cfg: &Config) -> Result<Gmail, ConnectError> {
    let client = google::load_client(&d.paths.expand(&cfg.gmail.client_file))?;
    let vault = google::default_vault(&d.paths.config_dir);
    let token = google::access_token(&client, vault.as_ref())?;
    Ok(Gmail::new(gmail::DEFAULT_API, &token))
}

fn run_gmail(d: &Daemon, cfg: &Config) -> Result<(), ConnectError> {
    let conn = open_db(d).map_err(ConnectError::Other)?;
    let t = now();
    let g = match gmail_client(d, cfg) {
        Ok(g) => g,
        Err(e) => {
            gmail::record_failure(&conn, &e, t)?;
            return Err(e);
        }
    };
    let rep = gmail::sync(&conn, &g, cfg.gmail.first_days, t)?;
    if rep.new_mail > 0 {
        eprintln!(
            "katnissd: Gmail: {} new mails ({} bulk)",
            rep.new_mail, rep.bulk
        );
    }
    let me = g.address().unwrap_or_default();
    let today = d.clock.day_key(t);
    if let Some(Err(Ask::Failed(e))) =
        with_model(d, &conn, |m| triage::triage_mail(&conn, m, &me, &today, t))
    {
        eprintln!("katnissd: Gmail triage: {e}");
    }
    announce(&conn, cfg.gmail.notify, t);
    Ok(())
}

/// A desktop notification for each fresh important mail (once), quietly settling the rest.
fn announce(conn: &Connection, notify: bool, now: i64) {
    let Ok(notices) = triage::due_notices(conn, now, FRESH_SECS) else {
        return;
    };
    for n in notices {
        if notify {
            let _ = std::process::Command::new("notify-send")
                .args([
                    "-a",
                    "Katniss",
                    "-i",
                    "mail-unread",
                    "-u",
                    "normal",
                    &n.title,
                    &n.body,
                ])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status();
        }
        let _ = triage::mark_notified(conn, &n.id, now);
    }
}

// ---- pending actions ------------------------------------------------------------------------------------------

/// The human pressed ↵ on a pending action: send it (or run it) and record how it went.
pub fn confirm(d: &Daemon, id: i64) -> OpResult {
    let conn = open_db(d).map_err(internal)?;
    let cfg = config(d);
    let claimed = integ::confirm(&conn, id).map_err(|e| bad(e.to_string()))?;
    let kind = claimed.action.kind.clone();
    let outcome: Result<Value, String> = match claimed.action.integration.as_str() {
        "jira" if kind == "close_todo" => jira_send_local(&conn, &claimed),
        "slack" | "jira" if kind == "remote_call" => {
            match remote::Remote::parse(&claimed.action.integration) {
                Some(r) if !remote::write_back(&cfg, r) => {
                    Err(format!("writing to {} is off in Settings", r.label()))
                }
                Some(r) => remote::send(&remote::launch(&cfg, &d.paths, r), &claimed),
                None => Err("unknown server".into()),
            }
        }
        "jira" if !cfg.jira.write_back => Err("Jira write-back is off in Settings".into()),
        "jira" => jira_client(d, &cfg)
            .map_err(|e| e.to_string())
            .and_then(|j| jira_sync::send(&conn, &j, &claimed, now())),
        "gmail" if !cfg.gmail.compose => {
            Err("composing is off in Settings (Gmail: compose and send)".into())
        }
        "gmail" => gmail_client(d, &cfg)
            .map_err(|e| e.to_string())
            .and_then(|g| gmail::send(&conn, &g, &claimed)),
        "social" => crate::social::send(&conn, &claimed),
        // A prompt sent to a thread (A18, watched) is the engine's; every other coding action is A19's.
        "t3" if claimed.action.kind == "send" => crate::t3::confirmed(d, &claimed),
        "t3" => crate::t3_ops::confirmed(d, &claimed),
        // Her own backups and changes (A31, D65): the person's yes starts the protocol, detached.
        "self" => crate::selfcare::confirmed(d, &claimed),
        // Her hands (A32, D66): the person's yes runs exactly the call that was previewed, classified again.
        "hands" => crate::hands::confirmed(d, &claimed),
        other => Err(format!("{other} has no write-back")),
    };
    let error = outcome.as_ref().err().cloned();
    // A worklog sent directly covers her local time entries for it: the sync never sends them again.
    if let (Ok(v), "remote_call") = (&outcome, kind.as_str()) {
        if claimed.action.payload["tool"] == "jira_add_worklog" {
            let _ = jira_sync::claim_entries(&conn, &claimed.action.payload["args"], v, now());
        }
    }
    integ::finish(&conn, claimed, outcome, now()).map_err(internal)?;
    let state = integ::get(&conn, id).map_err(internal)?;
    if error.is_none() {
        let _ = conn.execute(
            "UPDATE inbox SET state='done', resolved_at=?2 WHERE key=?1",
            params![format!("action:{id}"), now()],
        );
    }
    Ok(
        json!({"action": id, "state": state.state, "error": error, "result": state.payload.get("result")}),
    )
}

fn jira_send_local(conn: &Connection, c: &integ::Confirmed) -> Result<Value, String> {
    // Closing a todo is local: it needs no Jira at all.
    let todo = c.action.payload["todo"].as_i64().ok_or("no todo")?;
    katniss_core::todos::set_status(conn, todo, "done", now()).map_err(|e| e.to_string())?;
    Ok(json!({"todo": todo}))
}

pub fn discard(d: &Daemon, id: i64) -> OpResult {
    let conn = open_db(d).map_err(internal)?;
    integ::discard(&conn, id, now()).map_err(|e| bad(e.to_string()))?;
    if let Ok(a) = integ::get(&conn, id) {
        crate::social::discarded(&conn, &a);
    }
    let _ = conn.execute(
        "UPDATE inbox SET state='dismissed', resolved_at=?2 WHERE key=?1",
        params![format!("action:{id}"), now()],
    );
    Ok(json!({"action": id, "state": "discarded"}))
}

/// The Inbox buttons of a pending action. `None` when the item is not one.
pub fn try_resolve(d: &Daemon, item: i64, action: &str) -> Option<OpResult> {
    let key: Option<String> = {
        let conn = d.db();
        conn.query_row(
            "SELECT key FROM inbox WHERE id=?1 AND kind='pending_action' AND state='open'",
            [item],
            |r| r.get(0),
        )
        .ok()
    };
    let id: i64 = key?.strip_prefix("action:")?.parse().ok()?;
    let r = match action {
        "send" => confirm(d, id),
        "discard" => discard(d, id),
        _ => return Some(Err(bad("send or discard"))),
    };
    Some(r.map(|v| json!({"item": item, "state": if action == "send" && v["state"] == "sent" { "done" } else { "open" }, "said": v})))
}

// ---- ops for Katniss and the CLI -------------------------------------------------------------------------------

fn str_of<'a>(p: &'a Map<String, Value>, k: &str) -> Option<&'a str> {
    p.get(k)
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
}

pub fn pending_list(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let conn = d.db();
    let state = str_of(p, "state").unwrap_or("pending");
    let list = integ::list(&conn, state).map_err(internal)?;
    Ok(json!({"actions": list.iter().map(integ::Pending::to_json).collect::<Vec<_>>()}))
}

pub fn pending_confirm(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    confirm(
        d,
        p.get("action")
            .and_then(Value::as_i64)
            .ok_or_else(|| bad("\"action\" is required"))?,
    )
}

pub fn pending_discard(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    discard(
        d,
        p.get("action")
            .and_then(Value::as_i64)
            .ok_or_else(|| bad("\"action\" is required"))?,
    )
}

/// `remote_tools {server}` (D42): every tool of the human's `slack-mcp` or `jira-mcp`, with its class.
pub fn remote_tools(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    remote::op_tools(&config(d), &d.paths, p).map_err(bad)
}

/// `remote_read {server, tool, args}`: a read tool of either server, run live.
pub fn remote_read(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    remote::op_read(&config(d), &d.paths, p).map_err(bad)
}

/// `remote_propose {server, tool, args, created_by?, dry_run?}`: any write of either server, as a preview that waits
/// for the person's ↵ (sent by [`confirm`]).
pub fn remote_propose(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let conn = d.db();
    let t = now();
    remote::op_propose(&config(d), Some(&conn), p, &d.clock.day_key(t), t).map_err(bad)
}

/// `mail_compose {to, cc?, subject, body, reply_to?, mode?: "send"|"draft"}`: a preview that waits for ↵. Also what
/// an agent's MCP tool will call (with `created_by` of the agent): it can ask, never send.
pub fn mail_compose(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let cfg = config(d);
    if !cfg.gmail.compose {
        return Err(bad(
            "composing is off: switch on \"Gmail: compose and send from Katniss\" in Settings",
        ));
    }
    let draft = gmail::Draft {
        to: str_of(p, "to").unwrap_or_default().into(),
        cc: str_of(p, "cc").unwrap_or_default().into(),
        subject: str_of(p, "subject").unwrap_or_default().into(),
        body: p
            .get("body")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .into(),
        reply_to: str_of(p, "reply_to").map(String::from),
        mode: str_of(p, "mode").unwrap_or("send").into(),
    };
    let by = str_of(p, "created_by").unwrap_or("katniss-panel");
    let conn = d.db();
    let id = gmail::propose_mail(&conn, &draft, by, now()).map_err(|e| bad(e.to_string()))?;
    let a = integ::get(&conn, id).map_err(internal)?;
    Ok(json!({"action": id, "preview": a.preview, "title": a.title}))
}

/// `mail_list {limit?}`: recent mail from people (to reply to), newest first, with the people to suggest.
pub fn mail_list(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let conn = d.db();
    let limit = p
        .get("limit")
        .and_then(Value::as_i64)
        .unwrap_or(30)
        .clamp(1, 100);
    let mut s = conn
        .prepare(
            "SELECT id, thread_id, ts, COALESCE(from_name,''), COALESCE(from_addr,''), COALESCE(subject,''),
                    COALESCE(verdict,''), COALESCE(url,'') FROM gmail_messages
             WHERE bulk=0 AND sent=0 ORDER BY ts DESC LIMIT ?1",
        )
        .map_err(internal)?;
    let mails: Vec<Value> = s
        .query_map([limit], |r| {
            Ok(json!({"id": r.get::<_, String>(0)?, "thread": r.get::<_, String>(1)?, "ts": r.get::<_, i64>(2)?,
                      "from_name": r.get::<_, String>(3)?, "from": r.get::<_, String>(4)?, "subject": r.get::<_, String>(5)?,
                      "verdict": r.get::<_, String>(6)?, "url": r.get::<_, String>(7)?}))
        })
        .map_err(internal)?
        .filter_map(Result::ok)
        .collect();
    let people = gmail::known_people(&conn, 40).map_err(|e| internal(e.to_string()))?;
    Ok(
        json!({"mails": mails, "people": people.iter().map(|(a, n)| json!({"address": a, "name": n})).collect::<Vec<_>>()}),
    )
}

/// `jira_issue_edit {key, <field>: value, …}` (summary, description, priority, labels, story_points, original_estimate,
/// remaining_estimate, due): a before/after preview that waits for ↵. Edits to the same issue merge. `due` also takes date words.
pub fn jira_issue_edit(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let cfg = config(d);
    if !cfg.jira.write_back {
        return Err(bad("Jira write-back is off in Settings (Jira: offer to send worklogs, transitions and comments)"));
    }
    let key = str_of(p, "key").ok_or_else(|| bad("\"key\" is required"))?;
    let mut fields = Map::new();
    for f in katniss_connect::jira_edit::EDITABLE {
        if let Some(v) = p.get(*f) {
            let v = match (*f, v.as_str()) {
                ("due", Some(w)) if !w.trim().is_empty() => {
                    let today = d.clock.day_of(now());
                    json!(katniss_core::dates::parse_phrase(w, today)
                        .map(|x| x.format("%Y-%m-%d").to_string())
                        .unwrap_or_else(|| w.to_string()))
                }
                _ => v.clone(),
            };
            fields.insert((*f).to_string(), v);
        }
    }
    if fields.is_empty() {
        return Err(bad(format!(
            "name what to change: {}",
            katniss_connect::jira_edit::EDITABLE.join(", ")
        )));
    }
    let by = str_of(p, "created_by").unwrap_or("katniss-panel");
    let conn = d.db();
    match katniss_connect::jira_edit::propose_update(&conn, key, &fields, by, now())
        .map_err(|e| bad(e.to_string()))?
    {
        Some(id) => {
            let a = integ::get(&conn, id).map_err(internal)?;
            Ok(json!({"action": id, "preview": a.preview, "title": a.title}))
        }
        None => Ok(json!({"action": null, "note": "nothing is waiting for this issue any more"})),
    }
}

/// `jira_move {key, to}`: move an issue to a status (by the name Jira shows): a preview that waits for ↵.
pub fn jira_move(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let cfg = config(d);
    if !cfg.jira.write_back {
        return Err(bad("Jira write-back is off in Settings"));
    }
    let (Some(key), Some(to)) = (str_of(p, "key"), str_of(p, "to")) else {
        return Err(bad("\"key\" and \"to\" (a status name) are required"));
    };
    let conn = d.db();
    let id = katniss_connect::jira_edit::propose_transition(
        &conn,
        key,
        to,
        str_of(p, "created_by").unwrap_or("katniss-panel"),
        now(),
    )
    .map_err(|e| bad(e.to_string()))?;
    let a = integ::get(&conn, id).map_err(internal)?;
    Ok(json!({"action": id, "preview": a.preview, "title": a.title}))
}

/// `jira_options {key?}`: what Jira offers for editing: the statuses the issue can move to from where it is (live, one
/// read) and the priority names.
pub fn jira_options(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let cfg = config(d);
    let jira = jira_client(d, &cfg).map_err(|e| bad(e.to_string()))?;
    let mut out = json!({"priorities": jira.priorities().unwrap_or_default()});
    if let Some(key) = str_of(p, "key") {
        let ts = jira
            .transitions(&key.to_uppercase())
            .map_err(|e| bad(e.to_string()))?;
        out["transitions"] = json!(ts
            .iter()
            .map(|t| json!({"name": t.to_name, "via": t.name, "category": t.to_category}))
            .collect::<Vec<_>>());
    }
    Ok(out)
}

/// `jira_comment {key, text}`: a preview that waits for ↵.
pub fn jira_comment(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let cfg = config(d);
    if !cfg.jira.write_back {
        return Err(bad("Jira write-back is off in Settings"));
    }
    let conn = d.db();
    let by = str_of(p, "created_by").unwrap_or("katniss-panel");
    let id = jira_sync::propose_comment(
        &conn,
        str_of(p, "key").unwrap_or_default(),
        p.get("text").and_then(Value::as_str).unwrap_or_default(),
        by,
        now(),
    )
    .map_err(|e| bad(e.to_string()))?;
    Ok(json!({"action": id}))
}

fn integration_state(
    conn: &Connection,
    cfg: &Config,
    which: &str,
) -> Result<Value, (Code, String)> {
    let (ok_at, error) = integ::health(conn, which).map_err(internal)?;
    let selected = integ::selected(conn, which).map_err(internal)?;
    let (enabled, write) = match which {
        "jira" => (cfg.jira.enabled, cfg.jira.write_back),
        "slack" => (cfg.slack.enabled, cfg.slack.write_back),
        _ => (cfg.gmail.enabled, cfg.gmail.compose),
    };
    let pending: i64 = conn
        .query_row(
            "SELECT count(*) FROM pending_actions WHERE state='pending' AND integration=?1",
            [which],
            |r| r.get(0),
        )
        .map_err(internal)?;
    let waiting = match which {
        "gmail" => triage::mail_waiting(conn).unwrap_or(0),
        "slack" => triage::slack_waiting(conn).unwrap_or(0),
        _ => 0,
    };
    Ok(json!({
        "integration": which, "enabled": enabled, "write": write, "last_ok": ok_at, "error": error,
        "selected": selected.iter().map(|s| json!({"kind": s.kind, "ref": s.reference, "label": s.label})).collect::<Vec<_>>(),
        "pending": pending, "waiting_for_model": waiting,
    }))
}

/// `integrations_status {}`: one card per integration for Settings.
pub fn status(d: &Daemon) -> OpResult {
    let cfg = config(d);
    let conn = d.db();
    let mut cards = Vec::new();
    for which in ["jira", "slack", "gmail"] {
        let mut card = integration_state(&conn, &cfg, which)?;
        match which {
            "jira" => {
                let creds = d.paths.expand(&cfg.jira.credentials);
                card["setup"] = json!({"credentials": creds.exists(), "jql": cfg.jira.jql});
            }
            "slack" => {
                card["setup"] = json!({"server": d.paths.expand(&cfg.slack.server_dir).exists()});
            }
            _ => {
                let client_file = d.paths.expand(&cfg.gmail.client_file);
                let signed_in = google::default_vault(&d.paths.config_dir).load().is_some();
                card["setup"] =
                    json!({"client_file": client_file.exists(), "signed_in": signed_in});
            }
        }
        cards.push(card);
    }
    Ok(json!({"integrations": cards, "pending": integ::pending_count(&conn).map_err(internal)?}))
}

/// `integration_options {integration}`: what the human can pick from (Slack conversations, Gmail labels).
pub fn options(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let cfg = config(d);
    match str_of(p, "integration") {
        Some("slack") => {
            let mut s = Slack::start(&cfg.slack.uv_bin, &d.paths.expand(&cfg.slack.server_dir))
                .map_err(|e| bad(e.to_string()))?;
            let convs = s.conversations().map_err(|e| bad(e.to_string()))?;
            Ok(json!({"options": convs.iter().map(|c| json!({
                "kind": if c.kind == "im" { "person" } else { "channel" },
                "ref": if c.kind == "im" { c.user.clone().unwrap_or_default() } else { c.id.clone() },
                "label": katniss_connect::digest::conversation_label(&c.kind, &c.title),
                "conversation": c.kind})).collect::<Vec<_>>()}))
        }
        Some("gmail") => {
            let g = gmail_client(d, &cfg).map_err(|e| bad(e.to_string()))?;
            let labels = g.labels().map_err(|e| bad(e.to_string()))?;
            Ok(
                json!({"options": labels.iter().map(|l| json!({"kind": "label", "ref": l.id, "label": l.name})).collect::<Vec<_>>()}),
            )
        }
        other => Err(bad(format!("{other:?} has nothing to pick from"))),
    }
}

/// `integration_select {integration, kind, ref, label?, on?}`: what may be read. Nothing is read before this. With
/// `items: [{kind, ref, label?, on?, extra?}]` instead of `kind` and `ref`, many at once: one call, one preview, one sync
/// (D76: "follow every DM" took 25 calls and 25 previews, 53 s).
pub fn select(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let Some(which) = str_of(p, "integration") else {
        return Err(bad("\"integration\" is required"));
    };
    if !["slack", "gmail"].contains(&which) {
        return Err(bad(
            "only Slack and Gmail have a selection (Jira uses its JQL)",
        ));
    }
    let one;
    let items: &[Value] = match p.get("items") {
        Some(Value::Array(a)) => {
            if a.is_empty() || a.len() > 200 {
                return Err(bad("\"items\" holds 1 to 200 entries"));
            }
            a
        }
        Some(_) => return Err(bad("\"items\" is a list of {kind, ref, label?, on?}")),
        None => {
            one = [Value::Object(p.clone())];
            &one
        }
    };
    let mut wanted = Vec::with_capacity(items.len());
    for (i, it) in items.iter().enumerate() {
        let Some(o) = it.as_object() else {
            return Err(bad(format!("items[{i}] is not an object")));
        };
        let (Some(kind), Some(reference)) = (str_of(o, "kind"), str_of(o, "ref")) else {
            return Err(bad(if p.contains_key("items") {
                format!("items[{i}]: \"kind\" and \"ref\" are required")
            } else {
                "\"integration\", \"kind\" and \"ref\" are required".to_string()
            }));
        };
        wanted.push((
            kind,
            reference,
            str_of(o, "label").unwrap_or(reference),
            str_of(o, "extra"),
            o.get("on").and_then(Value::as_bool).unwrap_or(true),
        ));
    }
    let conn = d.db();
    let mut turned_on = false;
    for (kind, reference, label, extra, on) in wanted {
        if on {
            integ::select(&conn, which, kind, reference, label, extra, now())
                .map_err(|e| bad(e.to_string()))?;
            turned_on = true;
        } else {
            integ::unselect(&conn, which, kind, reference).map_err(internal)?;
        }
    }
    drop(conn);
    if turned_on {
        sync_now(which);
    }
    let cfg = config(d);
    let conn = d.db();
    integration_state(&conn, &cfg, which)
}

/// `integration_purge {integration}`: removes what was read from the service (todos made from it stay).
pub fn purge(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let which = str_of(p, "integration").ok_or_else(|| bad("\"integration\" is required"))?;
    let tables: &[&str] = match which {
        "jira" => &["jira_issues"],
        "slack" => &["slack_messages"],
        "gmail" => &["gmail_messages"],
        other => return Err(bad(format!("unknown integration {other:?}"))),
    };
    let conn = d.db();
    let mut removed = 0;
    for t in tables {
        removed += conn
            .execute(&format!("DELETE FROM {t}"), [])
            .map_err(internal)?;
    }
    conn.execute("DELETE FROM sync_marks WHERE integration=?1", [which])
        .map_err(internal)?;
    conn.execute("DELETE FROM selections WHERE integration=?1", [which])
        .map_err(internal)?;
    conn.execute(
        "DELETE FROM digests WHERE kind=?1",
        [if which == "gmail" { "email" } else { which }],
    )
    .map_err(internal)?;
    Ok(json!({"integration": which, "removed": removed}))
}

/// `gmail_connect {compose?}`: opens the browser for the sign-in on a background thread. The Settings card shows
/// "signed in" when it is done.
pub fn gmail_connect(d: &Arc<Daemon>, p: &Map<String, Value>) -> OpResult {
    let cfg = config(d);
    let client = google::load_client(&d.paths.expand(&cfg.gmail.client_file))
        .map_err(|e| bad(e.to_string()))?;
    let compose = p.get("compose").and_then(Value::as_bool).unwrap_or(false);
    let dir = d.paths.config_dir.clone();
    std::thread::spawn(move || {
        let vault = google::default_vault(&dir);
        let scopes: Vec<&str> = if compose {
            vec![google::READONLY, google::COMPOSE]
        } else {
            vec![google::READONLY]
        };
        let open = |url: &str| {
            let _ = std::process::Command::new("xdg-open")
                .arg(url)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn();
        };
        match google::login(
            &client,
            vault.as_ref(),
            &scopes,
            &open,
            Duration::from_secs(300),
        ) {
            Ok(_) => eprintln!("katnissd: Gmail: signed in"),
            Err(e) => eprintln!("katnissd: Gmail sign-in failed: {e}"),
        }
        sync_now("gmail");
    });
    Ok(json!({"started": true, "compose": compose}))
}

/// The day's Slack and Email paragraphs for today (once the evening has come) and the last week: one call per day and
/// source, none when the rows are unchanged (A12.3b). Runs just before the Daybook is drafted, so it is in it.
pub fn digests(d: &Daemon, conn: &Connection, t: i64) {
    use chrono::TimeZone;
    use chrono::Timelike;
    let cfg = config(d);
    if !cfg.slack.enabled && !cfg.gmail.enabled {
        return;
    }
    let today = d.clock.day_of(t);
    let evening = d
        .clock
        .tz
        .timestamp_opt(t, 0)
        .single()
        .is_some_and(|x| x.hour() >= 18);
    for back in 0..=7 {
        if back == 0 && !evening {
            continue;
        }
        let day = today - chrono::Duration::days(back);
        let key = day.format("%Y-%m-%d").to_string();
        let (start, end) = d.clock.bounds(day);
        let r = with_model(d, conn, |m| {
            if cfg.gmail.enabled {
                katniss_connect::digest::email(conn, m, &key, start, end, t)?;
            }
            if cfg.slack.enabled {
                katniss_connect::digest::slack(conn, m, &key, start, end, t)?;
            }
            Ok::<(), Ask>(())
        });
        match r {
            Some(Err(Ask::Wait(_))) | None => return, // no agent now: the Daybook is written without sentences
            Some(Err(Ask::Failed(e))) => eprintln!("katnissd: digest of {key}: {e}"),
            Some(Ok(())) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveTime;
    use katniss_connect::fake::Server;
    use katniss_core::paths::Paths;

    fn daemon(name: &str, config_toml: &str) -> Daemon {
        let root =
            std::env::temp_dir().join(format!("katnissd-conn-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let paths = Paths::under(&root);
        std::fs::create_dir_all(&paths.config_dir).unwrap();
        std::fs::create_dir_all(&paths.data_dir).unwrap();
        std::fs::write(paths.config_file(), config_toml).unwrap();
        // A file, not memory: confirming opens its own connection, as the daemon does.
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

    fn obj(v: Value) -> Map<String, Value> {
        v.as_object().unwrap().clone()
    }

    #[test]
    fn composing_is_refused_while_off_and_an_agent_can_only_ask() {
        let d = daemon("compose-off", "");
        let p = obj(
            json!({"to": "a@b.com", "subject": "Hi", "body": "yo", "created_by": "agent:claude"}),
        );
        assert!(mail_compose(&d, &p)
            .unwrap_err()
            .1
            .contains("composing is off"));
        let d = daemon("compose-on", "[gmail]\ncompose = true\n");
        let r = mail_compose(&d, &p).unwrap();
        let id = r["action"].as_i64().unwrap();
        assert!(r["preview"].as_str().unwrap().contains("yo"));
        // Nothing was sent: the action waits, created by the agent, mirrored in the Inbox.
        let a = integ::get(&d.db(), id).unwrap();
        assert_eq!(
            (a.state.as_str(), a.created_by.as_str()),
            ("pending", "agent:claude")
        );
        let inbox: String = d
            .db()
            .query_row(
                "SELECT actions FROM inbox WHERE key=?1",
                [format!("action:{id}")],
                |r| r.get(0),
            )
            .unwrap();
        assert!(inbox.contains("send") && inbox.contains("discard"));
        // Without the Google client file there is nothing to send with: it stays pending with the reason.
        let out = confirm(&d, id).unwrap();
        assert_eq!(out["state"], "pending");
        assert!(
            out["error"]
                .as_str()
                .unwrap()
                .contains("Google client file"),
            "{out}"
        );
        discard(&d, id).unwrap();
        assert_eq!(integ::get(&d.db(), id).unwrap().state, "discarded");
    }

    #[test]
    fn a_jira_worklog_goes_out_only_through_confirm_and_only_with_write_back_on() {
        let fake = Server::start(|m, p, _| match (m, p.split('?').next().unwrap()) {
            ("POST", p) if p.ends_with("/worklog") => (201, json!({"id": "w1"}).to_string()),
            _ => (404, "{}".into()),
        });
        let root =
            std::env::temp_dir().join(format!("katnissd-conn-jira-creds-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let creds = root.join("credentials.json");
        std::fs::write(
            &creds,
            json!({"host": fake.base, "email": "me@x.com", "api_token": "TOK"}).to_string(),
        )
        .unwrap();
        let cfg = format!(
            "[jira]\nenabled = true\nwrite_back = false\ncredentials = \"{}\"\n",
            creds.display()
        );
        let d = daemon("jira", &cfg);
        let conn = d.db();
        conn.execute("INSERT INTO todos(id, text, status, jira, created_at, updated_at) VALUES(1,'AD-1 x','open','AD-1',1,1)", []).unwrap();
        conn.execute("INSERT INTO time_entries(id, todo_id, day, seconds, source, created_at, updated_at) VALUES(5,1,'2026-11-25',3600,'manual',1,1)", []).unwrap();
        let (id, _) = integ::propose(
            &conn,
            &integ::NewPending {
                integration: "jira", kind: "worklog", title: "Log 1 h", preview: "p",
                payload: json!({"day": "2026-11-25", "items": [{"entry": 5, "key": "AD-1", "seconds": 3600, "started": "2026-11-25T09:00:00.000+0530", "comment": ""}]}),
                created_by: "katniss", todo_id: None, dedupe: None,
            },
            1,
        )
        .unwrap();
        drop(conn);
        let off = confirm(&d, id).unwrap();
        assert_eq!(off["state"], "pending");
        assert!(off["error"].as_str().unwrap().contains("write-back is off"));
        assert_eq!(
            fake.count("POST"),
            0,
            "nothing sent while the switch is off"
        );

        std::fs::write(
            d.paths.config_file(),
            cfg.replace("write_back = false", "write_back = true"),
        )
        .unwrap();
        let sent = confirm(&d, id).unwrap();
        assert_eq!(sent["state"], "sent", "{sent}");
        assert_eq!(fake.count("POST"), 1);
        assert!(confirm(&d, id).is_err(), "↵ twice sends once");
        let ext: String = d
            .db()
            .query_row("SELECT external_id FROM time_entries WHERE id=5", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(ext, "w1");
    }

    #[test]
    fn picking_and_purging_and_the_inbox_button_for_a_pending_action() {
        let d = daemon("select", "");
        let r = select(
            &d,
            &obj(
                json!({"integration": "gmail", "kind": "label", "ref": "INBOX", "label": "Inbox"}),
            ),
        )
        .unwrap();
        assert_eq!(r["selected"][0]["ref"], "INBOX");
        assert!(select(
            &d,
            &obj(json!({"integration": "jira", "kind": "x", "ref": "y"}))
        )
        .is_err());
        // A close_todo needs no outside service: pressing send in the Inbox runs it.
        d.db().execute("INSERT INTO todos(id, text, status, created_at, updated_at) VALUES(1,'t','open',1,1)", []).unwrap();
        let (id, _) = integ::propose(
            &d.db(),
            &integ::NewPending {
                integration: "jira",
                kind: "close_todo",
                title: "close",
                preview: "p",
                payload: json!({"todo": 1}),
                created_by: "katniss",
                todo_id: Some(1),
                dedupe: None,
            },
            1,
        )
        .unwrap();
        let a = integ::get(&d.db(), id).unwrap();
        integ::mirror_to_inbox(&d.db(), &a, 1).unwrap();
        let item: i64 = d
            .db()
            .query_row(
                "SELECT id FROM inbox WHERE key=?1",
                [format!("action:{id}")],
                |r| r.get(0),
            )
            .unwrap();
        let r = try_resolve(&d, item, "send").unwrap().unwrap();
        assert_eq!(r["state"], "done");
        let status: String = d
            .db()
            .query_row("SELECT status FROM todos WHERE id=1", [], |r| r.get(0))
            .unwrap();
        assert_eq!(status, "done");
        assert!(try_resolve(&d, 99_999, "send").is_none());
        let p = purge(&d, &obj(json!({"integration": "gmail"}))).unwrap();
        assert_eq!(p["integration"], "gmail");
        assert!(integ::selected(&d.db(), "gmail").unwrap().is_empty());
    }

    #[test]
    fn a_jira_or_slack_write_through_the_daemon_is_sent_only_on_the_yes_and_once() {
        let fake = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../katniss-connect/tests/fixtures/fake_remote_mcp.py"
        );
        let root = std::env::temp_dir().join(format!("katnissd-remote-srv-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let d = daemon(
            "remote",
            &format!(
                "[jira]\nenabled = true\nwrite_back = true\nuv_bin = \"{fake}\"\nmcp_dir = \"{dir}\"\n\
                 [slack]\nenabled = true\nwrite_back = false\nuv_bin = \"{fake}\"\nserver_dir = \"{dir}\"\n",
                dir = root.display()
            ),
        );
        let calls = || std::fs::read_to_string(root.join("calls.log")).unwrap_or_default();
        let tools = remote_tools(&d, &obj(json!({"server": "jira"}))).unwrap();
        assert_eq!(tools["tools"].as_array().unwrap().len(), 37);
        let r = remote_propose(
            &d,
            &obj(json!({"server": "jira", "tool": "jira_transition", "args": {"issue_key": "AD-7", "transition": "In Review"}})),
        )
        .unwrap();
        assert_eq!(r["title"], "Move AD-7 to In Review");
        assert_eq!(calls(), "", "nothing before the yes");
        let id = r["action"].as_i64().unwrap();
        let sent = confirm(&d, id).unwrap();
        assert_eq!(sent["state"], "sent", "{sent}");
        assert!(confirm(&d, id).is_err(), "a second yes sends nothing");
        assert_eq!(calls().lines().count(), 1);
        assert!(calls().starts_with("jira_transition "));
        // Slack's write switch is off: not even a proposal.
        let e = remote_propose(
            &d,
            &obj(
                json!({"server": "slack", "tool": "slack_dm", "args": {"user": "a", "text": "b"}}),
            ),
        )
        .unwrap_err();
        assert!(e.1.contains("Slack: offer to post"), "{}", e.1);
    }
    #[test]
    fn many_follows_are_one_call_and_a_bad_entry_changes_nothing() {
        let d = daemon("select-many", "");
        let all = |d: &Daemon| {
            integ::selected(&d.db(), "slack")
                .unwrap()
                .into_iter()
                .map(|s| s.reference)
                .collect::<Vec<_>>()
        };
        select(
            &d,
            &obj(json!({"integration": "slack", "items": [
                {"kind": "dm", "ref": "U1", "label": "Anna"},
                {"kind": "dm", "ref": "U2"},
                {"kind": "channel", "ref": "C9", "on": false}]})),
        )
        .unwrap();
        assert_eq!(all(&d), ["U1", "U2"], "two followed, the third was not on");
        // The same again changes nothing (V7), and one entry may switch another off.
        select(
            &d,
            &obj(json!({"integration": "slack", "items": [
                {"kind": "dm", "ref": "U1"}, {"kind": "dm", "ref": "U2", "on": false}]})),
        )
        .unwrap();
        assert_eq!(all(&d), ["U1"]);
        // A bad entry is refused before anything is changed.
        let e = select(
            &d,
            &obj(json!({"integration": "slack", "items": [{"kind": "dm", "ref": "U5"}, {"kind": "dm"}]})),
        )
        .unwrap_err();
        assert!(e.1.contains("items[1]"), "{}", e.1);
        assert_eq!(all(&d), ["U1"]);
        // One by one still works.
        select(
            &d,
            &obj(json!({"integration": "slack", "kind": "dm", "ref": "U3"})),
        )
        .unwrap();
        assert_eq!(all(&d), ["U1", "U3"]);
    }
}
