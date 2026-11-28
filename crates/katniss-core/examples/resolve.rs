//! `cargo run -p katniss-core --example resolve -- <db>`: one query per stdin line, its `resolve` candidates as one JSON
//! line each. Opens the database read-only, so it is safe on the live one while katnissd runs (the voice gate scorer,
//! `scripts/a17-voice-resolve.py`, uses it on the person's transcripts).
use std::io::BufRead;

fn main() {
    let db = std::env::args().nth(1).expect("the database path");
    let conn =
        rusqlite::Connection::open_with_flags(&db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .expect("open read-only");
    for line in std::io::stdin().lock().lines() {
        let q = line.expect("stdin");
        let found = match katniss_core::resolve::resolve(&conn, q.trim(), &[], 3) {
            Ok(f) => f,
            Err(e) => {
                eprintln!("{q}: {e}");
                Vec::new()
            }
        };
        let c: Vec<_> = found.iter().map(|c| c.to_json()).collect();
        println!("{}", serde_json::json!({"q": q, "candidates": c}));
    }
}
