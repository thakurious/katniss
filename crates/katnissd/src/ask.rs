//! Ask (PLAN A5.2): a question in, a streamed answer with validated `[n]` citations out. Retrieval is the
//! index's hybrid search under filters read from the question; the model sees only what retrieval found.
//! `run` is the whole pipeline and takes its collaborators as arguments so tests supply a fake `claude`
//! and a fake embedder; the socket layer (`server.rs`) wraps it in events.

use std::sync::atomic::AtomicBool;

use katniss_core::day::DayClock;
use katniss_index::docs::{self, Doc};
use katniss_index::{hybrid, question, recent, Filters, Hit};
use katniss_llm::ask::{self, PromptDoc};
use katniss_llm::{Client, Error, TextCall};
use rusqlite::{params, Connection};
use serde_json::{json, Value};

/// Documents shown to the model.
const MAX_DOCS: usize = 12;

pub enum Event {
    /// The first thing sent: how the question was read.
    Reading {
        mode: &'static str,
        filters: Value,
        documents: usize,
    },
    Delta(String),
    Done {
        text: String,
        citations: Vec<Value>,
        mode: &'static str,
        /// The model that wrote the answer (`None` when none was asked).
        model: Option<String>,
    },
    /// Not now: `retry_at` (epoch seconds) when known.
    Waiting {
        why: String,
        retry_at: Option<i64>,
    },
    Failed(String),
}

/// A question's vector and the model that made it.
pub type QueryVector = (String, Vec<f32>);

pub struct Env<'a> {
    pub conn: &'a Connection,
    pub client: &'a Client,
    pub clock: &'a DayClock,
    pub now: i64,
    /// The question's vector and the model that made it; `None` when Katniss can't be reached.
    pub embed: &'a dyn Fn(&str) -> Option<QueryVector>,
    /// Vault path (relative to the vault) of the note for `katniss_id`, if one was written.
    pub note_path: &'a dyn Fn(&str) -> Option<String>,
}

fn label(d: &Doc, clock: &DayClock) -> String {
    format!(
        "{} · {} · {}",
        d.kind,
        d.project.as_deref().unwrap_or("no project"),
        clock.day_key(d.ts)
    )
}

/// The vault id of a hit's note (sessions and PRs have notes; commits have none).
pub fn note_id(kind: &str, id: &str) -> Option<String> {
    match kind {
        "session" | "pr" | "meeting" => Some(format!("{kind}:{id}")),
        _ => None,
    }
}

pub fn run(
    env: &Env<'_>,
    question_text: &str,
    history: &[(String, String)],
    stop: &AtomicBool,
    emit: &mut dyn FnMut(Event),
) {
    let q = question_text.trim();
    if q.is_empty() {
        emit(Event::Failed("ask a question".into()));
        return;
    }
    let projects: Vec<(i64, String, String)> = env
        .conn
        .prepare("SELECT id, name, key FROM projects WHERE excluded = 0")
        .and_then(|mut s| {
            s.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect::<Result<_, _>>()
        })
        .unwrap_or_default();
    let refs: Vec<question::ProjectRef<'_>> = projects
        .iter()
        .map(|(id, n, k)| (*id, n.as_str(), k.as_str()))
        .collect();
    let parsed = question::parse(q, &refs, env.now, env.clock);
    let filters = Filters {
        project_id: parsed.project_id,
        since: parsed.since,
        until: parsed.until,
        kinds: parsed.kinds.clone(),
        limit: MAX_DOCS,
    };

    let qvec = (env.embed)(q);
    let mode = if qvec.is_some() { "hybrid" } else { "keyword" };
    let hits: Vec<Hit> = if parsed.query.is_empty() && qvec.is_none() {
        recent(env.conn, &filters)
    } else {
        // The question's own words drive the vector; the cleaned words drive the keyword side.
        let text = if parsed.query.is_empty() {
            q
        } else {
            &parsed.query
        };
        hybrid(
            env.conn,
            text,
            &filters,
            qvec.as_ref().map(|(m, v)| (m.as_str(), v.as_slice())),
            env.now,
        )
    }
    .unwrap_or_default();
    // A date-only question has no words to rank by: its matches are the newest work in range.
    let hits = if hits.is_empty() && parsed.query.is_empty() {
        recent(env.conn, &filters).unwrap_or_default()
    } else {
        hits
    };
    let loaded = docs::load(env.conn, &hits, MAX_DOCS).unwrap_or_default();
    emit(Event::Reading {
        mode,
        filters: json!({
            "project_id": parsed.project_id, "since": parsed.since, "until": parsed.until,
            "kinds": parsed.kinds, "query": parsed.query,
        }),
        documents: loaded.len(),
    });
    if loaded.is_empty() {
        emit(Event::Done {
            text: format!("{}.", ask::NOT_FOUND),
            citations: Vec::new(),
            mode,
            model: None,
        });
        return;
    }

    let prompt_docs: Vec<PromptDoc> = loaded
        .iter()
        .map(|d| PromptDoc {
            title: d.title.clone(),
            label: label(d, env.clock),
            text: d.text.clone(),
        })
        .collect();
    let input = ask::input(q, history, &prompt_docs);
    let call = TextCall {
        purpose: "ask",
        system: ask::SYSTEM,
        input: &input,
        effort: "medium",
    };
    let mut streamed = String::new();
    let reply = env.client.stream_text(
        env.conn,
        &call,
        &mut |d| {
            streamed.push_str(d);
            emit(Event::Delta(d.to_string()));
        },
        stop,
        env.now,
    );
    match reply {
        Ok(r) => {
            let a = ask::finish(&r.text, loaded.len());
            let citations = a
                .cited
                .iter()
                .map(|&n| {
                    let d = &loaded[n - 1];
                    json!({
                        "n": n, "kind": d.kind, "id": d.id, "title": d.title,
                        "project": d.project, "day": env.clock.day_key(d.ts),
                        "note": note_id(&d.kind, &d.id).and_then(|i| (env.note_path)(&i)),
                    })
                })
                .collect();
            emit(Event::Done {
                text: a.text,
                citations,
                mode,
                model: Some(r.model.clone()),
            });
        }
        Err(Error::Wait { until, why }) => emit(Event::Waiting {
            why,
            retry_at: Some(until),
        }),
        Err(Error::Interrupted) => {
            emit(Event::Failed("the laptop went to sleep; ask again".into()))
        }
        Err(Error::Failed(e)) => emit(Event::Failed(e)),
    }
}

/// Keeps an answered question (redacted: PLAN §1.6) so Katniss can list it later.
pub fn save(
    conn: &Connection,
    ts: i64,
    question: &str,
    answer: &str,
    citations: &[Value],
    mode: &str,
) {
    use katniss_core::redact::redact;
    let r = conn.execute(
        "INSERT INTO asks(ts, question, answer, citations, mode) VALUES(?1, ?2, ?3, ?4, ?5)",
        params![
            ts,
            redact(question).text,
            redact(answer).text,
            serde_json::to_string(citations).unwrap_or_else(|_| "[]".into()),
            mode
        ],
    );
    if let Err(e) = r {
        eprintln!("katnissd: keeping an ask failed: {e}");
    }
}

/// The vault note for `katniss_id`, from `vault_files`.
pub fn note_path_in(conn: &Connection, katniss_id: &str) -> Option<String> {
    conn.query_row(
        "SELECT path FROM vault_files WHERE katniss_id = ?1",
        params![katniss_id],
        |r| r.get(0),
    )
    .ok()
}

// ---- running asks from the socket ----

use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, OnceLock};

static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
static RUNNING: OnceLock<Mutex<HashMap<u64, Arc<AtomicBool>>>> = OnceLock::new();

fn running() -> &'static Mutex<HashMap<u64, Arc<AtomicBool>>> {
    RUNNING.get_or_init(Mutex::default)
}

/// A new ask's number and its stop flag.
pub fn register() -> (u64, Arc<AtomicBool>) {
    let id = NEXT.fetch_add(1, Ordering::SeqCst);
    let stop = Arc::new(AtomicBool::new(false));
    running().lock().expect("asks").insert(id, stop.clone());
    (id, stop)
}

pub fn finish(id: u64) {
    running().lock().expect("asks").remove(&id);
}

/// Stops an ask (the user typed something else). False when it already ended.
pub fn cancel(id: u64) -> bool {
    running()
        .lock()
        .expect("asks")
        .get(&id)
        .map(|s| s.store(true, Ordering::SeqCst))
        .is_some()
}

/// The socket event for `ev` of ask number `ask`.
pub fn event_json(ask: u64, ev: Event) -> Value {
    match ev {
        Event::Reading {
            mode,
            filters,
            documents,
        } => {
            json!({"event": "ask_reading", "ask": ask, "mode": mode, "filters": filters, "documents": documents})
        }
        Event::Delta(d) => json!({"event": "ask_delta", "ask": ask, "delta": d}),
        Event::Done {
            text,
            citations,
            mode,
            model,
        } => {
            json!({"event": "ask_done", "ask": ask, "text": text, "citations": citations, "mode": mode, "model": model})
        }
        Event::Waiting { why, retry_at } => {
            json!({"event": "ask_waiting", "ask": ask, "why": why, "retry_at": retry_at})
        }
        Event::Failed(m) => json!({"event": "ask_error", "ask": ask, "message": m}),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{NaiveDate, NaiveTime};
    use chrono_tz::Asia::Kolkata;
    use katniss_core::paths::Paths;
    use katniss_panel_link::{
        encode_f16,
        mock::{fake_vector, MOCK_MODEL},
    };
    use std::sync::atomic::AtomicBool;

    const FAKE_CLAUDE: &str = r#"#!/bin/bash
DIR="$(dirname "$0")"
cat > "$DIR/stdin"
n=$(cat "$DIR/count" 2>/dev/null || echo 0); echo $((n+1)) > "$DIR/count"
echo '{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"You built mandates on 12 Nov [1]"}}}'
echo '{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":" and more [9]."}}}'
echo '{"type":"result","subtype":"success","is_error":false,"duration_ms":10,"result":"You built mandates on 12 Nov [1] and more [9].","usage":{"input_tokens":5,"output_tokens":7}}'
"#;

    struct Fx {
        root: std::path::PathBuf,
        conn: Connection,
        client: Client,
        clock: DayClock,
    }

    fn fx(name: &str) -> Fx {
        let root = std::env::temp_dir().join(format!("katnissd-ask-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let bin = root.join("claude");
        std::fs::write(&bin, FAKE_CLAUDE).unwrap();
        std::process::Command::new("chmod")
            .arg("755")
            .arg(&bin)
            .status()
            .unwrap();
        let paths = Paths::under(&root);
        let mut cfg = katniss_core::config::Llm {
            claude_config_dir: root.display().to_string(),
            ..katniss_core::config::Llm::default()
        };
        cfg.fallback.enabled = false;
        let mut client = Client::new(&cfg, &paths);
        client.claude_bin = bin.display().to_string();
        client.usage_url = "http://127.0.0.1:1/usage".into();
        let conn = katniss_core::db::open_in_memory().unwrap();
        conn.execute("INSERT INTO projects(id, key, name, excluded, created_at) VALUES(1,'github.com/o/ledger','ledger',0,0)", []).unwrap();
        Fx {
            root,
            conn,
            client,
            clock: DayClock::new(Kolkata, NaiveTime::from_hms_opt(4, 0, 0).unwrap()),
        }
    }

    fn at(clock: &DayClock, y: i32, m: u32, d: u32, hour: i64) -> i64 {
        clock.bounds(NaiveDate::from_ymd_opt(y, m, d).unwrap()).0 + hour * 3600
    }

    fn chunk(conn: &Connection, kind: &str, id: &str, ts: i64, title: &str, text: &str) {
        conn.execute(
            "INSERT INTO chunks(entity_type, entity_id, project_id, ts, title, text, hash) VALUES(?1,?2,1,?3,?4,?5,'h')",
            params![kind, id, ts, title, text],
        )
        .unwrap();
        let cid = conn.last_insert_rowid();
        conn.execute(
            "INSERT INTO chunk_vecs(chunk_id, vec, model) VALUES(?1,?2,?3)",
            params![
                cid,
                encode_f16(&fake_vector(&format!("{title}\n{text}"))),
                MOCK_MODEL
            ],
        )
        .unwrap();
    }

    fn collect(f: &Fx, q: &str, with_vectors: bool, now: i64) -> Vec<Event> {
        let embed = |t: &str| with_vectors.then(|| (MOCK_MODEL.to_string(), fake_vector(t)));
        let note = |i: &str| {
            (i == "session:claude:s1").then(|| "Katniss/Sessions/2026/11/mandates.md".to_string())
        };
        let env = Env {
            conn: &f.conn,
            client: &f.client,
            clock: &f.clock,
            now,
            embed: &embed,
            note_path: &note,
        };
        let mut out = Vec::new();
        run(&env, q, &[], &AtomicBool::new(false), &mut |e| out.push(e));
        out
    }

    #[test]
    fn a_question_streams_an_answer_whose_citations_are_real() {
        let f = fx("answer");
        let t = at(&f.clock, 2026, 11, 12, 11);
        chunk(
            &f.conn,
            "session",
            "claude:s1",
            t,
            "Mandate retry flow",
            "Built the payco mandate retry flow",
        );
        chunk(
            &f.conn,
            "session",
            "claude:s2",
            t - 86_400 * 30,
            "Clipboard grid",
            "thumbnails of copied images",
        );
        let now = at(&f.clock, 2026, 11, 23, 15);
        let ev = collect(&f, "when did I build the payco mandate flow", true, now);
        let Event::Reading {
            mode, documents, ..
        } = &ev[0]
        else {
            panic!("first event is the reading")
        };
        assert_eq!((*mode, *documents > 0), ("hybrid", true));
        let deltas: String = ev
            .iter()
            .filter_map(|e| {
                if let Event::Delta(d) = e {
                    Some(d.as_str())
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(deltas, "You built mandates on 12 Nov [1] and more [9].");
        let Event::Done {
            text, citations, ..
        } = ev.last().unwrap()
        else {
            panic!("ends with done")
        };
        assert_eq!(text, "You built mandates on 12 Nov [1] and more.");
        assert_eq!(citations.len(), 1);
        assert_eq!(citations[0]["n"], 1);
        assert_eq!(citations[0]["day"], "2026-11-12");
        assert_eq!(citations[0]["title"], "Mandate retry flow");
        assert_eq!(citations[0]["note"], "Katniss/Sessions/2026/11/mandates.md");
        // The model was shown the document and the question, nothing else.
        let sent = std::fs::read_to_string(f.root.join("stdin")).unwrap();
        assert!(
            sent.contains("[1] Mandate retry flow (session · ledger · 2026-11-12)"),
            "{sent}"
        );
        assert!(sent.contains("Question: when did I build the payco mandate flow"));
    }

    #[test]
    fn no_match_says_so_without_calling_the_model() {
        let f = fx("nomatch");
        let ev = collect(
            &f,
            "when did I deploy the zebra cluster",
            true,
            at(&f.clock, 2026, 11, 23, 15),
        );
        let Event::Done {
            text, citations, ..
        } = ev.last().unwrap()
        else {
            panic!()
        };
        assert_eq!(text, "I couldn't find this in your history.");
        assert!(citations.is_empty());
        assert!(!f.root.join("count").exists(), "claude must not be called");
    }

    #[test]
    fn without_panel_it_is_keyword_search_and_says_so() {
        let f = fx("keyword");
        let t = at(&f.clock, 2026, 11, 12, 11);
        chunk(
            &f.conn,
            "session",
            "claude:s1",
            t,
            "Mandate retry flow",
            "Built the payco mandate retry flow",
        );
        let ev = collect(
            &f,
            "payco mandate",
            false,
            at(&f.clock, 2026, 11, 23, 15),
        );
        assert!(matches!(
            ev[0],
            Event::Reading {
                mode: "keyword",
                ..
            }
        ));
        assert!(matches!(
            ev.last().unwrap(),
            Event::Done {
                mode: "keyword",
                ..
            }
        ));
    }

    #[test]
    fn a_date_only_question_reads_the_work_of_that_day() {
        let f = fx("dateonly");
        let y = at(&f.clock, 2026, 11, 22, 11);
        chunk(
            &f.conn,
            "session",
            "claude:s1",
            y,
            "Mandate retry flow",
            "Built the flow",
        );
        chunk(
            &f.conn,
            "session",
            "claude:s2",
            y - 86_400 * 5,
            "Older thing",
            "old",
        );
        let ev = collect(
            &f,
            "what did I do yesterday",
            false,
            at(&f.clock, 2026, 11, 23, 15),
        );
        let Event::Reading { documents, .. } = &ev[0] else {
            panic!()
        };
        assert_eq!(*documents, 1);
        let sent = std::fs::read_to_string(f.root.join("stdin")).unwrap();
        assert!(
            sent.contains("Mandate retry flow") && !sent.contains("Older thing"),
            "{sent}"
        );
    }

    #[test]
    fn an_answered_ask_is_kept_without_secrets() {
        let f = fx("save");
        save(
            &f.conn,
            5,
            "why does sk-ant-api03-abcdefghijklmnopqrstuvwxyz0123456789 fail",
            "Because [1].",
            &[json!({"n": 1})],
            "hybrid",
        );
        let (q, a, c): (String, String, String) = f
            .conn
            .query_row("SELECT question, answer, citations FROM asks", [], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .unwrap();
        assert!(!q.contains("abcdefghijkl"), "{q}");
        assert_eq!((a.as_str(), c.as_str()), ("Because [1].", "[{\"n\":1}]"));
    }

    #[test]
    fn cancelling_stops_a_registered_ask() {
        let (n, stop) = register();
        assert!(cancel(n));
        assert!(stop.load(Ordering::SeqCst));
        finish(n);
        assert!(!cancel(n));
    }
}
