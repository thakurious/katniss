//! The host's "still working" lines while her turn runs long (stage 1 of `docs/research/making-katniss-sound-human`): the
//! model is busy with its own tool calls and can't speak, so the host keeps the person informed with a line that names no
//! tool, no product and no result. Several lines, a no-repeat history (`ack::History`).

use super::ack::History;

const STILL: &[&str] = &[
    "Still going.",
    "Still on it.",
    "Nearly there.",
    "Hang on.",
    "Almost.",
    "Still working.",
    "Still at it.",
    "Bear with me, still working.",
    "Still busy with it.",
    "Just a bit longer.",
    "Still looking.",
    "Hold on, still going.",
    "Not much longer.",
    "Still pulling it together.",
    "Sorry, still working.",
    "Still digging.",
    "Coming along.",
    "Give me a little longer.",
    "Still on the case.",
    "Getting there.",
    "Still checking.",
];

/// The "still going" lines.
pub fn still() -> Vec<String> {
    STILL.iter().map(|s| (*s).to_string()).collect()
}

/// One of `pool` not said lately in `family`.
pub fn pick(h: &mut History, family: &'static str, pool: &[String], roll: u64) -> Option<String> {
    h.pick(family, pool, roll)
}
