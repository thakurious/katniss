//! What Trowel's Meetings view draws (PLAN A6.9): rows by day, the actions for each state, and the
//! preview. Pure functions over the JSON the daemon's `meeting_*` ops return.

use serde_json::{json, Value};

use crate::trowel_ext::day_label;

fn processing(state: &str) -> bool {
    matches!(
        state,
        "queued" | "transcribing" | "cleaning" | "summarizing" | "stopping" | "recording"
    )
}

/// The state in the words a person uses, with progress when there is some.
pub fn state_text(m: &Value) -> String {
    let pct = m["progress"]
        .as_f64()
        .map(|p| format!(" {:.0} %", p * 100.0))
        .unwrap_or_default();
    match m["state"].as_str().unwrap_or("") {
        "recording" => "Recording".into(),
        "stopping" => "Saving the recording".into(),
        "queued" => "Waiting to be transcribed".into(),
        "transcribing" => format!("Transcribing{pct}"),
        "cleaning" => "Cleaning up the words".into(),
        "summarizing" => "Writing the notes".into(),
        "failed" => format!(
            "Stopped at {}",
            m["failed_step"].as_str().unwrap_or("a step")
        ),
        "done" => "Notes ready".into(),
        other => other.to_string(),
    }
}

/// Which chip a meeting is counted in: `all`, `processing` or `failed`.
pub fn in_chip(m: &Value, chip: &str) -> bool {
    let state = m["state"].as_str().unwrap_or("");
    match chip {
        "processing" => processing(state),
        "failed" => state == "failed",
        _ => true,
    }
}

pub fn counts(items: &[Value]) -> Value {
    let n = |c: &str| items.iter().filter(|m| in_chip(m, c)).count();
    json!({"all": n("all"), "processing": n("processing"), "failed": n("failed")})
}

fn minutes(m: &Value) -> String {
    match m["minutes"].as_i64().unwrap_or(0) {
        0 => "under a minute".into(),
        1 => "1 min".into(),
        n if n >= 60 => format!("{} h {:02} min", n / 60, n % 60),
        n => format!("{n} min"),
    }
}

fn actions(m: &Value) -> Vec<Value> {
    let state = m["state"].as_str().unwrap_or("");
    let mut a = Vec::new();
    match state {
        "done" => {
            if m["note"].is_string() {
                a.push(
                    json!({"id": "open", "label": "Open the notes in Obsidian", "keys": "enter"}),
                );
            }
            a.push(
                json!({"id": "resummarize", "label": "Write the notes again", "keys": "ctrl+2"}),
            );
            if m["audio_deleted"] != json!(true) {
                a.push(json!({"id": "delete-audio", "label": "Delete the recording, keep the notes", "keys": "ctrl+3"}));
            }
            a.push(json!({"id": "copy", "label": "Copy the summary"}));
        }
        "failed" => {
            a.push(json!({"id": "retry", "label": "Try again", "keys": "enter"}));
            if m["failed_step"] == "transcribing" {
                a.push(json!({"id": "retry-now", "label": "Try again now, even on battery", "keys": "ctrl+2"}));
            }
        }
        "queued" => {
            a.push(json!({"id": "retry-now", "label": "Transcribe now, even on battery", "keys": "enter"}));
        }
        _ => {}
    }
    if !processing(state) || state == "queued" {
        a.push(json!({"id": "forget", "label": "Forget this meeting", "keys": "ctrl+delete"}));
    }
    a
}

pub fn meeting_row(m: &Value, today: &str) -> Value {
    let state = m["state"].as_str().unwrap_or("");
    let mut chips: Vec<Value> = Vec::new();
    match state {
        "done" => {
            if let Some(n) = m["todos"].as_i64().filter(|n| *n > 0) {
                chips.push(json!({"text": format!("{n} todo{}", if n == 1 { "" } else { "s" }), "tone": "blue"}));
            }
            chips.push(json!({"text": minutes(m), "tone": "muted"}));
        }
        "failed" => chips.push(json!({"text": state_text(m), "tone": "warn"})),
        _ => chips.push(json!({"text": state_text(m), "tone": "accent"})),
    }
    let with = m["attendees"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", ")
        })
        .filter(|s| !s.is_empty());
    let started = m["started_at"].as_i64().unwrap_or(0);
    let at = chrono::DateTime::from_timestamp(started, 0)
        .map(|t| t.with_timezone(&chrono::Local).format("%H:%M").to_string())
        .unwrap_or_default();
    let subtitle = match with {
        Some(w) => format!("{at} · with {w}"),
        None => at,
    };
    json!({
        "id": format!("mt|{}", m["id"].as_str().unwrap_or("")),
        "title": m["title"].as_str().filter(|t| !t.is_empty()).unwrap_or("Meeting"),
        "subtitle": subtitle,
        "icon": if state == "failed" { "audio" } else if state == "done" { "checkcircle" } else { "audio" },
        "group": day_label(m["day"].as_str().unwrap_or(""), today),
        "accessories": chips,
        "actions": actions(m),
    })
}

/// The preview: a properties block, then the notes and transcript the daemon wrote as Markdown.
pub fn meeting_preview(m: &Value, markdown: &str) -> Value {
    let mut props = vec![
        json!({"label": "When", "value": format!("{} · {}", m["day"].as_str().unwrap_or(""), minutes(m))}),
        json!({"label": "State", "value": state_text(m),
               "tone": match m["state"].as_str().unwrap_or("") { "failed" => "warn", "done" => "ok", _ => "accent" }}),
    ];
    if let Some(a) = m["attendees"].as_array().filter(|a| !a.is_empty()) {
        props.push(json!({"label": "With", "value": a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")}));
    }
    if let Some(l) = m["language"].as_str() {
        props.push(json!({"label": "Language", "value": l}));
    }
    if let Some(n) = m["todos"].as_i64().filter(|n| *n > 0) {
        props.push(
            json!({"label": "Todos", "value": format!("{n} added to your list"), "tone": "blue"}),
        );
    }
    if m["audio_deleted"] == json!(true) {
        props.push(json!({"label": "Recording", "value": "deleted", "tone": "muted"}));
    }
    json!({"type": "markdown", "title": m["title"].as_str().unwrap_or("Meeting"),
           "properties": props, "markdown": markdown})
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(v: Value) -> Value {
        let mut base = json!({"id": "m1", "title": "Weekly sync", "started_at": 1_795_600_000, "day": "2026-11-24",
                              "minutes": 38, "state": "done", "attendees": ["Ronan"], "todos": 3,
                              "note": "Almanac/Meetings/x.md", "audio_deleted": false});
        for (k, val) in v.as_object().unwrap() {
            base[k] = val.clone();
        }
        base
    }

    #[test]
    fn a_finished_meeting_shows_todos_and_length_and_opens_its_notes() {
        let r = meeting_row(&m(json!({})), "2026-11-24");
        assert_eq!(
            (r["id"].as_str(), r["title"].as_str(), r["group"].as_str()),
            (Some("mt|m1"), Some("Weekly sync"), Some("Today"))
        );
        assert_eq!(
            r["accessories"],
            json!([{"text": "3 todos", "tone": "blue"}, {"text": "38 min", "tone": "muted"}])
        );
        assert_eq!(r["actions"][0]["id"], "open");
        assert_eq!(r["actions"][0]["keys"], "enter");
        let ids: Vec<&str> = r["actions"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|a| a["id"].as_str())
            .collect();
        assert_eq!(
            ids,
            ["open", "resummarize", "delete-audio", "copy", "forget"]
        );
        assert!(r["subtitle"].as_str().unwrap().contains("with Ronan"));
    }

    #[test]
    fn a_meeting_in_progress_says_where_it_is_and_cannot_be_forgotten_mid_step() {
        let r = meeting_row(
            &m(json!({"state": "transcribing", "progress": 0.42, "todos": 0, "note": null})),
            "2026-11-24",
        );
        assert_eq!(
            r["accessories"],
            json!([{"text": "Transcribing 42 %", "tone": "accent"}])
        );
        assert_eq!(r["actions"], json!([]));
        let q = meeting_row(&m(json!({"state": "queued", "note": null})), "2026-11-24");
        assert_eq!(q["actions"][0]["id"], "retry-now");
        assert_eq!(q["accessories"][0]["text"], "Waiting to be transcribed");
    }

    #[test]
    fn a_failed_meeting_offers_to_try_again_and_names_the_step() {
        let r = meeting_row(
            &m(json!({"state": "failed", "failed_step": "transcribing", "note": null})),
            "2026-11-25",
        );
        assert_eq!(
            r["accessories"],
            json!([{"text": "Stopped at transcribing", "tone": "warn"}])
        );
        assert_eq!(r["group"], "Yesterday");
        let ids: Vec<&str> = r["actions"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|a| a["id"].as_str())
            .collect();
        assert_eq!(ids, ["retry", "retry-now", "forget"]);
        let notes = meeting_row(
            &m(json!({"state": "failed", "failed_step": "summarizing", "note": null})),
            "2026-11-24",
        );
        assert!(!notes["actions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["id"] == "retry-now"));
    }

    #[test]
    fn chips_and_counts_follow_state() {
        let items = vec![
            m(json!({})),
            m(json!({"state": "cleaning"})),
            m(json!({"state": "failed"})),
        ];
        assert_eq!(
            counts(&items),
            json!({"all": 3, "processing": 1, "failed": 1})
        );
        assert!(in_chip(&items[1], "processing") && !in_chip(&items[0], "processing"));
    }

    #[test]
    fn the_preview_leads_with_properties() {
        let p = meeting_preview(
            &m(json!({"language": "en", "audio_deleted": true})),
            "## Summary\n- x",
        );
        assert_eq!(p["title"], "Weekly sync");
        let labels: Vec<&str> = p["properties"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|x| x["label"].as_str())
            .collect();
        assert_eq!(
            labels,
            ["When", "State", "With", "Language", "Todos", "Recording"]
        );
        assert_eq!(p["markdown"], "## Summary\n- x");
        assert_eq!(p["properties"][1]["tone"], "ok");
    }
}
