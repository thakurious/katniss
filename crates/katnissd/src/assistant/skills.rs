//! Her skills as ops (D68): `skill_list`, `skill_get`, `skill_save`, `skill_remove`. The files and their rules are
//! `katniss_core::skills`; this is the socket's face of it: typed arguments, a `said` sentence, an undo for each change.

use std::path::Path;

use katniss_core::proto::Code;
use katniss_core::skills::{self, Error, Skill};
use serde_json::{json, Map, Value};

use crate::state::now;

/// At most this many lines of skills ride on a turn (the rest are found with `skill_list`).
pub const INDEX_LINES: usize = 40;

fn code(e: Error) -> (Code, String) {
    let c = match &e {
        Error::Invalid(_) | Error::Ambiguous(_) => Code::BadRequest,
        Error::NotFound(_) => Code::NotFound,
        Error::Io(_) => Code::Io,
    };
    (c, e.to_string())
}

fn text<'a>(p: &'a Map<String, Value>, k: &str) -> Option<&'a str> {
    p.get(k)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn row(s: &Skill) -> Value {
    json!({"name": s.name, "description": s.description, "updated": s.updated})
}

fn save_params(s: &Skill) -> Value {
    json!({"name": s.name, "description": s.description, "steps": s.body})
}

/// What a turn carries: one line per skill, or nothing when there are none.
pub fn block(dir: &Path) -> String {
    let lines = skills::index(dir, INDEX_LINES);
    if lines.is_empty() {
        return String::new();
    }
    let mut out = String::from(
        "Skills you know (the person's own ways of doing things; when a request is about one, load its steps with skill_get \
         before you start, then follow them):\n",
    );
    for l in lines {
        out.push_str("- ");
        out.push_str(&l);
        out.push('\n');
    }
    out
}

pub fn op(dir: &Path, op: &str, p: &Map<String, Value>) -> crate::ops::OpResult {
    let bad = |m: &str| (Code::BadRequest, m.to_string());
    match op {
        "skill_list" => {
            let all = skills::list(dir);
            let q = text(p, "query").map(|q| q.to_lowercase());
            let rows: Vec<Value> = all
                .iter()
                .filter(|s| {
                    q.as_ref().is_none_or(|q| {
                        format!("{} {}", s.name, s.description)
                            .to_lowercase()
                            .contains(q.as_str())
                    })
                })
                .map(row)
                .collect();
            let n = rows.len();
            let said = match n {
                0 => "No skills yet.".to_string(),
                1 => "One skill.".into(),
                n => format!("{} skills.", super::tasks::number_word(n)),
            };
            Ok(json!({"skills": rows, "count": n, "said": said}))
        }
        "skill_get" => {
            let q = text(p, "name").ok_or_else(|| bad("\"name\" is required"))?;
            let s = skills::find(dir, q).map_err(code)?;
            Ok(
                json!({"skill": {"name": s.name, "description": s.description, "steps": s.body},
                      "said": format!("I have my steps for {}.", s.name.replace('-', " "))}),
            )
        }
        "skill_save" => {
            let name = text(p, "name").ok_or_else(|| bad("\"name\" is required"))?;
            let description = text(p, "description")
                .ok_or_else(|| bad("\"description\" (one line: when to use it) is required"))?;
            let steps = text(p, "steps").ok_or_else(|| bad("\"steps\" is required"))?;
            let r = skills::save(dir, name, description, steps, now()).map_err(code)?;
            let unchanged = !r.created && r.previous.as_ref() == Some(&r.skill);
            let undo = match (&r.previous, r.created) {
                _ if unchanged => Value::Null,
                (None, _) => json!({"op": "skill_remove", "params": {"name": r.skill.name},
                                    "label": "that skill taken away"}),
                (Some(old), _) => json!({"op": "skill_save", "params": save_params(old),
                                         "label": "the skill as it was"}),
            };
            let said = match (r.created, unchanged) {
                (_, true) => "I already have it that way.".to_string(),
                (true, _) => format!("Learned {}.", r.skill.name.replace('-', " ")),
                (false, _) => format!("Updated {}.", r.skill.name.replace('-', " ")),
            };
            let mut v = json!({"skill": row(&r.skill), "created": r.created, "changed": !unchanged,
                               "redacted": r.redacted, "said": said});
            if !undo.is_null() {
                v["undo"] = undo;
            }
            Ok(v)
        }
        "skill_remove" => {
            let q = text(p, "name").ok_or_else(|| bad("\"name\" is required"))?;
            let s = skills::remove(dir, q, now()).map_err(code)?;
            Ok(json!({"skill": row(&s),
                      "undo": {"op": "skill_save", "params": save_params(&s), "label": "the skill back"},
                      "said": format!("Removed {}.", s.name.replace('-', " "))}))
        }
        other => Err((Code::UnknownOp, format!("unknown skill op {other:?}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(v: Value) -> Map<String, Value> {
        v.as_object().cloned().unwrap()
    }

    #[test]
    fn she_learns_changes_lists_and_drops_a_skill_each_with_an_undo() {
        let d = std::env::temp_dir().join(format!("katniss-skill-ops-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        assert_eq!(block(&d), "", "no skills, nothing on the turn");
        let a = op(
            &d,
            "skill_save",
            &m(
                json!({"name": "cut a release", "description": "when I say ship it",
                      "steps": "1. Tag.\n2. Push."}),
            ),
        )
        .unwrap();
        assert_eq!(a["created"], json!(true));
        assert_eq!(a["undo"]["op"], "skill_remove");
        assert_eq!(a["said"], "Learned cut a release.");
        let b = op(
            &d,
            "skill_save",
            &m(
                json!({"name": "cut a release", "description": "when I say ship it",
                      "steps": "1. Tag.\n2. Push.\n3. Tell the team."}),
            ),
        )
        .unwrap();
        assert_eq!(b["undo"]["op"], "skill_save");
        assert_eq!(b["undo"]["params"]["steps"], "1. Tag.\n2. Push.");
        let again = op(
            &d,
            "skill_save",
            &m(
                json!({"name": "cut a release", "description": "when I say ship it",
                      "steps": "1. Tag.\n2. Push.\n3. Tell the team."}),
            ),
        )
        .unwrap();
        assert_eq!(again["changed"], json!(false));
        assert!(
            again.get("undo").is_none(),
            "nothing changed, nothing to undo"
        );
        assert!(block(&d).contains("- cut-a-release: when I say ship it"));
        let got = op(&d, "skill_get", &m(json!({"name": "the release one"}))).unwrap();
        assert!(got["skill"]["steps"]
            .as_str()
            .unwrap()
            .contains("Tell the team"));
        assert_eq!(
            op(&d, "skill_list", &Map::new()).unwrap()["count"],
            json!(1)
        );
        assert_eq!(
            op(&d, "skill_list", &m(json!({"query": "nothing"}))).unwrap()["count"],
            json!(0)
        );
        // The undo of the change puts the old steps back; the undo of the removal brings the skill back.
        let undo = &b["undo"];
        op(
            &d,
            undo["op"].as_str().unwrap(),
            undo["params"].as_object().unwrap(),
        )
        .unwrap();
        assert_eq!(
            op(&d, "skill_get", &m(json!({"name": "cut-a-release"}))).unwrap()["skill"]["steps"],
            "1. Tag.\n2. Push."
        );
        let gone = op(&d, "skill_remove", &m(json!({"name": "release"}))).unwrap();
        assert_eq!(
            op(&d, "skill_list", &Map::new()).unwrap()["count"],
            json!(0)
        );
        let u = &gone["undo"];
        op(
            &d,
            u["op"].as_str().unwrap(),
            u["params"].as_object().unwrap(),
        )
        .unwrap();
        assert_eq!(
            op(&d, "skill_list", &Map::new()).unwrap()["count"],
            json!(1)
        );
        // Bad input is a code and words.
        let e = op(&d, "skill_get", &m(json!({"name": "no such"}))).unwrap_err();
        assert_eq!(e.0, Code::NotFound);
        assert_eq!(
            op(&d, "skill_save", &m(json!({"name": "x"})))
                .unwrap_err()
                .0,
            Code::BadRequest
        );
        let _ = std::fs::remove_dir_all(&d);
    }
}
