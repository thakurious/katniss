//! While Katniss listens and speaks, the GPU is hers: the panel's file indexer (its embedding worker runs on the same
//! Arc GPU) is paused, with the reason `assistant` and a 45 s expiry renewed while she works, so indexing resumes by
//! itself 45 s after her last line and a pause the person made is never touched (`pause {reason, for_secs}`).
//! Measured 2026-11-29: with the indexer embedding, a 1 s chunk of her voice took 4.2 s to make and she stalled.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::json;

const HOLD_SECS: u64 = 45;
const RENEW: Duration = Duration::from_secs(15);

static LAST: Mutex<Option<Instant>> = Mutex::new(None);

/// She needs the GPU now (the key went down, a line of hers starts).
pub fn claim() {
    {
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        if last.is_some_and(|t| t.elapsed() < RENEW) {
            return;
        }
        *last = Some(Instant::now());
    }
    if cfg!(test) || std::env::var_os("KATNISS_NO_GPU_CLAIM").is_some() {
        return;
    }
    std::thread::spawn(|| {
        let path = katniss_panel_link::socket_path();
        let r =
            katniss_panel_link::Link::connect(&path, Duration::from_secs(3)).and_then(|mut l| {
                l.call(
                    "pause",
                    json!({"reason": "assistant", "for_secs": HOLD_SECS}),
                )
            });
        crate::trace::ev(
            "gpu",
            "indexer_paused",
            json!({"ok": r.is_ok(), "for_secs": HOLD_SECS,
                                                         "kept_persons_pause": r.as_ref().ok().map(|v| v["reason"] == "kept")}),
        );
    });
}
