//! Her memory (PLAN A22.7): what the person told her to keep. A correction ("no, I meant Sasha") becomes an alias, an
//! "always …" a preference, anything else worth keeping a fact. Kept redacted, until forgotten; given whole in her
//! prompt each day (it is short); shown and editable in Settings through the same ops (`memories`, `forget`).

use katniss_core::proto::Code;
use rusqlite::{params, Connection};
use serde_json::{json, Map, Value};

use crate::state::now;

/// At most this many are kept (her prompt carries them all).
const MAX: i64 = 200;

/// What her prompt carries: one line each, numbered.
pub fn lines(db: &Connection) -> Vec<String> {
    db.prepare("SELECT id, kind, text FROM assistant_memory ORDER BY id")
        .and_then(|mut st| {
            st.query_map([], |r| {
                Ok(format!(
                    "{} ({}, #{})",
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(0)?
                ))
            })?
            .collect()
        })
        .unwrap_or_default()
}

fn row(db: &Connection, id: i64) -> Option<(String, String)> {
    db.query_row(
        "SELECT kind, text FROM assistant_memory WHERE id = ?1",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .ok()
}

fn norm(t: &str) -> String {
    t.to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// `remember {kind, text}`, `forget {memory | text}`, `memories {}`.
pub fn op(db: &Connection, op: &str, p: &Map<String, Value>) -> crate::ops::OpResult {
    let bad = |m: &str| (Code::BadRequest, m.to_string());
    match op {
        "remember" => {
            let kind = p
                .get("kind")
                .and_then(Value::as_str)
                .filter(|k| matches!(*k, "alias" | "preference" | "fact"))
                .ok_or_else(|| bad("\"kind\" is alias, preference or fact"))?;
            let text = p
                .get("text")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .ok_or_else(|| bad("\"text\" is required"))?;
            let text: String = katniss_core::redact::redact(text)
                .text
                .chars()
                .take(300)
                .collect();
            // The same thing told twice is kept once.
            let same: Option<i64> = db
                .prepare("SELECT id, text FROM assistant_memory WHERE kind = ?1")
                .and_then(|mut st| {
                    st.query_map([kind], |r| {
                        Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
                    })?
                    .collect::<rusqlite::Result<Vec<_>>>()
                })
                .unwrap_or_default()
                .into_iter()
                .find(|(_, t)| norm(t) == norm(&text))
                .map(|x| x.0);
            if let Some(id) = same {
                return Ok(json!({"memory": id, "created": false, "said": "I already have that."}));
            }
            let n: i64 = db
                .query_row("SELECT COUNT(*) FROM assistant_memory", [], |r| r.get(0))
                .unwrap_or(0);
            if n >= MAX {
                return Err((
                    Code::BadRequest,
                    format!("I keep at most {MAX} things; forget one first."),
                ));
            }
            let t = now();
            db.execute(
                "INSERT INTO assistant_memory(kind, text, created_at, updated_at) VALUES(?1, ?2, ?3, ?3)",
                params![kind, text, t],
            )
            .map_err(|e| (Code::Internal, e.to_string()))?;
            let id = db.last_insert_rowid();
            Ok(
                json!({"memory": id, "kind": kind, "text": text, "created": true,
                      "undo": {"op": "forget", "params": {"memory": id}, "label": "that memory forgotten"},
                      "said": "I'll remember that."}),
            )
        }
        "forget" => {
            let id = match p.get("memory").and_then(Value::as_i64) {
                Some(id) => id,
                None => {
                    let words = p
                        .get("text")
                        .and_then(Value::as_str)
                        .map(norm)
                        .filter(|t| !t.is_empty())
                        .ok_or_else(|| bad("\"memory\" (its number) or \"text\" is required"))?;
                    let all: Vec<(i64, String)> = db
                        .prepare("SELECT id, text FROM assistant_memory ORDER BY id DESC")
                        .and_then(|mut st| {
                            st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                                .collect::<rusqlite::Result<Vec<_>>>()
                        })
                        .unwrap_or_default();
                    let hits: Vec<i64> = all
                        .iter()
                        .filter(|(_, t)| norm(t).contains(&words) || words.contains(&norm(t)))
                        .map(|x| x.0)
                        .collect();
                    match hits.as_slice() {
                        [one] => *one,
                        [] => {
                            return Err((
                                Code::NotFound,
                                "I don't remember anything like that.".into(),
                            ))
                        }
                        _ => {
                            return Err((
                                Code::BadRequest,
                                format!(
                                    "{} things match; say which by its number (memories).",
                                    hits.len()
                                ),
                            ))
                        }
                    }
                }
            };
            let (kind, text) =
                row(db, id).ok_or((Code::NotFound, "I don't have that one.".to_string()))?;
            db.execute("DELETE FROM assistant_memory WHERE id = ?1", [id])
                .map_err(|e| (Code::Internal, e.to_string()))?;
            Ok(json!({"memory": id, "kind": kind, "text": text,
                      "undo": {"op": "remember", "params": {"kind": kind, "text": text}, "label": "remembered again"},
                      "said": "Forgotten."}))
        }
        "memories" => {
            let rows: Vec<Value> = db
                .prepare("SELECT id, kind, text, created_at FROM assistant_memory ORDER BY id")
                .and_then(|mut st| {
                    st.query_map([], |r| {
                        Ok(json!({"memory": r.get::<_, i64>(0)?, "kind": r.get::<_, String>(1)?,
                                  "text": r.get::<_, String>(2)?, "created_at": r.get::<_, i64>(3)?}))
                    })?
                    .collect()
                })
                .unwrap_or_default();
            let n = rows.len();
            let said = match n {
                0 => "Nothing yet.".to_string(),
                1 => "One thing.".into(),
                n => format!("{} things.", super::tasks::number_word(n)),
            };
            Ok(json!({"memories": rows, "count": n, "said": said}))
        }
        other => Err((Code::UnknownOp, format!("unknown memory op {other:?}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(v: Value) -> Map<String, Value> {
        v.as_object().cloned().unwrap()
    }

    #[test]
    fn what_she_is_told_is_kept_once_listed_and_forgotten_with_an_undo() {
        let mut db = Connection::open_in_memory().unwrap();
        katniss_core::db::migrate(&mut db).unwrap();
        let r = op(
            &db,
            "remember",
            &m(json!({"kind": "alias", "text": "Sagar is Sasha"})),
        )
        .unwrap();
        assert_eq!(r["created"], json!(true));
        assert_eq!(r["undo"]["op"], "forget");
        let again = op(
            &db,
            "remember",
            &m(json!({"kind": "alias", "text": "sagar is sasha."})),
        )
        .unwrap();
        assert_eq!(again["created"], json!(false));
        op(
            &db,
            "remember",
            &m(json!({"kind": "preference", "text": "My tickets go in AD"})),
        )
        .unwrap();
        assert_eq!(lines(&db).len(), 2);
        assert!(lines(&db)[0].starts_with("Sagar is Sasha (alias, #"));
        assert!(op(&db, "remember", &m(json!({"kind": "wish", "text": "x"}))).is_err());
        let gone = op(&db, "forget", &m(json!({"text": "tickets go in AD"}))).unwrap();
        assert_eq!(gone["undo"]["op"], "remember");
        assert_eq!(op(&db, "memories", &Map::new()).unwrap()["count"], json!(1));
        assert!(op(&db, "forget", &m(json!({"text": "nothing like it"}))).is_err());
    }
}
