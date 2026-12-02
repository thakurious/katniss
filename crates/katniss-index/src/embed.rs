//! Vectors for the search index (PLAN §1.8, D10): every chunk without a vector is embedded by Katniss's
//! `embed_texts` (purpose `document`) and stored as fp16 in `chunk_vecs` with the model's name. When the
//! model's name changes, every old vector is dropped and made again. Safe to run as often as wanted: a run
//! with nothing pending sends nothing.

use katniss_panel_link::{Error, Link, Purpose, MAX_TEXTS};
use rusqlite::{params, Connection};

/// `meta` key holding the model the stored vectors came from.
const MODEL_KEY: &str = "embed.model";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Stats {
    pub embedded: usize,
    /// Chunks still without a vector after this run.
    pub pending: usize,
}

#[derive(Debug)]
pub enum EmbedError {
    Db(rusqlite::Error),
    Katniss(Error),
}

impl From<rusqlite::Error> for EmbedError {
    fn from(e: rusqlite::Error) -> Self {
        Self::Db(e)
    }
}

impl From<Error> for EmbedError {
    fn from(e: Error) -> Self {
        Self::Katniss(e)
    }
}

/// The query's vector and the model that made it, or `None` when Katniss isn't running or ready (the
/// caller then searches by keyword only). Short timeouts: a search must never wait for the model.
pub fn query_vector(text: &str, timeout: std::time::Duration) -> Option<(String, Vec<f32>)> {
    let mut link = Link::connect(&katniss_panel_link::socket_path(), timeout).ok()?;
    let done = link.embed(&[text.to_string()], Purpose::Query).ok()?;
    let v = katniss_panel_link::decode_f16(done.vectors.first()?);
    Some((done.model, v))
}

pub fn pending(conn: &Connection) -> rusqlite::Result<usize> {
    conn.query_row(
        "SELECT count(*) FROM chunks c LEFT JOIN chunk_vecs v ON v.chunk_id = c.id WHERE v.chunk_id IS NULL",
        [],
        |r| r.get::<_, i64>(0).map(|n| n as usize),
    )
}

/// Embeds up to `max_batches` batches of 64 chunks, newest first (what was just worked on is what is
/// asked about). `should_stop` is checked between batches.
pub fn sync(
    conn: &Connection,
    link: &mut Link,
    max_batches: usize,
    should_stop: impl Fn() -> bool,
) -> Result<Stats, EmbedError> {
    let mut stats = Stats::default();
    for _ in 0..max_batches {
        if should_stop() {
            break;
        }
        let batch: Vec<(i64, String)> = {
            let mut s = conn.prepare(
                "SELECT c.id, c.title || char(10) || c.text FROM chunks c
                 LEFT JOIN chunk_vecs v ON v.chunk_id = c.id
                 WHERE v.chunk_id IS NULL ORDER BY c.ts DESC, c.id DESC LIMIT ?1",
            )?;
            let rows = s
                .query_map([MAX_TEXTS as i64], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<_, _>>()?;
            rows
        };
        if batch.is_empty() {
            break;
        }
        let texts: Vec<String> = batch.iter().map(|(_, t)| t.clone()).collect();
        let done = link.embed(&texts, Purpose::Document)?;
        let tx =
            rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Immediate)?;
        let known: Option<String> = tx
            .query_row("SELECT value FROM meta WHERE key=?1", [MODEL_KEY], |r| {
                r.get(0)
            })
            .ok();
        if known.as_deref().is_some_and(|m| m != done.model) {
            // A different model: its vectors can't be compared with the old ones.
            tx.execute(
                "DELETE FROM chunk_vecs WHERE model IS NOT ?1",
                [&done.model],
            )?;
        }
        tx.execute(
            "INSERT INTO meta(key, value) VALUES(?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            params![MODEL_KEY, done.model],
        )?;
        for ((id, _), vec) in batch.iter().zip(&done.vectors) {
            tx.execute(
                "INSERT OR REPLACE INTO chunk_vecs(chunk_id, vec, model) VALUES(?1, ?2, ?3)",
                params![id, vec, done.model],
            )?;
        }
        tx.commit()?;
        stats.embedded += batch.len();
    }
    stats.pending = pending(conn)?;
    Ok(stats)
}

#[cfg(test)]
mod tests {
    use super::*;
    use katniss_panel_link::mock::MockPanel;
    use std::time::Duration;

    fn scratch(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("katniss-embed-{name}-{}", std::process::id()))
    }

    fn db(n: usize) -> Connection {
        let conn = katniss_core::db::open_in_memory().unwrap();
        for i in 0..n {
            conn.execute(
                "INSERT INTO chunks(entity_type, entity_id, ts, title, text, hash) VALUES('session', ?1, ?2, 't', ?3, 'h')",
                params![format!("s{i}"), i as i64, format!("chunk number {i} about payco")],
            )
            .unwrap();
        }
        conn
    }

    #[test]
    fn every_chunk_gets_a_vector_in_batches_of_64_and_a_second_run_sends_nothing() {
        let dir = scratch("batches");
        let panel = MockPanel::start(&dir);
        let mut link = Link::connect(&panel.path, Duration::from_secs(5)).unwrap();
        let conn = db(150);
        let s = sync(&conn, &mut link, 10, || false).unwrap();
        assert_eq!((s.embedded, s.pending), (150, 0));
        assert_eq!(panel.embed_calls(), 3);
        let again = sync(&conn, &mut link, 10, || false).unwrap();
        assert_eq!((again.embedded, again.pending), (0, 0));
        assert_eq!(panel.embed_calls(), 3);
        let model: String = conn
            .query_row("SELECT DISTINCT model FROM chunk_vecs", [], |r| r.get(0))
            .unwrap();
        assert_eq!(model, katniss_panel_link::mock::MOCK_MODEL);
        let len: i64 = conn
            .query_row("SELECT DISTINCT length(vec) FROM chunk_vecs", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(len as usize, katniss_panel_link::mock::MOCK_DIM * 2);
    }

    #[test]
    fn a_batch_limit_leaves_the_rest_pending_and_newest_chunks_go_first() {
        let dir = scratch("limit");
        let panel = MockPanel::start(&dir);
        let mut link = Link::connect(&panel.path, Duration::from_secs(5)).unwrap();
        let conn = db(100);
        let s = sync(&conn, &mut link, 1, || false).unwrap();
        assert_eq!((s.embedded, s.pending), (64, 36));
        let oldest_has_vec: i64 = conn
            .query_row(
                "SELECT count(*) FROM chunk_vecs v JOIN chunks c ON c.id=v.chunk_id WHERE c.ts < 36",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(oldest_has_vec, 0);
    }

    #[test]
    fn a_new_model_makes_every_vector_again() {
        let dir = scratch("model");
        let panel = MockPanel::start(&dir);
        let mut link = Link::connect(&panel.path, Duration::from_secs(5)).unwrap();
        let conn = db(10);
        sync(&conn, &mut link, 5, || false).unwrap();
        panel.set_model("mock-embedder-2");
        // Something new to embed makes the run see the new model name.
        conn.execute(
            "INSERT INTO chunks(entity_type, entity_id, ts, title, text, hash) VALUES('pr','p1',99,'t','new','h')",
            [],
        )
        .unwrap();
        sync(&conn, &mut link, 5, || false).unwrap();
        // Old vectors were dropped and, being pending again, made with the new model on the next run.
        sync(&conn, &mut link, 5, || false).unwrap();
        let models: Vec<String> = conn
            .prepare("SELECT DISTINCT model FROM chunk_vecs")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(models, vec!["mock-embedder-2".to_string()]);
        assert_eq!(pending(&conn).unwrap(), 0);
    }

    #[test]
    fn not_ready_is_reported_and_nothing_is_stored() {
        let dir = scratch("notready");
        let panel = MockPanel::start(&dir);
        panel.fail_embeds(1);
        let mut link = Link::connect(&panel.path, Duration::from_secs(5)).unwrap();
        let conn = db(3);
        match sync(&conn, &mut link, 5, || false) {
            Err(EmbedError::Katniss(Error::NotReady { .. })) => {}
            other => panic!("{other:?}"),
        }
        assert_eq!(pending(&conn).unwrap(), 3);
        assert_eq!(sync(&conn, &mut link, 5, || false).unwrap().pending, 0);
    }
}
