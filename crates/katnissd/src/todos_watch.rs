//! Keeps `Katniss/Todos.md` and the database in step within seconds (PLAN A7.3): a tick in Obsidian reaches the
//! database, and a change made in Katniss or the CLI reaches the file. One thread looks once a second at two
//! cheap signatures (the file's modification time, a digest of the todos table) and runs one
//! `katniss_vault::todos::cycle` when either moved. It is the only writer of that note.

use std::sync::Arc;
use std::time::Duration;

use katniss_vault::notes::Ctx;
use katniss_vault::Vault;
use rusqlite::Connection;

use crate::state::{now, Daemon};

const NOTE_REL: &str = "Todos.md";

fn db_signature(conn: &Connection) -> rusqlite::Result<(i64, i64, i64)> {
    conn.query_row(
        "SELECT count(*), COALESCE(max(updated_at), 0), COALESCE(sum(CASE status WHEN 'done' THEN id ELSE 0 END), 0) FROM todos",
        [],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )
}

fn file_signature(vault: &Vault, root: &str) -> Option<std::time::SystemTime> {
    let path = vault
        .find_by_id(katniss_vault::todos::NOTE_ID)
        .unwrap_or_else(|| vault.root.join(root).join(NOTE_REL));
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

pub fn spawn(d: Arc<Daemon>) {
    if !d.config.vault.enabled {
        return;
    }
    std::thread::spawn(move || {
        let mut conn: Option<Connection> = None;
        let mut last: Option<((i64, i64, i64), Option<std::time::SystemTime>)> = None;
        loop {
            std::thread::sleep(Duration::from_secs(1));
            let vault = Vault::new(d.paths.expand(&d.config.vault.path));
            if !vault.available() {
                continue;
            }
            if conn.is_none() {
                conn = katniss_core::db::open(&d.paths.db_file()).ok();
            }
            let Some(c) = conn.as_ref() else { continue };
            let Ok(db_sig) = db_signature(c) else {
                conn = None;
                continue;
            };
            let sig = (db_sig, file_signature(&vault, &d.config.vault.root));
            if last == Some(sig) {
                continue;
            }
            let ctx = Ctx {
                conn: c,
                clock: &d.clock,
                root: &d.config.vault.root,
                daybook_dir: &d.config.vault.daybook_dir,
            };
            match katniss_vault::todos::cycle(&ctx, &vault, now()) {
                Ok((rb, _)) => {
                    if rb.done + rb.reopened + rb.added > 0 {
                        eprintln!(
                            "katnissd: Todos.md: {} ticked, {} unticked, {} added",
                            rb.done, rb.reopened, rb.added
                        );
                    }
                }
                Err(e) => eprintln!("katnissd: Todos.md: {e}"),
            }
            // What the cycle itself changed (its write, a todo it added) is now the baseline.
            last = db_signature(c)
                .ok()
                .map(|s| (s, file_signature(&vault, &d.config.vault.root)));
        }
    });
}
