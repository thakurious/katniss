//! Keyword search over `chunks_fts` (BM25), one hit per entity, newest chunk text as the snippet.
//! Every word of the query must match, as a prefix (`mandate` finds `mandates`); if that finds
//! nothing the query is retried with any word matching. Vectors are fused in by A5.

use rusqlite::{params_from_iter, types::Value as Sql, Connection};

#[derive(Debug, Clone, Default)]
pub struct Filters {
    pub project_id: Option<i64>,
    pub since: Option<i64>,
    pub until: Option<i64>,
    /// `session`, `commit`, `pr`; empty = all.
    pub kinds: Vec<String>,
    pub limit: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub kind: String,
    pub id: String,
    pub project: Option<String>,
    pub ts: i64,
    pub title: String,
    pub snippet: String,
    pub score: f64,
}

/// The words of a query, as FTS5 phrases with a prefix star. Anything that isn't a letter or digit
/// separates words, so user input can never be FTS syntax.
pub fn terms(query: &str) -> Vec<String> {
    query
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(|w| format!("\"{w}\"*"))
        .collect()
}

pub fn search(conn: &Connection, query: &str, f: &Filters) -> rusqlite::Result<Vec<Hit>> {
    let t = terms(query);
    if t.is_empty() {
        return Ok(Vec::new());
    }
    let hits = run(conn, &t.join(" AND "), f)?;
    if hits.is_empty() && t.len() > 1 {
        return run(conn, &t.join(" OR "), f);
    }
    Ok(hits)
}

fn run(conn: &Connection, fts: &str, f: &Filters) -> rusqlite::Result<Vec<Hit>> {
    let mut sql = String::from(
        "SELECT c.entity_type, c.entity_id, p.name, c.ts, c.title,
                snippet(chunks_fts, 1, '[', ']', '…', 24), bm25(chunks_fts, 4.0, 1.0)
         FROM chunks_fts JOIN chunks c ON c.id = chunks_fts.rowid
         LEFT JOIN projects p ON p.id = c.project_id
         WHERE chunks_fts MATCH ?1",
    );
    let mut args: Vec<Sql> = vec![fts.to_string().into()];
    if let Some(p) = f.project_id {
        args.push(p.into());
        sql.push_str(&format!(" AND c.project_id = ?{}", args.len()));
    }
    if let Some(t) = f.since {
        args.push(t.into());
        sql.push_str(&format!(" AND c.ts >= ?{}", args.len()));
    }
    if let Some(t) = f.until {
        args.push(t.into());
        sql.push_str(&format!(" AND c.ts < ?{}", args.len()));
    }
    if !f.kinds.is_empty() {
        let marks: Vec<String> = f
            .kinds
            .iter()
            .map(|k| {
                args.push(k.clone().into());
                format!("?{}", args.len())
            })
            .collect();
        sql.push_str(&format!(" AND c.entity_type IN ({})", marks.join(",")));
    }
    // bm25 is lower-is-better; a generous slice is deduplicated per entity below.
    sql.push_str(" ORDER BY bm25(chunks_fts, 4.0, 1.0) LIMIT 400");
    let mut s = conn.prepare(&sql)?;
    let rows = s.query_map(params_from_iter(args), |r| {
        Ok(Hit {
            kind: r.get(0)?,
            id: r.get(1)?,
            project: r.get(2)?,
            ts: r.get(3)?,
            title: r.get(4)?,
            snippet: r
                .get::<_, String>(5)?
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" "),
            score: -r.get::<_, f64>(6)?,
        })
    })?;
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for h in rows {
        let h = h?;
        if seen.insert((h.kind.clone(), h.id.clone())) {
            out.push(h);
            if out.len() >= f.limit.max(1) {
                break;
            }
        }
    }
    Ok(out)
}
