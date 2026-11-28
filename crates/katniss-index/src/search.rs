//! Keyword search over `chunks_fts` (BM25), one hit per entity, newest chunk text as the snippet.
//! Every word of the query must match, as a prefix (`mandate` finds `mandates`); if that finds
//! nothing the query is retried with any word matching. `hybrid` fuses that with cosine similarity over
//! the stored vectors by reciprocal rank (k = 60), PLAN §1.8.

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

/// The newest entities that fit the filters: for a question that is only a date ("what did I do
/// yesterday") there are no words to match.
pub fn recent(conn: &Connection, f: &Filters) -> rusqlite::Result<Vec<Hit>> {
    let mut sql = String::from(
        "SELECT c.entity_type, c.entity_id, p.name, c.ts, c.title, c.text
         FROM chunks c LEFT JOIN projects p ON p.id = c.project_id WHERE 1=1",
    );
    let mut args: Vec<Sql> = Vec::new();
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
    sql.push_str(" ORDER BY c.ts DESC, c.id LIMIT 400");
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
                .join(" ")
                .chars()
                .take(200)
                .collect(),
            score: 0.0,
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

/// Reciprocal rank fusion constant (PLAN §1.8).
const RRF_K: f64 = 60.0;
/// Half-life of the recency boost, in days; it applies only to a question without a date range.
const HALF_LIFE_DAYS: f64 = 90.0;

/// BM25 and cosine fused. `qvec` is the query's embedding (`None`: keyword only). Only vectors of the
/// model that made `qvec` count, so after a model change nothing stale is compared.
pub fn hybrid(
    conn: &Connection,
    query: &str,
    f: &Filters,
    qvec: Option<(&str, &[f32])>,
    now: i64,
) -> rusqlite::Result<Vec<Hit>> {
    let limit = f.limit.max(1);
    let wide = Filters {
        limit: limit.max(60),
        ..f.clone()
    };
    let keyword = search(conn, query, &wide)?;
    let semantic = match qvec {
        // The vector side is optional: a database an older daemon hasn't migrated yet has no `model`
        // column, and the keyword results are still right.
        Some((model, v)) => nearest(conn, v, model, &wide).unwrap_or_default(),
        None => Vec::new(),
    };
    let mut fused: Vec<(f64, Hit)> = Vec::new();
    let mut index: std::collections::HashMap<(String, String), usize> = Default::default();
    for (list, from_keyword) in [(keyword, true), (semantic, false)] {
        for (rank, h) in list.into_iter().enumerate() {
            let add = 1.0 / (RRF_K + rank as f64 + 1.0);
            let key = (h.kind.clone(), h.id.clone());
            match index.get(&key) {
                Some(&i) => {
                    fused[i].0 += add;
                    // The keyword snippet shows the matched words; prefer it.
                    if from_keyword {
                        fused[i].1.snippet = h.snippet;
                    }
                }
                None => {
                    index.insert(key, fused.len());
                    fused.push((add, h));
                }
            }
        }
    }
    let dated = f.since.is_some() || f.until.is_some();
    for (score, h) in &mut fused {
        if !dated {
            let age_days = ((now - h.ts).max(0) as f64) / 86_400.0;
            *score *= 1.0 + 0.25 * 0.5f64.powf(age_days / HALF_LIFE_DAYS);
        }
        h.score = *score;
    }
    fused.sort_by(|a, b| b.0.total_cmp(&a.0).then(b.1.ts.cmp(&a.1.ts)));
    Ok(fused.into_iter().map(|(_, h)| h).take(limit).collect())
}

/// Entities ranked by their best chunk's cosine with `q`, brute force over the stored vectors.
fn nearest(conn: &Connection, q: &[f32], model: &str, f: &Filters) -> rusqlite::Result<Vec<Hit>> {
    let mut sql = String::from(
        "SELECT c.entity_type, c.entity_id, p.name, c.ts, c.title, c.text, v.vec
         FROM chunk_vecs v JOIN chunks c ON c.id = v.chunk_id
         LEFT JOIN projects p ON p.id = c.project_id
         WHERE v.model = ?1",
    );
    let mut args: Vec<Sql> = vec![model.to_string().into()];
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
    let mut s = conn.prepare(&sql)?;
    let rows = s.query_map(params_from_iter(args), |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, Option<String>>(2)?,
            r.get::<_, i64>(3)?,
            r.get::<_, String>(4)?,
            r.get::<_, String>(5)?,
            r.get::<_, Vec<u8>>(6)?,
        ))
    })?;
    let mut best: std::collections::HashMap<(String, String), Hit> = Default::default();
    for row in rows {
        let (kind, id, project, ts, title, text, vec) = row?;
        let score = f64::from(katniss_panel_link::cosine(
            q,
            &katniss_panel_link::decode_f16(&vec),
        ));
        // A weak match is noise: below this the chunk is about something else.
        if score < MIN_COSINE {
            continue;
        }
        let key = (kind.clone(), id.clone());
        if best.get(&key).is_some_and(|h| h.score >= score) {
            continue;
        }
        let snippet = text.split_whitespace().collect::<Vec<_>>().join(" ");
        best.insert(
            key,
            Hit {
                kind,
                id,
                project,
                ts,
                title,
                snippet: snippet.chars().take(200).collect(),
                score,
            },
        );
    }
    let mut out: Vec<Hit> = best.into_values().collect();
    out.sort_by(|a, b| b.score.total_cmp(&a.score).then(b.ts.cmp(&a.ts)));
    out.truncate(f.limit.max(1));
    Ok(out)
}

/// Below this cosine a chunk is not "about" the query (EmbeddingGemma scores unrelated text near 0.2–0.4).
const MIN_COSINE: f64 = 0.35;

#[cfg(test)]
mod tests {
    use super::*;
    use katniss_panel_link::mock::fake_vector;
    use katniss_panel_link::{encode_f16, mock::MOCK_MODEL};
    use rusqlite::params;

    fn db() -> Connection {
        let conn = katniss_core::db::open_in_memory().unwrap();
        let rows = [
            (
                "session",
                "a",
                100,
                "PayCo mandates",
                "We built the payco mandate retry flow for subscriptions",
            ),
            (
                "session",
                "b",
                200,
                "Clipboard grid",
                "The clipboard history grid shows thumbnails of copied images",
            ),
            (
                "pr",
                "c",
                300,
                "Fix billing",
                "Billing currency conversion uses the exchange rate of the day",
            ),
        ];
        for (kind, id, ts, title, text) in rows {
            conn.execute(
                "INSERT INTO chunks(entity_type, entity_id, ts, title, text, hash) VALUES(?1,?2,?3,?4,?5,'h')",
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
        conn
    }

    fn f() -> Filters {
        Filters {
            limit: 5,
            ..Filters::default()
        }
    }

    #[test]
    fn a_vector_finds_what_the_words_miss_and_agreement_ranks_first() {
        let conn = db();
        // No word of the query is in the text, but the query vector is close to the clipboard chunk.
        let q = fake_vector(
            "Clipboard grid\nThe clipboard history grid shows thumbnails of copied images",
        );
        let hits = hybrid(&conn, "zzzz", &f(), Some((MOCK_MODEL, &q)), 1_000).unwrap();
        assert_eq!(hits[0].id, "b");
        // Both lists agree on "payco mandate" so it leads, and nothing is listed twice.
        let q = fake_vector("payco mandate");
        let hits = hybrid(
            &conn,
            "payco mandate",
            &f(),
            Some((MOCK_MODEL, &q)),
            1_000,
        )
        .unwrap();
        assert_eq!(hits[0].id, "a");
        let mut ids: Vec<_> = hits.iter().map(|h| h.id.clone()).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), hits.len());
    }

    #[test]
    fn without_a_vector_it_is_keyword_search_and_filters_apply_to_both_lists() {
        let conn = db();
        let hits = hybrid(&conn, "billing", &f(), None, 1_000).unwrap();
        assert_eq!(hits.len(), 1);
        let q = fake_vector("billing currency");
        let only_prs = Filters {
            kinds: vec!["pr".into()],
            ..f()
        };
        let hits = hybrid(&conn, "billing", &only_prs, Some((MOCK_MODEL, &q)), 1_000).unwrap();
        assert!(hits.iter().all(|h| h.kind == "pr"));
        let late = Filters {
            since: Some(250),
            ..f()
        };
        let hits = hybrid(&conn, "billing", &late, Some((MOCK_MODEL, &q)), 1_000).unwrap();
        assert!(hits.iter().all(|h| h.ts >= 250));
    }

    #[test]
    fn vectors_of_another_model_are_ignored() {
        let conn = db();
        let q = fake_vector("clipboard grid");
        let hits = hybrid(&conn, "zzzz", &f(), Some(("other-model", &q)), 1_000).unwrap();
        assert!(hits.is_empty());
    }
}
