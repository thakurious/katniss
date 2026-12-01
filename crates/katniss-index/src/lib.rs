//! The search index (PLAN §1.8, A3.5): every session, commit and PR becomes chunks of at most 1 200
//! characters (150 of overlap) in `chunks`, searchable through the FTS5 table `chunks_fts`. Text is
//! redacted before it is stored (§1.6). Vectors from Katniss's `embed_texts` join in A5; until then
//! search is keyword-only, and `sync` is the only writer, so it is safe to run as often as wanted.

pub mod chunk;
pub mod docs;
pub mod embed;
pub mod question;
pub mod search;
pub mod sync;

pub use search::{hybrid, recent, search, Filters, Hit};
pub use sync::{sync, sync_with, Stats};
