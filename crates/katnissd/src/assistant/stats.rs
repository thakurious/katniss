//! How she sounds, in numbers (stage 0 of `docs/research/making-katniss-sound-human`): computed from what she said
//! (`assistant_lines`) and her turns' timings (`assistant_turns.timing`), with no model. `assistant_stats` answers with
//! these; `katniss assistant stats` prints them; the live evaluation reports them before and after a change.
//!
//! - **Openings**: the first three words of the first line she said in a turn. distinct-1 / distinct-2 are the unique
//!   words / word pairs over all openings; the repeat share is the share of turns whose opening is one of the ten turns'
//!   before it; the top-5 share is how much of all turns the five most common openings cover.
//! - **Ack rate**: turns with an acknowledgement said, over turns that went to the model.
//! - **Timings** from key-up (or the typed request): first sound (an earcon or a word), first word, first content (her
//!   own words or a result, not an acknowledgement), the reply's first sound, the turn's end. Silence while working is the
//!   longest stretch with nothing playing between key-up and the reply's first sound.
//! - **Model**: requests and seconds per turn (S2's target ≤ 2 and ≤ 3 s), input tokens.

use std::collections::HashMap;

use rusqlite::Connection;
use serde_json::{json, Value};

use super::mouth::slot;

/// The first three words, lowercased, letters, digits and apostrophes only.
pub fn opening(text: &str) -> String {
    text.split_whitespace()
        .map(|w| {
            w.chars()
                .filter(|c| c.is_alphanumeric() || *c == '\'' || *c == '\u{2019}')
                .collect::<String>()
                .to_lowercase()
                .replace('\u{2019}', "'")
        })
        .filter(|w| !w.is_empty())
        .take(3)
        .collect::<Vec<_>>()
        .join(" ")
}

/// Which turns: these conversations, or every turn since a time.
#[derive(Debug, Clone, Default)]
pub struct Filter {
    pub conversations: Vec<i64>,
    pub since: i64,
}

#[derive(Debug, Clone)]
struct LineRow {
    slot: String,
    text: String,
    opening: String,
    start_ms: Option<i64>,
    end_ms: Option<i64>,
    outcome: String,
}

#[derive(Debug, Clone, Default)]
struct TurnRow {
    conversation: i64,
    n: i64,
    timing: Value,
    model_turns: Option<i64>,
    ms: Option<i64>,
    lines: Vec<LineRow>,
}

fn pct(v: &[f64], p: f64) -> Option<f64> {
    if v.is_empty() {
        return None;
    }
    let mut s = v.to_vec();
    s.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let i = ((s.len() - 1) as f64 * p).round() as usize;
    Some(s[i.min(s.len() - 1)])
}

fn mean(v: &[f64]) -> Option<f64> {
    (!v.is_empty()).then(|| v.iter().sum::<f64>() / v.len() as f64)
}

fn summary(v: &[f64]) -> Value {
    json!({"n": v.len(), "mean": mean(v).map(r1), "p50": pct(v, 0.5).map(r1), "p90": pct(v, 0.9).map(r1),
           "max": v.iter().cloned().fold(None, |m: Option<f64>, x| Some(m.map_or(x, |m| m.max(x)))).map(r1)})
}

fn r1(x: f64) -> f64 {
    (x * 10.0).round() / 10.0
}

fn r3(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}

fn load(conn: &Connection, f: &Filter) -> Vec<TurnRow> {
    let (sql, args): (String, Vec<i64>) = if f.conversations.is_empty() {
        (
            "SELECT conversation, n, timing, model_turns, ms FROM assistant_turns WHERE at >= ?1 ORDER BY at, conversation, n"
                .into(),
            vec![f.since],
        )
    } else {
        let marks = vec!["?"; f.conversations.len()].join(",");
        (
            format!("SELECT conversation, n, timing, model_turns, ms FROM assistant_turns WHERE conversation IN ({marks}) ORDER BY at, conversation, n"),
            f.conversations.clone(),
        )
    };
    let mut turns: Vec<TurnRow> = conn
        .prepare(&sql)
        .and_then(|mut st| {
            st.query_map(rusqlite::params_from_iter(args.iter()), |r| {
                Ok(TurnRow {
                    conversation: r.get(0)?,
                    n: r.get(1)?,
                    timing: serde_json::from_str(&r.get::<_, String>(2)?).unwrap_or(json!({})),
                    model_turns: r.get(3)?,
                    ms: r.get(4)?,
                    lines: Vec::new(),
                })
            })?
            .collect()
        })
        .unwrap_or_default();
    let mut index: HashMap<(i64, i64), usize> = HashMap::new();
    for (i, t) in turns.iter().enumerate() {
        index.insert((t.conversation, t.n), i);
    }
    let convs: Vec<i64> = {
        let mut c: Vec<i64> = turns.iter().map(|t| t.conversation).collect();
        c.sort_unstable();
        c.dedup();
        c
    };
    for conv in convs {
        let rows: Vec<(i64, LineRow)> = conn
            .prepare(
                "SELECT turn, slot, text, opening, start_ms, end_ms, outcome FROM assistant_lines
                 WHERE conversation = ?1 ORDER BY id",
            )
            .and_then(|mut st| {
                st.query_map([conv], |r| {
                    Ok((
                        r.get(0)?,
                        LineRow {
                            slot: r.get(1)?,
                            text: r.get(2)?,
                            opening: r.get(3)?,
                            start_ms: r.get(4)?,
                            end_ms: r.get(5)?,
                            outcome: r.get(6)?,
                        },
                    ))
                })?
                .collect()
            })
            .unwrap_or_default();
        for (turn, l) in rows {
            if let Some(&i) = index.get(&(conv, turn)) {
                turns[i].lines.push(l);
            }
        }
    }
    turns
}

/// What one turn sounded like, as the numbers need it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TurnSound {
    pub opening: Option<String>,
    pub ack: bool,
    pub first_sound_ms: Option<i64>,
    pub first_word_ms: Option<i64>,
    pub first_content_ms: Option<i64>,
    pub reply_ms: Option<i64>,
    pub longest_silence_ms: Option<i64>,
    pub spoken_chars: usize,
    pub lines_said: usize,
}

fn content(slot_name: &str) -> bool {
    matches!(
        slot_name,
        slot::STEP | slot::PARTIAL | slot::REPLY | slot::QUESTION | slot::CONFIRM | slot::ERROR
    )
}

fn final_slot(slot_name: &str) -> bool {
    matches!(
        slot_name,
        slot::REPLY | slot::QUESTION | slot::CONFIRM | slot::ERROR
    )
}

fn sound_of(lines: &[LineRow]) -> TurnSound {
    let mut said: Vec<&LineRow> = lines
        .iter()
        .filter(|l| l.start_ms.is_some() && matches!(l.outcome.as_str(), "said" | "stopped"))
        .collect();
    said.sort_by_key(|l| l.start_ms);
    let words: Vec<&&LineRow> = said.iter().filter(|l| l.slot != slot::EARCON).collect();
    let reply_ms = words
        .iter()
        .find(|l| final_slot(&l.slot))
        .and_then(|l| l.start_ms);
    // Silence while working: from key-up to the reply's first sound (or the last line, when the reply wasn't said).
    let until = reply_ms.or_else(|| said.last().and_then(|l| l.start_ms));
    let longest = until.map(|until| {
        let mut covered = 0i64;
        let mut longest = 0i64;
        for l in &said {
            let s = l.start_ms.unwrap_or(0);
            if s > until {
                break;
            }
            longest = longest.max(s - covered);
            covered = covered.max(l.end_ms.unwrap_or(s));
        }
        longest
    });
    TurnSound {
        opening: words.first().map(|l| l.opening.clone()),
        ack: words.iter().any(|l| l.slot == slot::ACK),
        first_sound_ms: said.first().and_then(|l| l.start_ms),
        first_word_ms: words.first().and_then(|l| l.start_ms),
        first_content_ms: words
            .iter()
            .find(|l| content(&l.slot))
            .and_then(|l| l.start_ms),
        reply_ms,
        longest_silence_ms: longest,
        spoken_chars: words.iter().map(|l| l.text.chars().count()).sum(),
        lines_said: words.len(),
    }
}

/// distinct-n over a list of openings: unique n-grams over all n-grams (n-grams stay inside one opening).
pub fn distinct(openings: &[String], n: usize) -> Option<f64> {
    let mut all = 0usize;
    let mut uniq = std::collections::HashSet::new();
    for o in openings {
        let w: Vec<&str> = o.split_whitespace().collect();
        if w.len() < n {
            continue;
        }
        for g in w.windows(n) {
            all += 1;
            uniq.insert(g.join(" "));
        }
    }
    (all > 0).then(|| uniq.len() as f64 / all as f64)
}

/// The share of items equal to one of the `window` items before them.
pub fn repeat_share(items: &[String], window: usize) -> Option<f64> {
    if items.is_empty() {
        return None;
    }
    let hits = items
        .iter()
        .enumerate()
        .filter(|(i, o)| items[i.saturating_sub(window)..*i].contains(o))
        .count();
    Some(hits as f64 / items.len() as f64)
}

/// The share of items covered by the `k` most common ones, with those ones.
pub fn top_share(items: &[String], k: usize) -> (Option<f64>, Vec<(String, usize)>) {
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for o in items {
        *counts.entry(o.as_str()).or_default() += 1;
    }
    let mut v: Vec<(String, usize)> = counts
        .into_iter()
        .map(|(k, n)| (k.to_string(), n))
        .collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    v.truncate(k);
    let covered: usize = v.iter().map(|x| x.1).sum();
    (
        (!items.is_empty()).then(|| covered as f64 / items.len() as f64),
        v,
    )
}

/// The numbers for the turns `f` picks.
pub fn compute(conn: &Connection, f: &Filter) -> Value {
    let turns = load(conn, f);
    let sounds: Vec<TurnSound> = turns.iter().map(|t| sound_of(&t.lines)).collect();
    let openings: Vec<String> = sounds.iter().filter_map(|s| s.opening.clone()).collect();
    let line_openings: Vec<String> = turns
        .iter()
        .flat_map(|t| t.lines.iter())
        .filter(|l| l.outcome == "said" && l.slot != slot::EARCON && !l.opening.is_empty())
        .map(|l| l.opening.clone())
        .collect();
    let requests = |t: &TurnRow| t.timing["requests"].as_i64().or(t.model_turns).unwrap_or(0);
    let model_turns: Vec<usize> = (0..turns.len())
        .filter(|&i| requests(&turns[i]) > 0)
        .collect();
    let acked = model_turns.iter().filter(|&&i| sounds[i].ack).count();
    let ms = |f: &dyn Fn(&TurnSound) -> Option<i64>| -> Vec<f64> {
        sounds.iter().filter_map(f).map(|x| x as f64).collect()
    };
    let line_chars: Vec<f64> = turns
        .iter()
        .flat_map(|t| t.lines.iter())
        .filter(|l| l.outcome == "said" && l.slot != slot::EARCON)
        .map(|l| l.text.chars().count() as f64)
        .collect();
    let reply_chars: Vec<f64> = turns
        .iter()
        .flat_map(|t| t.lines.iter())
        .filter(|l| final_slot(&l.slot) && !l.text.is_empty())
        .map(|l| l.text.chars().count() as f64)
        .collect();
    let reqs: Vec<f64> = model_turns
        .iter()
        .map(|&i| requests(&turns[i]) as f64)
        .collect();
    let turn_secs: Vec<f64> = model_turns
        .iter()
        .filter_map(|&i| {
            let t = &turns[i];
            t.timing["outcome_ms"]
                .as_i64()
                .or(t.ms)
                .map(|m| m as f64 / 1000.0)
        })
        .collect();
    let model_secs: Vec<f64> = model_turns
        .iter()
        .filter_map(|&i| {
            turns[i].timing["model_ms"]
                .as_i64()
                .map(|m| m as f64 / 1000.0)
        })
        .collect();
    let tokens: Vec<f64> = model_turns
        .iter()
        .filter_map(|&i| turns[i].timing["input_tokens"].as_i64().map(|m| m as f64))
        .collect();
    let (top5, top) = top_share(&openings, 5);
    let longest = ms(&|s| s.longest_silence_ms);
    let silences_over = longest.iter().filter(|&&x| x > 3500.0).count();
    let n = turns.len();
    let rate = (!model_turns.is_empty()).then(|| acked as f64 / model_turns.len() as f64);
    let rep = repeat_share(&openings, 10);
    let said = if n == 0 {
        "I have no turns to measure yet.".to_string()
    } else {
        format!(
            "{n} turns. {} of them opened the way one of the ten before did; I acknowledged {} of the turns that needed thinking.",
            rep.map_or("none".into(), |r| format!("{:.0} %", r * 100.0)),
            rate.map_or("none".into(), |r| format!("{:.0} %", r * 100.0)),
        )
    };
    json!({
        "turns": n,
        "model_turns": model_turns.len(),
        "openings": {
            "count": openings.len(),
            "distinct_1": distinct(&openings, 1).map(r3),
            "distinct_2": distinct(&openings, 2).map(r3),
            "repeat_share_last10": rep.map(r3),
            "top5_share": top5.map(r3),
            "top": top.iter().map(|(o, c)| json!({"opening": o, "count": c})).collect::<Vec<_>>(),
        },
        "lines": {
            "count": line_openings.len(),
            "distinct_1": distinct(&line_openings, 1).map(r3),
            "distinct_2": distinct(&line_openings, 2).map(r3),
            "repeat_share_last10": repeat_share(&line_openings, 10).map(r3),
            "mean_chars": mean(&line_chars).map(r1),
            "reply_chars": summary(&reply_chars),
        },
        "ack_rate": rate.map(r3),
        "ms": {
            "first_sound": summary(&ms(&|s| s.first_sound_ms)),
            "first_word": summary(&ms(&|s| s.first_word_ms)),
            "first_content": summary(&ms(&|s| s.first_content_ms)),
            "reply": summary(&ms(&|s| s.reply_ms)),
            "longest_silence": summary(&longest),
        },
        "silences_over_3500ms": silences_over,
        "model": {
            "requests_per_turn": summary(&reqs),
            "requests_total": reqs.iter().sum::<f64>(),
            "turn_secs": summary(&turn_secs),
            "model_secs": summary(&model_secs),
            "input_tokens": summary(&tokens),
        },
        "said": said,
    })
}

/// The per-turn numbers, for a report's table.
pub fn per_turn(conn: &Connection, f: &Filter) -> Vec<Value> {
    load(conn, f)
        .iter()
        .map(|t| {
            let s = sound_of(&t.lines);
            json!({"conversation": t.conversation, "turn": t.n, "opening": s.opening, "ack": s.ack,
                   "first_sound_ms": s.first_sound_ms, "first_word_ms": s.first_word_ms,
                   "first_content_ms": s.first_content_ms, "reply_ms": s.reply_ms,
                   "longest_silence_ms": s.longest_silence_ms, "spoken_chars": s.spoken_chars,
                   "lines_said": s.lines_said, "timing": t.timing,
                   "lines": t.lines.iter().map(|l| json!({"slot": l.slot, "text": l.text, "start_ms": l.start_ms,
                        "end_ms": l.end_ms, "outcome": l.outcome})).collect::<Vec<_>>()})
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(slot_name: &str, text: &str, s: i64, e: i64) -> LineRow {
        LineRow {
            slot: slot_name.into(),
            text: text.into(),
            opening: opening(text),
            start_ms: Some(s),
            end_ms: Some(e),
            outcome: "said".into(),
        }
    }

    #[test]
    fn openings_repeat_and_spread_are_measured() {
        assert_eq!(opening("On it. Robin's DMs…"), "on it robin's");
        assert_eq!(opening("  Let’s see, what’s open?"), "let's see what's");
        let o: Vec<String> = ["on it", "on it", "one moment", "let me check", "on it"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(repeat_share(&o, 10), Some(0.4));
        let (share, top) = top_share(&o, 1);
        assert_eq!(share, Some(0.6));
        assert_eq!(top[0], ("on it".to_string(), 3));
        // words: on it on it one moment let me check on it = 11 words, 7 unique
        assert!((distinct(&o, 1).unwrap() - 7.0 / 11.0).abs() < 1e-9);
        // pairs: on it ×3, one moment, let me, me check = 6 pairs, 4 unique
        assert!((distinct(&o, 2).unwrap() - 4.0 / 6.0).abs() < 1e-9);
    }

    #[test]
    fn a_turn_s_timings_and_its_longest_silence() {
        let lines = vec![
            line(slot::EARCON, "", 40, 160),
            line(slot::ACK, "Jazer's DMs.", 300, 1100),
            line(slot::STEP, "Reading his messages from today.", 3200, 5000),
            line(slot::REPLY, "He sent two things.", 9000, 10500),
        ];
        let s = sound_of(&lines);
        assert_eq!(s.first_sound_ms, Some(40));
        assert_eq!(s.first_word_ms, Some(300));
        assert_eq!(s.first_content_ms, Some(3200));
        assert_eq!(s.reply_ms, Some(9000));
        assert_eq!(s.longest_silence_ms, Some(4000), "5.0 s → 9.0 s");
        assert!(s.ack);
        assert_eq!(s.opening.as_deref(), Some("jazer's dms"));
    }
}
