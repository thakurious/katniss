//! What Trowel's Meetings view draws (PLAN A6.9): rows by day, the actions for each state, the preview, and the
//! review the person does after a meeting (who was there, a note about it, the tasks it found). Pure functions
//! over the JSON the daemon's `meeting_*` ops return.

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

fn names(m: &Value) -> Option<String> {
    m["attendees"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", ")
        })
        .filter(|s| !s.is_empty())
}

fn title_of(m: &Value) -> &str {
    m["title"]
        .as_str()
        .filter(|t| !t.is_empty())
        .unwrap_or("Meeting")
}

fn actions(m: &Value) -> Vec<Value> {
    let state = m["state"].as_str().unwrap_or("");
    let title = title_of(m);
    let mut a = Vec::new();
    match state {
        "done" => {
            if m["reviewed"] == json!(true) {
                if m["note"].is_string() {
                    a.push(json!({"id": "open", "label": "Open the notes in Obsidian", "keys": "enter"}));
                }
                a.push(json!({"id": "review", "label": "Edit names, note and tasks", "keys": "ctrl+e"}));
            } else {
                a.push(json!({"id": "review", "label": "Review: who was there, a note, the tasks", "keys": "enter"}));
                if m["note"].is_string() {
                    a.push(json!({"id": "open", "label": "Open the notes in Obsidian", "keys": "ctrl+enter"}));
                }
            }
            a.push(
                json!({"id": "resummarize", "label": "Write the notes again", "keys": "ctrl+2"}),
            );
            a.push(json!({"id": "copy", "label": "Copy the summary"}));
            if m["audio_deleted"] != json!(true) {
                a.push(json!({"id": "delete-audio", "label": "Delete the recording, keep the notes", "keys": "ctrl+3",
                    "style": "destructive",
                    "confirm": {"title": format!("Delete the recording of “{title}”?"),
                                "message": "The audio is deleted; the notes and transcript stay.",
                                "confirm_label": "Delete"}}));
            }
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
        a.push(json!({"id": "forget", "label": "Forget this meeting", "keys": "ctrl+delete",
            "style": "destructive",
            "confirm": {"title": format!("Forget “{title}”?"),
                        "message": "Its notes, transcript and recording are deleted. Todos you added from it stay.",
                        "confirm_label": "Forget"}}));
    }
    a
}

/// The state glyph: a green tick when the notes are ready, a progress ring while transcribing (when it knows how
/// far), a spinner while any other step runs, a red dot when it stopped.
pub fn state_glyph(m: &Value) -> Value {
    use crate::trowel_ext::glyph;
    match m["state"].as_str().unwrap_or("") {
        "done" => glyph("tick", "success"),
        "failed" => glyph("dot", "danger"),
        "recording" => glyph("dot", "accent"),
        "transcribing" if m["progress"].is_f64() => json!({"kind": "progress", "tone": "accent",
            "value": m["progress"].as_f64().unwrap_or(0.0).clamp(0.0, 1.0)}),
        _ => glyph("spinner", "accent"),
    }
}

/// `14:05`, the local time a meeting started.
fn started(m: &Value) -> String {
    chrono::DateTime::from_timestamp(m["started_at"].as_i64().unwrap_or(0), 0)
        .map(|t| t.with_timezone(&chrono::Local).format("%H:%M").to_string())
        .unwrap_or_default()
}

/// A meeting's row: the state glyph, the title, "14:05 · with Jazer" inline, and at most two tags, the most important
/// first: "Needs review" (accent) or what it found for you (blue), then how long it was; a step in progress or where
/// it stopped while it isn't done.
pub fn meeting_row(m: &Value, today: &str) -> Value {
    let state = m["state"].as_str().unwrap_or("");
    let mut chips: Vec<Value> = Vec::new();
    match state {
        "done" => {
            if m["reviewed"] != json!(true) {
                chips.push(json!({"text": "Needs review", "tone": "accent"}));
            } else if let Some(n) = m["pending_tasks"].as_i64().filter(|n| *n > 0) {
                chips.push(json!({"text": format!("{n} task{}", if n == 1 { "" } else { "s" }), "tone": "blue"}));
            } else if let Some(n) = m["todos"].as_i64().filter(|n| *n > 0) {
                chips.push(json!({"text": format!("{n} todo{}", if n == 1 { "" } else { "s" }), "tone": "blue"}));
            }
            chips.push(json!({"text": minutes(m), "tone": "muted"}));
        }
        "failed" => chips.push(json!({"text": state_text(m), "tone": "warn"})),
        _ => chips.push(json!({"text": state_text(m), "tone": "accent"})),
    }
    let at = started(m);
    let subtitle = match names(m) {
        Some(w) if !at.is_empty() => format!("{at} · with {w}"),
        Some(w) => format!("with {w}"),
        None => at,
    };
    let mut keywords: Vec<String> = m["attendees"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect();
    keywords.extend(m["description"].as_str().map(str::to_string));
    json!({
        "id": format!("mt|{}", m["id"].as_str().unwrap_or("")),
        "title": title_of(m),
        "subtitle": subtitle,
        "icon": if state == "done" { "checkcircle" } else { "audio" },
        "glyph": state_glyph(m),
        "group": day_label(m["day"].as_str().unwrap_or(""), today),
        "accessories": chips,
        "keywords": keywords,
        "actions": actions(m),
    })
}

/// "Wed 25 Nov · 13:36 · 4 min": when a meeting was, for its preview.
fn when(m: &Value) -> String {
    let day = chrono::NaiveDate::parse_from_str(m["day"].as_str().unwrap_or(""), "%Y-%m-%d")
        .map(|d| d.format("%a %-d %b").to_string())
        .unwrap_or_default();
    [day, started(m), minutes(m)]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

/// The preview: "Wed 25 Nov · 13:36 · 4 min · with Jazer" under the title, a properties block, then the notes and
/// the transcript the daemon wrote as Markdown (made clean for the renderer).
pub fn meeting_preview(m: &Value, markdown: &str) -> Value {
    let mut props = vec![
        json!({"label": "When", "value": when(m)}),
        json!({"label": "State", "value": state_text(m),
               "tone": match m["state"].as_str().unwrap_or("") { "failed" => "warn", "done" => "ok", _ => "accent" }}),
    ];
    if let Some(a) = names(m) {
        props.push(json!({"label": "People", "value": a}));
    }
    if let Some(d) = m["description"].as_str().filter(|d| !d.trim().is_empty()) {
        props.push(json!({"label": "Note", "value": d}));
    }
    if let Some(l) = m["language"].as_str() {
        props.push(json!({"label": "Language", "value": l}));
    }
    if let Some(n) = m["todos"].as_i64().filter(|n| *n > 0) {
        props.push(json!({"label": "Todos", "value": format!("{n} on your list"), "tone": "blue"}));
    }
    if m["audio_deleted"] == json!(true) {
        props.push(json!({"label": "Recording", "value": "deleted", "tone": "muted"}));
    }
    let mut subtitle = when(m);
    if let Some(a) = names(m) {
        subtitle.push_str(&format!(" · with {a}"));
    }
    json!({"type": "markdown", "title": title_of(m), "subtitle": subtitle,
           "properties": props, "markdown": crate::trowel_ext::tidy_markdown(markdown)})
}

// ---- the review

/// The review's first row: a form for who was there and a note about the meeting. The names are only ever what
/// the person types.
pub fn details_row(m: &Value) -> Value {
    let id = m["id"].as_str().unwrap_or("");
    let saved = m["details_saved"] == json!(true);
    json!({"id": format!("mr|{id}"), "title": "Who was there, and a note",
           "subtitle": names(m).map_or(
               if saved { "No names saved".to_string() } else { "Pick the names yourself: Almanac doesn't guess them".to_string() },
               |n| format!("With {n}")),
           "icon": if saved { "checkcircle" } else { "user" },
           "group": format!("Review · {}", m["title"].as_str().unwrap_or("Meeting")),
           "accessories": if saved { json!([{"text": "Saved", "tone": "ok"}]) } else { json!([{"text": "Names needed", "tone": "accent"}]) },
           "actions": [{"id": "form", "label": if saved { "Edit names and the note" } else { "Add names and a note" }, "keys": "enter", "opens": "form"}]})
}

/// The form: who was there (a `tags` field over the saved names, `people`), a note, the title.
pub fn details_form(m: &Value, people: &[String]) -> Value {
    json!({"type": "form", "fields": [
        {"id": "attendees", "label": "Who was there", "kind": "tags",
         "value": m["attendees"].clone(), "options": people},
        {"id": "description", "label": "A note about this meeting (searchable)", "kind": "multiline",
         "value": m["description"].as_str().unwrap_or("")},
        {"id": "title", "label": "Title", "kind": "text", "value": m["title"].as_str().unwrap_or("")}
    ], "submit": {"id": "save-details", "label": "Save", "keys": "enter"}})
}

pub fn notes_row(m: &Value) -> Value {
    let id = m["id"].as_str().unwrap_or("");
    json!({"id": format!("mn|{id}"), "title": "Read the notes", "subtitle": "What the meeting was about",
           "icon": "text", "group": format!("Review · {}", m["title"].as_str().unwrap_or("Meeting")),
           "accessories": [], "actions": m["note"].as_str().map_or(json!([]),
              |_| json!([{"id": "open", "label": "Open in Obsidian", "keys": "enter"}]))})
}

/// One voice on the other side of the call, for the person to name: "Speaker 2 · 4 min · “…”". `sp` is one of
/// `meeting_get`'s `speakers`.
pub fn speaker_row(meeting: &str, sp: &Value) -> Value {
    let secs = sp["seconds"].as_f64().unwrap_or(0.0);
    let spoke = if secs >= 60.0 {
        format!("{:.0} min", secs / 60.0)
    } else {
        format!("{secs:.0} s")
    };
    let named = sp["name"].as_str();
    let words = sp["words"].as_str().filter(|w| !w.is_empty());
    json!({"id": format!("ms|{meeting}|{}", sp["idx"]),
           "title": named.map_or_else(|| sp["label"].as_str().unwrap_or("Speaker").to_string(), str::to_string),
           "subtitle": match words { Some(w) => format!("{spoke} · “{w}”"), None => spoke },
           "icon": if named.is_some() { "checkcircle" } else { "user" },
           "group": "Voices on the call",
           "accessories": if named.is_some() { json!([{"text": "Named", "tone": "ok"}]) } else { json!([{"text": "Who is this?", "tone": "accent"}]) },
           "actions": [{"id": "form", "label": "Say who this is", "keys": "enter", "opens": "form"}]})
}

/// The form for one voice: a `tags` field over the saved names (the first name is taken).
pub fn speaker_form(sp: &Value, people: &[String]) -> Value {
    json!({"type": "form", "fields": [
        {"id": "who", "label": format!("Who is {}?", sp["label"].as_str().unwrap_or("this voice")), "kind": "tags",
         "value": sp["name"].as_str().map_or(json!([]), |n| json!([n])), "options": people}
    ], "submit": {"id": "save-speaker", "label": "Save", "keys": "enter"}})
}

/// The rows of the review for a meeting. `tasks` are the todo rows already drawn (suggested todos of this meeting);
/// `speakers` are the voices told apart (may be empty).
pub fn review_rows(m: &Value, speakers: &[Value], tasks: Vec<Value>) -> Vec<Value> {
    let id = m["id"].as_str().unwrap_or("");
    let mut rows = vec![details_row(m), notes_row(m)];
    rows.extend(speakers.iter().map(|sp| speaker_row(id, sp)));
    let n = tasks.len();
    if n == 0 {
        rows.push(
            json!({"id": format!("mx|{id}"), "title": "No tasks for you in this meeting",
            "subtitle": "Almanac only proposes what you said you would do", "icon": "checkcircle",
            "group": "Tasks it found for you", "accessories": [], "actions": []}),
        );
    } else {
        rows.extend(tasks);
        let (all, none) = (
            format!("Add all {n} to my todos"),
            format!("Discard all {n}"),
        );
        rows.push(json!({"id": format!("ma|{id}"), "title": all, "subtitle": "They go on your list as open todos",
            "icon": "circle", "group": "Tasks it found for you", "accessories": [],
            "actions": [{"id": "add_all", "label": "Add them all", "keys": "ctrl+2"}]}));
        rows.push(json!({"id": format!("md|{id}"), "title": none, "subtitle": "Nothing is added; the suggestions go away",
            "icon": "circle", "group": "Tasks it found for you", "accessories": [],
            "actions": [{"id": "drop_all", "label": "Discard them all", "keys": "ctrl+3"}]}));
    }
    rows.push(json!({"id": format!("mf|{id}"), "title": "Done reviewing", "subtitle": "Closes this review and the notice in the Island",
        "icon": "checkcircle", "group": "Finish", "accessories": [],
        "actions": [{"id": "finish", "label": "Done reviewing", "keys": "enter"}]}));
    rows
}

/// The Island notice for the newest meeting that is ready and not reviewed yet (within a week of its end); the
/// button opens the review.
pub fn review_notice(items: &[Value], now: i64) -> Option<Value> {
    let m = items.iter().find(|m| {
        m["state"] == "done"
            && m["reviewed"] != json!(true)
            && now - m["started_at"].as_i64().unwrap_or(0) - m["minutes"].as_i64().unwrap_or(0) * 60
                < 7 * 24 * 3600
    })?;
    let n = m["pending_tasks"].as_i64().unwrap_or(0);
    Some(json!({
        "id": "almanac-review", "icon": "✎", "title": "Meeting notes ready to review",
        "subtitle": format!("{} · {}", m["title"].as_str().unwrap_or("Meeting"),
            match n { 0 => "no tasks for you".to_string(), 1 => "1 task for you".to_string(), n => format!("{n} tasks for you") }),
        "priority": 80, "ttl": 30,
        "actions": [{"id": "review", "label": "Review",
            "opens": {"ext": "almanac", "view_id": "meetings", "params": {"review": m["id"]}}}]
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(v: Value) -> Value {
        let mut base = json!({"id": "m1", "title": "Weekly sync", "started_at": 1_795_600_000, "day": "2026-11-24",
                              "minutes": 38, "state": "done", "attendees": [], "todos": 0, "pending_tasks": 2,
                              "reviewed": false, "note": "Almanac/Meetings/x.md", "audio_deleted": false});
        for (k, val) in v.as_object().unwrap() {
            base[k] = val.clone();
        }
        base
    }

    fn ids(r: &Value) -> Vec<&str> {
        r["actions"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|a| a["id"].as_str())
            .collect()
    }

    #[test]
    fn a_meeting_that_needs_review_says_so_and_enter_starts_the_review() {
        let r = meeting_row(&m(json!({})), "2026-11-24");
        assert_eq!(
            (r["id"].as_str(), r["title"].as_str(), r["group"].as_str()),
            (Some("mt|m1"), Some("Weekly sync"), Some("Today"))
        );
        // Two tags, the most important first: it needs review, then how long it was.
        assert_eq!(
            r["accessories"],
            json!([{"text": "Needs review", "tone": "accent"}, {"text": "38 min", "tone": "muted"}])
        );
        assert_eq!(r["glyph"], json!({"kind": "tick", "tone": "success"}));
        assert_eq!(r["actions"][0]["id"], "review");
        assert_eq!(r["actions"][0]["keys"], "enter");
        assert_eq!(
            ids(&r),
            [
                "review",
                "open",
                "resummarize",
                "copy",
                "delete-audio",
                "forget"
            ]
        );
        // What deletes something is listed last, in red, and Trowel asks first.
        let forget = &r["actions"][5];
        assert_eq!(forget["style"], "destructive");
        assert_eq!(
            forget["confirm"],
            json!({"title": "Forget “Weekly sync”?",
                   "message": "Its notes, transcript and recording are deleted. Todos you added from it stay.",
                   "confirm_label": "Forget"})
        );
        let audio = &r["actions"][4];
        assert_eq!(audio["style"], "destructive");
        assert_eq!(
            audio["confirm"]["title"],
            "Delete the recording of “Weekly sync”?"
        );
        assert_eq!(audio["confirm"]["confirm_label"], "Delete");
        assert!(r["actions"].as_array().unwrap()[..4]
            .iter()
            .all(|a| a["style"].is_null() && a["confirm"].is_null()));
    }

    #[test]
    fn a_reviewed_meeting_opens_its_notes_and_can_be_edited() {
        let r = meeting_row(
            &m(json!({"reviewed": true, "pending_tasks": 0, "todos": 3, "attendees": ["Sasha"]})),
            "2026-11-24",
        );
        assert_eq!(
            r["accessories"],
            json!([{"text": "3 todos", "tone": "blue"}, {"text": "38 min", "tone": "muted"}])
        );
        let tasks = meeting_row(
            &m(json!({"reviewed": true, "pending_tasks": 2})),
            "2026-11-24",
        );
        assert_eq!(
            tasks["accessories"][0],
            json!({"text": "2 tasks", "tone": "blue"})
        );
        assert!(r["keywords"].as_array().unwrap().contains(&json!("Sasha")));
        assert_eq!(ids(&r)[..2], ["open", "review"]);
        assert_eq!(r["actions"][1]["keys"], "ctrl+e");
        assert!(r["subtitle"].as_str().unwrap().contains("with Sasha"));
    }

    #[test]
    fn a_meeting_in_progress_says_where_it_is_and_cannot_be_forgotten_mid_step() {
        let r = meeting_row(
            &m(json!({"state": "transcribing", "progress": 0.42, "note": null})),
            "2026-11-24",
        );
        assert_eq!(
            r["accessories"],
            json!([{"text": "Transcribing 42 %", "tone": "accent"}])
        );
        assert_eq!(
            r["glyph"],
            json!({"kind": "progress", "tone": "accent", "value": 0.42})
        );
        let cleaning = meeting_row(&m(json!({"state": "cleaning", "note": null})), "2026-11-24");
        assert_eq!(cleaning["glyph"]["kind"], "spinner");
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
        assert_eq!(r["glyph"], json!({"kind": "dot", "tone": "danger"}));
        assert_eq!(ids(&r), ["retry", "retry-now", "forget"]);
        let notes = meeting_row(
            &m(json!({"state": "failed", "failed_step": "summarizing", "note": null})),
            "2026-11-24",
        );
        assert!(!ids(&notes).contains(&"retry-now"));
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
    fn the_preview_leads_with_properties_including_the_persons_note() {
        let p = meeting_preview(
            &m(
                json!({"language": "en", "audio_deleted": true, "attendees": ["Sasha", "Mara"], "description": "Release planning", "todos": 2}),
            ),
            "## Summary\n\n- x\n\n  Wed 25 Nov 12:12 · 8 min",
        );
        assert_eq!(p["title"], "Weekly sync");
        assert!(
            p["subtitle"].as_str().unwrap().starts_with("Tue 24 Nov · "),
            "{p}"
        );
        assert!(
            p["subtitle"]
                .as_str()
                .unwrap()
                .ends_with(" · 38 min · with Sasha, Mara"),
            "{p}"
        );
        assert!(
            !p["properties"][0]["value"]
                .as_str()
                .unwrap()
                .contains("2026"),
            "never ISO: {p}"
        );
        let labels: Vec<&str> = p["properties"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|x| x["label"].as_str())
            .collect();
        assert_eq!(
            labels,
            [
                "When",
                "State",
                "People",
                "Note",
                "Language",
                "Todos",
                "Recording"
            ]
        );
        assert_eq!(p["properties"][2]["value"], "Sasha, Mara");
        // Clean for the renderer: no indented line.
        assert_eq!(
            p["markdown"],
            "## Summary\n\n- x\n\nWed 25 Nov 12:12 · 8 min"
        );
    }

    #[test]
    fn the_review_starts_with_names_then_notes_then_tasks_and_ends_with_done() {
        let task =
            json!({"id": "t|5", "title": "Send the mapping", "group": "Tasks it found for you"});
        let rows = review_rows(&m(json!({})), &[], vec![task.clone(), task]);
        let id: Vec<&str> = rows.iter().filter_map(|r| r["id"].as_str()).collect();
        assert_eq!(
            id,
            ["mr|m1", "mn|m1", "t|5", "t|5", "ma|m1", "md|m1", "mf|m1"]
        );
        assert_eq!(rows[0]["accessories"][0]["text"], "Names needed");
        let saved = details_row(&m(json!({"details_saved": true, "attendees": ["Sasha"]})));
        assert_eq!(
            (
                saved["icon"].clone(),
                saved["accessories"][0]["text"].clone()
            ),
            (json!("checkcircle"), json!("Saved"))
        );
        assert_eq!(saved["subtitle"], "With Sasha");
        assert_eq!(rows[0]["actions"][0]["id"], "form");
        assert_eq!(rows[4]["title"], "Add all 2 to my todos");
        assert_eq!(rows[5]["actions"][0]["id"], "drop_all");
        assert_eq!(rows[6]["actions"][0]["keys"], "enter");
        let none = review_rows(&m(json!({"attendees": ["Sasha"]})), &[], vec![]);
        let id: Vec<&str> = none.iter().filter_map(|r| r["id"].as_str()).collect();
        assert_eq!(
            id,
            ["mr|m1", "mn|m1", "mx|m1", "mf|m1"],
            "no tasks, no bulk rows"
        );
        assert_eq!(none[0]["subtitle"], "With Sasha");
        assert_eq!(
            none[0]["accessories"][0]["text"], "Names needed",
            "nothing saved yet, even with names on the meeting"
        );
    }

    #[test]
    fn the_form_picks_names_from_the_saved_list_adds_a_note_and_a_title_and_enter_saves() {
        let f = details_form(
            &m(json!({"attendees": ["Sasha", "Mara"], "description": "Plan"})),
            &[
                "Mara".to_string(),
                "Sasha".to_string(),
                "Ronan".to_string(),
            ],
        );
        let fields: Vec<(&str, &str)> = f["fields"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| (x["id"].as_str().unwrap(), x["kind"].as_str().unwrap()))
            .collect();
        assert_eq!(
            fields,
            [
                ("attendees", "tags"),
                ("description", "multiline"),
                ("title", "text")
            ]
        );
        assert_eq!(f["fields"][0]["value"], json!(["Sasha", "Mara"]));
        assert_eq!(
            f["fields"][0]["options"],
            json!(["Mara", "Sasha", "Ronan"])
        );
        assert_eq!(
            (f["submit"]["id"].clone(), f["submit"]["keys"].clone()),
            (json!("save-details"), json!("enter"))
        );
    }

    #[test]
    fn the_island_asks_for_a_review_only_for_a_fresh_unreviewed_meeting() {
        let now = 1_795_600_000 + 38 * 60 + 100;
        let n = review_notice(&[m(json!({}))], now).unwrap();
        assert_eq!(n["title"], "Meeting notes ready to review");
        assert_eq!(n["subtitle"], "Weekly sync · 2 tasks for you");
        assert_eq!(
            n["actions"][0]["opens"],
            json!({"ext": "almanac", "view_id": "meetings", "params": {"review": "m1"}})
        );
        assert!(review_notice(&[m(json!({"reviewed": true}))], now).is_none());
        assert!(review_notice(&[m(json!({"state": "transcribing"}))], now).is_none());
        assert!(
            review_notice(&[m(json!({}))], now + 8 * 24 * 3600).is_none(),
            "a week later it stops nagging"
        );
        assert_eq!(
            review_notice(&[m(json!({"pending_tasks": 0}))], now).unwrap()["subtitle"],
            "Weekly sync · no tasks for you"
        );
    }

    #[test]
    fn a_voice_is_a_row_with_a_form_that_picks_a_saved_name() {
        let sp = json!({"idx": 1, "name": null, "label": "Speaker 2", "seconds": 245.0, "words": "so the release is on friday"});
        let r = speaker_row("m1", &sp);
        assert_eq!(r["id"], "ms|m1|1");
        assert_eq!(
            (r["title"].clone(), r["group"].clone()),
            (json!("Speaker 2"), json!("Voices on the call"))
        );
        assert_eq!(r["subtitle"], "4 min · “so the release is on friday”");
        assert_eq!(r["accessories"][0]["text"], "Who is this?");
        let named = speaker_row(
            "m1",
            &json!({"idx": 0, "name": "Sasha", "label": "Sasha", "seconds": 30.0, "words": ""}),
        );
        assert_eq!(
            (
                named["title"].clone(),
                named["subtitle"].clone(),
                named["accessories"][0]["text"].clone()
            ),
            (json!("Sasha"), json!("30 s"), json!("Named"))
        );
        let f = speaker_form(&sp, &["Mara".to_string()]);
        assert_eq!(f["fields"][0]["kind"], "tags");
        assert_eq!(f["fields"][0]["label"], "Who is Speaker 2?");
        assert_eq!(f["fields"][0]["options"], json!(["Mara"]));
        assert_eq!(f["submit"]["id"], "save-speaker");
        let rows = review_rows(&m(json!({})), &[sp], vec![]);
        let ids: Vec<&str> = rows.iter().filter_map(|r| r["id"].as_str()).collect();
        assert_eq!(
            ids,
            ["mr|m1", "mn|m1", "ms|m1|1", "mx|m1", "mf|m1"],
            "voices come right after the notes"
        );
    }
}
