//! What she has learned about how the person works, as one op (D73, `docs/LEARNING.md` §5): `learn {action, …}`.
//! The rules and the storage are `katniss_core::learn`; this is the socket's face of it: typed arguments, a `said`
//! sentence, an undo for each change, and the block a turn carries. The model reports a correction with `note` (it
//! understands, the host keeps the ledger: D56); the host refuses it unless the turn being answered is the person's.

use katniss_core::learn::{self, Error, Lesson};
use katniss_core::proto::Code;
use katniss_core::skills;
use rusqlite::Connection;
use serde_json::{json, Map, Value};

use crate::state::{now, Daemon};

fn code(e: Error) -> (Code, String) {
    let c = match &e {
        Error::Invalid(_) => Code::BadRequest,
        Error::NotFound(_) => Code::NotFound,
        Error::Db(_) => Code::Io,
    };
    (c, e.to_string())
}

fn text<'a>(p: &'a Map<String, Value>, k: &str) -> Option<&'a str> {
    p.get(k)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// A lesson named by its number or by words (`lesson`, also accepted as `id`).
fn named(conn: &Connection, p: &Map<String, Value>) -> Result<Lesson, (Code, String)> {
    let q = match p.get("lesson").or_else(|| p.get("id")) {
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::String(s)) if !s.trim().is_empty() => s.trim().to_string(),
        _ => {
            return Err((
                Code::BadRequest,
                "\"lesson\" is required (its number or its words)".into(),
            ))
        }
    };
    learn::find(conn, &q).map_err(code)
}

fn undo(params: Value, label: &str) -> Value {
    json!({"op": "learn", "params": params, "label": label})
}

fn said_count(n: usize, one: &str, many: &str, none: &str) -> String {
    match n {
        0 => none.to_string(),
        1 => one.to_string(),
        n => format!("{} {many}", super::tasks::number_word(n)),
    }
}

// ---- on the turn ---------------------------------------------------------------------------------------------------

/// What a turn carries from what she learned: the lessons that bear on the request, and their numbers (kept on the turn,
/// so `why` and a later correction find them). Empty when nothing bears on it.
pub struct Picked {
    pub text: String,
    pub ids: Vec<i64>,
}

pub fn pick(d: &Daemon, heard: &str) -> Picked {
    if heard.trim().is_empty() {
        return Picked {
            text: String::new(),
            ids: Vec::new(),
        };
    }
    let lessons = learn::relevant(&d.db(), heard, learn::CARRY_LINES).unwrap_or_default();
    Picked {
        text: learn::render(&lessons),
        ids: lessons.iter().map(|l| l.id).collect(),
    }
}

/// Which lessons rode on the turn whose row is `row` (called when the turn is saved; safe to repeat).
pub fn uses(conn: &Connection, row: i64, ids: &[i64]) {
    let lessons: Vec<Lesson> = ids
        .iter()
        .filter_map(|i| learn::get(conn, *i).ok())
        .collect();
    let _ = learn::record_uses(conn, row, &lessons, now());
}

// ---- the op --------------------------------------------------------------------------------------------------------

/// `person`: the turn being answered is the person's own request (not news, an outcome or a routine's report).
pub fn op(d: &Daemon, p: &Map<String, Value>, person: bool) -> crate::ops::OpResult {
    let action = text(p, "action")
        .ok_or_else(|| (Code::BadRequest, "\"action\" is required".to_string()))?;
    let t = now();
    match action {
        "list" => {
            let conn = d.db();
            let state = text(p, "state").unwrap_or("live");
            let mut all = learn::list(&conn, if state == "live" { "all" } else { state }, text(p, "query")).map_err(code)?;
            if state == "live" {
                all.retain(|l| l.state != "retired");
            }
            let candidates = all.iter().filter(|l| l.state == "candidate").count();
            let told = told(&conn, text(p, "query"));
            let n = all.len();
            let said = match (n, told.len()) {
                (0, 0) => "I haven't learned anything yet.".to_string(),
                (n, m) => {
                    let mut s = said_count(n, "One lesson.", "lessons.", "No lessons yet");
                    if candidates > 0 {
                        s.push_str(&format!(
                            " {} waiting for your yes.",
                            super::tasks::number_word(candidates)
                        ));
                    }
                    if m > 0 {
                        s.push_str(&format!(" And {} you told me.", super::tasks::number_word(m)));
                    }
                    s
                }
            };
            Ok(json!({"lessons": all.iter().map(Lesson::to_json).collect::<Vec<_>>(), "told": told,
                      "count": n, "candidates": candidates, "said": said}))
        }
        "show" => {
            let conn = d.db();
            let l = named(&conn, p)?;
            let events = learn::events_by_ids(&conn, &l.evidence).map_err(code)?;
            Ok(json!({"lesson": l.to_json(), "events": events,
                      "said": format!("{} It rests on {}.", l.text,
                          said_count(events.len(), "one thing you did", "things you did", "what you told me"))}))
        }
        "why" => {
            let conn = d.db();
            let turns = match p.get("turn").and_then(Value::as_i64) {
                Some(turn) => vec![(turn, learn::why(&conn, turn).map_err(code)?)],
                None => learn::recent_uses(&conn, 3).map_err(code)?,
            };
            let rows: Vec<Value> = turns
                .iter()
                .map(|(turn, ls)| {
                    let heard: Option<String> = conn
                        .query_row("SELECT heard FROM assistant_turns WHERE id=?1", [turn], |r| r.get(0))
                        .ok();
                    json!({"turn": turn, "heard": heard, "lessons": ls.iter().map(Lesson::to_json).collect::<Vec<_>>()})
                })
                .collect();
            let said = match turns.iter().find(|(_, l)| !l.is_empty()) {
                Some((_, l)) => format!("I went by: {}", l.iter().map(|x| x.text.as_str()).collect::<Vec<_>>().join(" ")),
                None => "Nothing I'd learned came into it.".to_string(),
            };
            Ok(json!({"turns": rows, "lessons": turns.first().map(|t| t.1.iter().map(Lesson::to_json).collect::<Vec<_>>()).unwrap_or_default(),
                      "said": said}))
        }
        "teach" => {
            let conn = d.db();
            let body = text(p, "text").ok_or_else(|| (Code::BadRequest, "\"text\" is required".to_string()))?;
            let kind = text(p, "kind").unwrap_or("default");
            let (l, new) = learn::teach(&conn, kind, body, text(p, "scope").unwrap_or("global"), t).map_err(code)?;
            let mut v = json!({"lesson": l.to_json(), "created": new,
                               "said": if new { "Noted.".to_string() } else { "I already have it that way.".to_string() }});
            if new {
                v["undo"] = undo(json!({"action": "forget", "lesson": l.id}), "that lesson forgotten");
            }
            Ok(v)
        }
        "edit" => {
            let conn = d.db();
            let l = named(&conn, p)?;
            let body = text(p, "text").ok_or_else(|| (Code::BadRequest, "\"text\" is required".to_string()))?;
            let e = learn::edit(&conn, l.id, body, t).map_err(code)?;
            let changed = e.text != l.text;
            let mut v = json!({"lesson": e.to_json(), "changed": changed,
                               "said": if changed { "Changed." } else { "It already says that." }});
            if changed {
                v["undo"] = undo(json!({"action": "edit", "lesson": l.id, "text": l.text}), "the lesson as it was");
            }
            Ok(v)
        }
        "keep" => {
            let conn = d.db();
            let l = named(&conn, p)?;
            let was_candidate = l.state == "candidate";
            let k = learn::keep(&conn, l.id, t).map_err(code)?;
            let mut v = json!({"lesson": k.to_json(), "said": "Kept."});
            if k.kind == "workflow" {
                let (name, desc, steps) = (
                    k.payload["name"].as_str().unwrap_or(""),
                    k.payload["description"].as_str().unwrap_or(""),
                    k.payload["steps"].as_str().unwrap_or(""),
                );
                let saved = skills::save(&skills::dir(&d.paths), name, desc, steps, t)
                    .map_err(|e| (Code::BadRequest, e.to_string()))?;
                v["skill"] = json!(saved.skill.name);
                v["said"] = json!(format!("Kept. I now have a skill called {}.", saved.skill.name.replace('-', " ")));
                if saved.created {
                    v["undo"] = json!({"op": "skill_remove", "params": {"name": saved.skill.name},
                                       "label": "the skill taken away"});
                }
            } else if was_candidate {
                v["undo"] = undo(json!({"action": "forget", "lesson": l.id}), "that lesson forgotten");
            }
            Ok(v)
        }
        "forget" => {
            let conn = d.db();
            let l = named(&conn, p)?;
            let r = learn::retire(&conn, l.id, "the person forgot it", t).map_err(code)?;
            let mut v = json!({"lesson": r.to_json(), "said": "Forgotten."});
            if l.state != "retired" {
                v["undo"] = undo(json!({"action": "restore", "lesson": l.id}), "the lesson back");
            }
            Ok(v)
        }
        "restore" => {
            let conn = d.db();
            let l = named(&conn, p)?;
            let r = learn::restore(&conn, l.id, t).map_err(code)?;
            let mut v = json!({"lesson": r.to_json(), "said": "Back."});
            if l.state == "retired" {
                v["undo"] = undo(json!({"action": "forget", "lesson": l.id}), "that lesson forgotten");
            }
            Ok(v)
        }
        "pause" => {
            let conn = d.db();
            let scope = text(p, "scope").unwrap_or("all");
            let was = learn::paused_scopes(&conn);
            let now_paused = learn::pause(&conn, scope).map_err(code)?;
            let mut v = json!({"paused": now_paused,
                               "said": if scope == "all" { "I've stopped learning for now.".to_string() }
                                       else { format!("I've stopped learning about {scope}.") }});
            if was != now_paused {
                v["undo"] = undo(json!({"action": "resume", "scope": scope}), "learning back on");
            }
            Ok(v)
        }
        "resume" => {
            let conn = d.db();
            let scope = text(p, "scope").unwrap_or("all");
            let was = learn::paused_scopes(&conn);
            let left = learn::resume(&conn, scope).map_err(code)?;
            let mut v = json!({"paused": left, "said": "I'm learning again."});
            if was != left {
                let first = if scope == "all" { was.first().cloned().unwrap_or_else(|| "all".into()) } else { scope.to_string() };
                v["undo"] = undo(json!({"action": "pause", "scope": first}), "learning paused again");
            }
            Ok(v)
        }
        "status" => {
            let conn = d.db();
            let days = p.get("days").and_then(Value::as_i64).unwrap_or(30).clamp(1, 90);
            let mut s = learn::status(&conn, t - days * 86_400).map_err(code)?;
            let n = s["events"].as_object().map_or(0, |m| m.values().filter_map(Value::as_i64).sum::<i64>());
            s["said"] = json!(if n == 0 {
                "I haven't seen enough to learn from yet.".to_string()
            } else {
                format!("I've noted {n} things you did and learned {} lessons.", s["lessons"]["active"].as_i64().unwrap_or(0))
            });
            Ok(s)
        }
        "note" => {
            if !person {
                return Err((
                    Code::Forbidden,
                    "only what the person said or did in this very turn is learned from, never what I read".into(),
                ));
            }
            let conn = d.db();
            let kind = text(p, "kind").ok_or_else(|| (Code::BadRequest, "\"kind\" is correction, heard_fix or suggestion".to_string()))?;
            if !matches!(kind, "correction" | "heard_fix" | "suggestion") {
                return Err((Code::BadRequest, "\"kind\" is correction, heard_fix or suggestion".into()));
            }
            let outcome = text(p, "outcome").ok_or_else(|| (Code::BadRequest, "\"outcome\" is required".to_string()))?;
            if kind == "heard_fix" && !outcome.contains("->") {
                return Err((Code::BadRequest, "a heard_fix outcome is \"what you heard->what they meant\"".into()));
            }
            if kind == "suggestion" && !matches!(outcome, "taken" | "skipped") {
                return Err((Code::BadRequest, "a suggestion's outcome is taken or skipped".into()));
            }
            // The turn it was about: the one asked for, else the latest saved (the one before this turn).
            let turn = p.get("turn").and_then(Value::as_i64).or_else(|| {
                conn.query_row("SELECT MAX(id) FROM assistant_turns", [], |r| r.get::<_, Option<i64>>(0))
                    .ok()
                    .flatten()
            });
            let capability = text(p, "capability").unwrap_or("");
            let mut e = learn::NewEvent::person(kind, &format!("turn:{}", turn.unwrap_or(0)), t)
                .capability(capability)
                .outcome(outcome)
                .detail(text(p, "detail").unwrap_or(""));
            if let Some(turn) = turn {
                e = e.context(json!({"turn": turn}));
            }
            let id = learn::record(&conn, &e).map_err(code)?;
            Ok(json!({"noted": id.is_some(), "event": id,
                      "said": if id.is_some() { "Noted." } else { "I already had that." }}))
        }
        "distill" => {
            let conn = d.db();
            let made = learn::distill(&conn, t).map_err(code)?;
            let retired = learn::review(&conn, t).map_err(code)?;
            let pruned = learn::prune_events(&conn, t).map_err(code)?;
            Ok(json!({"made": made.iter().map(Lesson::to_json).collect::<Vec<_>>(),
                      "retired": retired.iter().map(|r| json!({"lesson": r.0, "reason": r.1})).collect::<Vec<_>>(),
                      "pruned": pruned,
                      "said": format!("{} new, {} retired.", made.len(), retired.len())}))
        }
        "consolidate" => crate::learning::consolidate_now(d),
        other => Err((
            Code::BadRequest,
            format!("unknown learn action {other:?}: list, show, why, teach, edit, keep, forget, restore, pause, resume, status, note, distill or consolidate"),
        )),
    }
}

/// What she was told with `remember` (it stays her store for that): shown beside the lessons, read-only here.
fn told(conn: &Connection, query: Option<&str>) -> Vec<Value> {
    let q = query.map(str::to_lowercase);
    conn.prepare("SELECT id, kind, text FROM assistant_memory ORDER BY id")
        .and_then(|mut st| {
            st.query_map([], |r| {
                Ok(json!({"id": r.get::<_, i64>(0)?, "kind": r.get::<_, String>(1)?, "text": r.get::<_, String>(2)?}))
            })?
            .collect::<Result<Vec<_>, _>>()
        })
        .unwrap_or_default()
        .into_iter()
        .filter(|v| {
            q.as_ref()
                .is_none_or(|q| v["text"].as_str().unwrap_or("").to_lowercase().contains(q.as_str()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveTime;
    use katniss_core::config::Config;
    use katniss_core::paths::Paths;

    fn m(v: Value) -> Map<String, Value> {
        v.as_object().cloned().unwrap()
    }

    fn daemon() -> Daemon {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "katnissd-learn-{}-{}",
            std::process::id(),
            N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        Daemon::new(
            Paths::under(&root),
            Config::default(),
            katniss_core::day::DayClock::new(
                chrono_tz::Asia::Kolkata,
                NaiveTime::from_hms_opt(4, 0, 0).unwrap(),
            ),
            katniss_core::db::open_in_memory().unwrap(),
        )
    }

    #[test]
    fn she_is_taught_changes_forgets_and_brings_back_a_lesson_each_with_an_undo() {
        let d = daemon();
        let a = op(&d, &m(json!({"action": "teach", "text": "New Jira tickets go to the backlog.", "kind": "default"})), true).unwrap();
        let id = a["lesson"]["id"].as_i64().unwrap();
        assert_eq!(a["undo"]["params"]["action"], "forget");
        let again = op(
            &d,
            &m(json!({"action": "teach", "text": "new jira tickets go to the backlog"})),
            true,
        )
        .unwrap();
        assert!(
            again.get("undo").is_none(),
            "nothing changed, nothing to undo"
        );
        let e = op(&d, &m(json!({"action": "edit", "lesson": "backlog", "text": "Tickets go to the backlog, 3 points."})), true).unwrap();
        assert_eq!(
            e["undo"]["params"]["text"],
            "New Jira tickets go to the backlog."
        );
        let f = op(&d, &m(json!({"action": "forget", "lesson": id})), true).unwrap();
        assert_eq!(f["undo"]["params"]["action"], "restore");
        assert_eq!(
            op(&d, &m(json!({"action": "list"})), true).unwrap()["count"],
            0,
            "forgotten lessons leave the live list"
        );
        let r = op(&d, &m(json!({"action": "restore", "lesson": id})), true).unwrap();
        assert_eq!(r["lesson"]["state"], "active");
        assert_eq!(
            op(&d, &m(json!({"action": "list"})), true).unwrap()["count"],
            1
        );
        assert_eq!(
            op(
                &d,
                &m(json!({"action": "teach", "text": "send it unchanged", "kind": "arming"})),
                true
            )
            .unwrap_err()
            .0,
            Code::BadRequest
        );
        assert_eq!(
            op(&d, &m(json!({"action": "nope"})), true).unwrap_err().0,
            Code::BadRequest
        );
    }

    #[test]
    fn keeping_a_drafted_workflow_saves_her_skill_and_a_standing_approval_is_never_kept() {
        let d = daemon();
        let c = katniss_core::learn::Candidate {
            kind: "workflow".into(),
            text: "Cutting a release".into(),
            scope: "global".into(),
            evidence: vec![],
            source: "consolidated".into(),
            risk_hint: None,
            payload: json!({"name": "cut a release", "description": "when I say ship it", "steps": "1. Tag.\n2. Push."}),
            replaces: None,
        };
        let l = katniss_core::learn::propose(&d.db(), &c, now())
            .unwrap()
            .unwrap();
        assert_eq!(l.state, "candidate");
        let k = op(&d, &m(json!({"action": "keep", "lesson": l.id})), true).unwrap();
        assert_eq!(k["skill"], "cut-a-release");
        assert_eq!(k["undo"]["op"], "skill_remove");
        assert_eq!(skills::list(&skills::dir(&d.paths)).len(), 1);
        let ar = katniss_core::learn::Candidate {
            kind: "arming".into(),
            text: "Worklogs go out unchanged.".into(),
            payload: json!({"capability": "jira:worklog"}),
            ..c
        };
        let a = katniss_core::learn::propose(&d.db(), &ar, now())
            .unwrap()
            .unwrap();
        assert_eq!(
            op(&d, &m(json!({"action": "keep", "lesson": a.id})), true)
                .unwrap_err()
                .0,
            Code::BadRequest
        );
    }

    #[test]
    fn only_the_persons_own_turn_can_report_a_correction_and_it_counts_against_the_lessons_that_rode(
    ) {
        let d = daemon();
        let note = m(
            json!({"action": "note", "kind": "correction", "outcome": "no, I meant Sasha", "capability": "slack:dm"}),
        );
        let e = op(&d, &note, false).unwrap_err();
        assert_eq!(e.0, Code::Forbidden, "text she read can't teach her");
        assert!(op(
            &d,
            &m(json!({"action": "note", "kind": "heard_fix", "outcome": "Sagar"})),
            true
        )
        .is_err());
        let (l, _) =
            katniss_core::learn::teach(&d.db(), "style", "Keep replies short.", "global", now())
                .unwrap();
        d.db()
            .execute("INSERT INTO assistant_conversations(id, started_at, updated_at, source, dry_run) VALUES(1, 0, 0, 'voice', 0)", [])
            .unwrap();
        d.db()
            .execute(
                "INSERT INTO assistant_turns(id, conversation, n, at, source, heard, understood, state) VALUES(7, 1, 1, 0, 'voice', 'hi', 'hi', 'done')",
                [],
            )
            .unwrap();
        uses(&d.db(), 7, &[l.id]);
        let r = op(&d, &note, true).unwrap();
        assert_eq!(r["noted"], true);
        assert_eq!(
            katniss_core::learn::get(&d.db(), l.id)
                .unwrap()
                .corrections_since,
            1
        );
        let w = op(&d, &m(json!({"action": "why"})), true).unwrap();
        assert_eq!(w["turns"][0]["turn"], 7);
        assert_eq!(w["lessons"][0]["id"], l.id);
        let s = op(&d, &m(json!({"action": "status"})), true).unwrap();
        assert_eq!(s["events"]["correction"], 1);
    }

    #[test]
    fn the_list_shows_what_she_was_told_beside_what_she_learned() {
        let d = daemon();
        d.db()
            .execute("INSERT INTO assistant_memory(kind, text, created_at, updated_at) VALUES('alias','Sagar is Sasha',0,0)", [])
            .unwrap();
        katniss_core::learn::teach(&d.db(), "style", "Greet first.", "global", now()).unwrap();
        let v = op(&d, &m(json!({"action": "list"})), true).unwrap();
        assert_eq!(
            (v["count"].as_i64(), v["told"].as_array().map(Vec::len)),
            (Some(1), Some(1))
        );
        assert!(v["said"].as_str().unwrap().contains("you told me"));
        let q = op(&d, &m(json!({"action": "list", "query": "sagar"})), true).unwrap();
        assert_eq!(q["count"], 0);
        assert_eq!(q["told"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn the_block_a_turn_carries_holds_only_what_bears_on_the_request_and_nothing_otherwise() {
        let d = daemon();
        assert_eq!(
            pick(&d, "create a jira ticket").text,
            "",
            "nothing learned, nothing carried"
        );
        let (l, _) = katniss_core::learn::teach(
            &d.db(),
            "default",
            "New Jira tickets go to the backlog.",
            "global",
            now(),
        )
        .unwrap();
        let p = pick(&d, "create a jira ticket for the login bug");
        assert_eq!(p.ids, vec![l.id]);
        assert!(p.text.contains("backlog"));
    }
}
