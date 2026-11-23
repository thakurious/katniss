//! The documents Ask is given (PLAN A5.2): for each retrieved entity, all of its chunks in order (a
//! session's summary, a PR's body, a commit group), not only the one that matched.

use rusqlite::{params, Connection};

use crate::search::Hit;

/// Longest text of one document, in characters.
const MAX_DOC_CHARS: usize = 3500;

#[derive(Debug, Clone, PartialEq)]
pub struct Doc {
    pub kind: String,
    pub id: String,
    pub title: String,
    pub project: Option<String>,
    pub ts: i64,
    pub text: String,
}

pub fn load(conn: &Connection, hits: &[Hit], max_entities: usize) -> rusqlite::Result<Vec<Doc>> {
    let mut chunks = conn.prepare(
        "SELECT text FROM chunks WHERE entity_type=?1 AND entity_id=?2 ORDER BY id",
    )?;
    let mut out = Vec::new();
    for h in hits.iter().take(max_entities) {
        let parts: Vec<String> = chunks
            .query_map(params![h.kind, h.id], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        if parts.is_empty() {
            continue;
        }
        let mut text = parts.join("\n");
        if text.chars().count() > MAX_DOC_CHARS {
            text = text.chars().take(MAX_DOC_CHARS).collect::<String>() + "…";
        }
        out.push(Doc {
            kind: h.kind.clone(),
            id: h.id.clone(),
            title: h.title.clone(),
            project: h.project.clone(),
            ts: h.ts,
            text,
        });
    }
    Ok(out)
}
