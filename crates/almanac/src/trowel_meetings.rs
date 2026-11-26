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
    // "When" is the subtitle; the properties are what it doesn't say.
    let mut props = vec![json!({"label": "State", "value": state_text(m),
               "tone": match m["state"].as_str().unwrap_or("") { "failed" => "warn", "done" => "ok", _ => "accent" }})];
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
    json!({"type": "markdown", "title": title_of(m), "subtitle": when(m),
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

/// `s` cut to at most `max` characters at a word, with "…" when something was cut.
fn cut(s: &str, max: usize) -> String {
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() <= max {
        return s;
    }
    let head: String = s.chars().take(max.saturating_sub(1)).collect();
    let head = match head.rfind(' ') {
        Some(i) if i > max / 2 => &head[..i],
        _ => head.as_str(),
    };
    format!("{}…", head.trim_end_matches([',', ';', ':', ' ']))
}

/// A short summary of the meeting to start its note from: the first sentence of each of the notes' first summary
/// points (at most three), until it says enough (about two lines), cut at a word. Empty when there are no notes.
pub fn summary_gist(notes: &Value) -> String {
    let mut out = String::new();
    for point in notes["summary"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .take(3)
    {
        let point = point.trim();
        // The first sentence: up to the first ". " (or the whole point).
        let first = point.find(". ").map_or(point, |i| &point[..=i]).trim();
        if first.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(first);
        if !first.ends_with(['.', '!', '?']) {
            out.push('.');
        }
        if out.chars().count() >= 120 {
            break;
        }
    }
    cut(&out, 280)
}

/// The form: who was there (a `tags` field over the saved names, `people`), a note, the title. The note starts as a
/// short summary from the meeting's `notes` until the person writes their own.
pub fn details_form(m: &Value, notes: &Value, people: &[String]) -> Value {
    let note = m["description"]
        .as_str()
        .filter(|d| !d.trim().is_empty())
        .map_or_else(|| summary_gist(notes), str::to_string);
    json!({"type": "form", "title": "Who was there",
           "description": "Names are only what you type: Almanac doesn't guess them.", "fields": [
        {"id": "attendees", "label": "Who was there", "kind": "tags",
         "value": m["attendees"].clone(), "options": people},
        {"id": "description", "label": "A note about this meeting (searchable)", "kind": "multiline",
         "value": note},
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

/// The moments of a meeting to show when the person names a voice.
const VOICE_MOMENTS: usize = 8;

/// What one voice said, enough to tell who it is: up to eight moments spread over the meeting, each the line said
/// just before it by someone else (what it answered) and the voice's own line, `12:04  Me: …`, a blank line apart.
/// Lines of a few words ("Yes.") are only shown when there aren't eight longer ones. `transcript` is `meeting_get`'s.
pub fn voice_excerpt(transcript: &[Value], label: &str) -> String {
    use crate::trowel_blocks::clock;
    let said = |i: usize| transcript[i]["text"].as_str().unwrap_or("").trim();
    let who = |i: usize| transcript[i]["speaker"].as_str().unwrap_or("");
    let line = |i: usize, max: usize| {
        format!(
            "{}  {}: {}",
            clock(transcript[i]["t_ms"].as_i64().unwrap_or(0)),
            who(i),
            cut(said(i), max)
        )
    };
    let mine: Vec<usize> = (0..transcript.len())
        .filter(|&i| who(i) == label && !said(i).is_empty())
        .collect();
    let long: Vec<usize> = mine
        .iter()
        .copied()
        .filter(|&i| said(i).split_whitespace().count() >= 4)
        .collect();
    let want = VOICE_MOMENTS.min(mine.len());
    let spread = |from: &[usize], k: usize| -> Vec<usize> {
        (0..k).map(|j| from[j * from.len() / k]).collect()
    };
    let pool = if long.len() >= want {
        long
    } else {
        let short: Vec<usize> = mine.iter().copied().filter(|i| !long.contains(i)).collect();
        let mut pool = spread(&short, want - long.len());
        pool.extend(long);
        pool.sort_unstable();
        pool
    };
    let mut picked = spread(&pool, want);
    picked.dedup();
    let mut out: Vec<String> = Vec::new();
    let mut last: Option<usize> = None;
    for i in picked {
        let mut moment = Vec::new();
        // What it answered, unless that line is already shown just above.
        if i > 0 && who(i - 1) != label && !said(i - 1).is_empty() && last != Some(i - 1) {
            moment.push(line(i - 1, 160));
        }
        moment.push(line(i, 240));
        if last.is_some_and(|l| l + 1 == i || (l + 2 == i && moment.len() == 2)) {
            // Right after the previous moment: the same exchange, no blank line between.
            if let Some(prev) = out.last_mut() {
                prev.push('\n');
                prev.push_str(&moment.join("\n"));
            }
        } else {
            out.push(moment.join("\n"));
        }
        last = Some(i);
    }
    out.join("\n\n")
}

/// The form for one voice: a `tags` field over the saved names (the first name is taken), then what the voice said
/// (`transcript` is `meeting_get`'s), so the person can tell who it is.
pub fn speaker_form(sp: &Value, transcript: &[Value], people: &[String]) -> Value {
    let label = sp["label"].as_str().unwrap_or("this voice");
    let mut fields = vec![
        json!({"id": "who", "label": format!("Who is {label}?"), "kind": "tags",
         "value": sp["name"].as_str().map_or(json!([]), |n| json!([n])), "options": people}),
    ];
    let heard = voice_excerpt(transcript, label);
    if !heard.is_empty() {
        fields.push(
            json!({"id": "heard", "label": format!("What {label} said"), "kind": "readonly",
            "value": heard, "help": "With the line just before each, to show what it answered"}),
        );
    }
    json!({"type": "form", "title": format!("Who is {label}?"),
           "description": "Read what this voice said, then type the name. Its lines in the transcript take it.",
           "fields": fields, "submit": {"id": "save-speaker", "label": "Save", "keys": "enter"}})
}

/// The preview of a review row that has no form: what it does, or what there is to it. `tasks` are this meeting's
/// suggested todos (`todo_list` items).
pub fn review_row_preview(kind: &str, m: &Value, speakers: &[Value], tasks: &[Value]) -> Value {
    let titles: Vec<String> = tasks
        .iter()
        .filter_map(|t| t["text"].as_str())
        .map(|t| format!("- {}", crate::trowel_blocks::escape_md(t)))
        .collect();
    let n = tasks.len();
    let (title, md) = match kind {
        "mx" => (
            "No tasks for you",
            "Almanac only proposes a task when you said you would do something in the meeting, and it heard \
             nothing like that here.\n\nThe action items for everyone are in the notes."
                .to_string(),
        ),
        "ma" => (
            "Add them all to your todos",
            format!(
                "{} go on your list as open todos:\n\n{}",
                if n == 1 { "This one".to_string() } else { format!("These {n}") },
                titles.join("\n")
            ),
        ),
        "md" => (
            "Discard them all",
            format!(
                "Nothing is added; {} go away:\n\n{}",
                if n == 1 { "this suggestion".to_string() } else { format!("these {n} suggestions") },
                titles.join("\n")
            ),
        ),
        _ => {
            let mut left = Vec::new();
            if m["details_saved"] != json!(true) {
                left.push("- Nobody is named as being there yet".to_string());
            }
            let unnamed = speakers.iter().filter(|s| s["name"].is_null()).count();
            if unnamed > 0 {
                left.push(format!(
                    "- {unnamed} voice{} not named yet",
                    if unnamed == 1 { " is" } else { "s are" }
                ));
            }
            if n > 0 {
                left.push(format!(
                    "- {n} task{} still waiting for an answer: they stay suggested",
                    if n == 1 { " is" } else { "s are" }
                ));
            }
            let md = if left.is_empty() {
                "Everything is reviewed. This closes the review and the notice in the Island.".to_string()
            } else {
                format!(
                    "This closes the review and the notice in the Island. You can come back to it with \
                     **Ctrl E** on the meeting.\n\nStill open:\n\n{}",
                    left.join("\n")
                )
            };
            ("Done reviewing", md)
        }
    };
    json!({"type": "markdown", "title": title, "markdown": md})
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
        "id": "almanac-review", "icon": "file-check", "title": "Meeting notes ready to review",
        "subtitle": format!("{} · {}", m["title"].as_str().unwrap_or("Meeting"),
            match n { 0 => "no tasks for you".to_string(), 1 => "1 task for you".to_string(), n => format!("{n} tasks for you") }),
        "priority": 80, "ttl": 30,
        "actions": [{"id": "review", "label": "Review",
            "opens": {"ext": "almanac", "view_id": "meetings", "params": {"review": m["id"]}}}]
    }))
}

// ---- protocol v5: the meeting as its own reading view

/// A meeting's row for a Trowel that speaks protocol v5: ↵ on a finished meeting reads its notes and transcript in the
/// meeting view; the review moves to Ctrl+E and Obsidian to Ctrl+↵.
pub fn meeting_row_v5(m: &Value, today: &str) -> Value {
    let mut row = meeting_row(m, today);
    if m["state"] != "done" {
        return row;
    }
    let actions = row["actions"].as_array_mut().expect("actions");
    for a in actions.iter_mut() {
        match a["id"].as_str() {
            Some("review") => a["keys"] = json!("ctrl+e"),
            Some("open") => a["keys"] = json!("ctrl+enter"),
            _ => {}
        }
    }
    actions.insert(
        0,
        json!({"id": "read", "label": "Read the notes", "keys": "enter",
               "push": {"view_id": "meeting", "params": {"id": m["id"]}}}),
    );
    row
}

/// The actions of the meeting view (its field filters the transcript, so ↵ has none).
pub fn detail_actions(m: &Value) -> Vec<Value> {
    let mut a = Vec::new();
    if m["note"].is_string() {
        a.push(json!({"id": "open", "label": "Open in Obsidian", "keys": "ctrl+enter"}));
    }
    if m["state"] == "done" {
        a.push(
            json!({"id": "review", "keys": "ctrl+e", "label": if m["reviewed"] == json!(true) {
            "Edit names, note and tasks" } else { "Review: who was there, a note, the tasks" }}),
        );
        a.push(json!({"id": "resummarize", "label": "Write the notes again", "keys": "ctrl+2"}));
        a.push(json!({"id": "copy", "label": "Copy the summary", "keys": "ctrl+shift+c"}));
    }
    a
}

/// A preview holds at most this much transcript (Trowel renders previews up to 64 KiB whole).
const TRANSCRIPT_BYTES: usize = 48 * 1024;

/// The meeting view: properties, then Summary, Decisions, Action items (a task list), Open questions and the Notes by
/// topic from the meeting's notes, then the transcript. `query` filters the transcript: every line that has all its
/// words is flagged `hit` (Trowel highlights it and ↑↓ jump between hits); the other lines stay, so a hit keeps its
/// context. When the whole transcript is too long for one preview, a filtered view keeps only the hits and an
/// unfiltered one the first lines, and says so. `v` is `meeting_get`'s answer. Returns the preview and the status line.
pub fn meeting_detail(v: &Value, query: &str) -> (Value, String) {
    use crate::trowel_blocks as b;
    let m = &v["meeting"];
    let n = &v["notes"];
    let mut blocks = Vec::new();
    let mut props = vec![json!({"label": "When", "value": when(m)})];
    if let Some(a) = names(m) {
        props.push(json!({"label": "People", "value": a}));
    }
    if m["state"] != "done" {
        props.push(json!({"label": "State", "value": state_text(m), "tone": "accent"}));
    }
    if let Some(d) = m["description"].as_str().filter(|d| !d.trim().is_empty()) {
        props.push(json!({"label": "Note", "value": d}));
    }
    if let Some(l) = m["language"].as_str() {
        props.push(json!({"label": "Language", "value": l}));
    }
    blocks.push(b::properties(&props));
    let strings = |v: &Value| -> Vec<String> {
        v.as_array()
            .into_iter()
            .flatten()
            .filter_map(|s| s.as_str().map(str::to_string))
            .collect()
    };
    let mut section = |title: &str, items: Vec<String>, task: bool| {
        if !items.is_empty() {
            blocks.push(b::heading_block(2, title));
            blocks.push(b::list(&items, task));
        }
    };
    section("Summary", strings(&n["summary"]), false);
    let decisions = n["decisions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|d| {
            let t = d["text"].as_str()?;
            Some(match d["at"].as_str().filter(|a| !a.is_empty()) {
                Some(at) => format!("{t} · {at}"),
                None => t.to_string(),
            })
        })
        .collect();
    section("Decisions", decisions, false);
    let actions = n["action_items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|a| {
            let due = a["due"]
                .as_str()
                .and_then(|d| chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
                .map(|d| format!(" · due {}", d.format("%a %-d %b")))
                .unwrap_or_default();
            Some(format!("{}{due}", a["text"].as_str()?))
        })
        .collect();
    section("Action items", actions, true);
    section("Open questions", strings(&n["open_questions"]), false);
    let topics: Vec<&Value> = n["topics"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|t| t["title"].is_string())
        .collect();
    if !topics.is_empty() {
        blocks.push(b::heading_block(2, "Notes"));
        for t in topics {
            let span = match (t["from"].as_str(), t["to"].as_str()) {
                (Some(a), Some(z)) if !a.is_empty() => format!(" · {a}–{z}"),
                _ => String::new(),
            };
            blocks.push(b::heading_block(
                3,
                &format!("{}{span}", t["title"].as_str().unwrap_or("")),
            ));
            blocks.push(b::list(&strings(&t["points"]), false));
        }
    }
    if n.is_null() {
        // No notes yet (still processing, or stopped): what the daemon says about it.
        let md = v["markdown"].as_str().unwrap_or("");
        blocks.extend(b::from_markdown(
            md.split("\n## Transcript").next().unwrap_or(md),
        ));
    }
    // The transcript: speakers numbered in the order they first speak (Trowel colours them by number).
    let lines: Vec<&Value> = v["transcript"].as_array().into_iter().flatten().collect();
    let mut speakers: Vec<String> = Vec::new();
    let segments: Vec<Value> = lines
        .iter()
        .map(|s| {
            let who = s["speaker"].as_str().unwrap_or("").to_string();
            let idx = speakers.iter().position(|x| *x == who).unwrap_or_else(|| {
                speakers.push(who.clone());
                speakers.len() - 1
            });
            let text = s["text"].as_str().unwrap_or("");
            let ms = s["t_ms"].as_i64().unwrap_or(0);
            let mut seg = json!({"t": b::clock(ms), "t_ms": ms, "speaker": who, "speaker_index": idx,
                                 "html": b::esc(text.trim())});
            if b::matches(text, query) {
                seg["hit"] = json!(true);
            }
            seg
        })
        .collect();
    let total = segments.len();
    let hits = segments.iter().filter(|s| s["hit"] == json!(true)).count();
    let mut truncated = None;
    if total > 0 {
        let size: usize = segments.iter().map(|s| s.to_string().len()).sum();
        let shown: Vec<Value> = if size <= TRANSCRIPT_BYTES {
            segments
        } else if !query.trim().is_empty() {
            segments
                .into_iter()
                .filter(|s| s["hit"] == json!(true))
                .collect()
        } else {
            let mut used = 0;
            segments
                .into_iter()
                .take_while(|s| {
                    used += s.to_string().len();
                    used <= TRANSCRIPT_BYTES
                })
                .collect()
        };
        blocks.push(b::heading_block(2, "Transcript"));
        let n_shown = shown.len();
        blocks.push(json!({"type": "transcript", "segments": shown}));
        if n_shown < total {
            truncated = Some(json!({"shown": n_shown, "total": total}));
            let what = if query.trim().is_empty() {
                format!("Showing the first {n_shown} of {total} lines.")
            } else {
                format!(
                    "Showing the {n_shown} line{} of {total}.",
                    if n_shown == 1 {
                        " that matches"
                    } else {
                        "s that match"
                    }
                )
            };
            blocks.push(b::callout(
                "neutral",
                None,
                &format!("{what} The whole transcript is in the note in Obsidian (Ctrl+↵)."),
            ));
        }
    }
    let status = match (total, query.trim().is_empty(), hits) {
        (0, ..) => "No transcript".to_string(),
        (n, true, _) => format!(
            "{n} line{} · type to filter the transcript",
            if n == 1 { "" } else { "s" }
        ),
        (_, false, 0) => format!("No line says “{}”", query.trim()),
        (n, false, h) => format!("{h} of {n} lines match"),
    };
    let mut p = json!({"type": "markdown", "title": title_of(m), "subtitle": when(m),
                       "markdown": crate::trowel_ext::tidy_markdown(v["markdown"].as_str().unwrap_or("")),
                       "blocks": blocks});
    if let Some(t) = truncated {
        p["truncated"] = t;
    }
    (p, status)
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
    fn with_protocol_v5_enter_reads_a_finished_meeting_and_the_review_is_ctrl_e() {
        let r = meeting_row_v5(&m(json!({})), "2026-11-24");
        assert_eq!(
            r["actions"][0],
            json!({"id": "read", "label": "Read the notes", "keys": "enter",
                   "push": {"view_id": "meeting", "params": {"id": "m1"}}})
        );
        let keys: Vec<(&str, &str)> = r["actions"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|a| Some((a["id"].as_str()?, a["keys"].as_str()?)))
            .collect();
        assert!(keys.contains(&("review", "ctrl+e")) && keys.contains(&("open", "ctrl+enter")));
        assert_eq!(keys.iter().filter(|(_, k)| *k == "enter").count(), 1);
        // A meeting that isn't done keeps its own ↵ (try again, transcribe now).
        let failed = meeting_row_v5(
            &m(json!({"state": "failed", "failed_step": "cleaning"})),
            "2026-11-24",
        );
        assert_eq!(failed["actions"][0]["id"], "retry");
    }

    fn transcript_meeting() -> Value {
        json!({"meeting": m(json!({"attendees": ["Jazer"], "language": "en"})), "markdown": "## Summary\n\n- x",
               "notes": {"summary": ["We agreed on the plan."],
                         "decisions": [{"text": "Ship Friday", "at": "03:10"}],
                         "action_items": [{"text": "Send the mapping", "due": "2026-11-27"}],
                         "topics": [{"title": "Royalties", "from": "01:00", "to": "04:00", "points": ["Orbit first"]}]},
               "transcript": [{"t_ms": 0, "speaker": "Me", "text": "Hello"},
                              {"t_ms": 192_000, "speaker": "Jazer", "text": "The mandate flow <b>works</b>"},
                              {"t_ms": 200_000, "speaker": "Me", "text": "Great, the mandate is done"}]})
    }

    #[test]
    fn the_meeting_view_has_its_notes_then_the_transcript_and_the_query_flags_hits() {
        let (p, status) = meeting_detail(&transcript_meeting(), "");
        let types: Vec<&str> = p["blocks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|b| b["type"].as_str().unwrap())
            .collect();
        assert_eq!(
            types,
            [
                "properties",
                "heading",
                "list",
                "heading",
                "list",
                "heading",
                "list",
                "heading",
                "heading",
                "list",
                "heading",
                "transcript"
            ]
        );
        let blocks = p["blocks"].as_array().unwrap();
        assert_eq!(blocks[1]["html"], "Summary");
        assert_eq!(blocks[3]["html"], "Decisions");
        assert_eq!(blocks[4]["items"][0]["html"], "Ship Friday · 03:10");
        assert_eq!(blocks[5]["html"], "Action items");
        assert_eq!(
            blocks[6]["items"][0]["checked"], false,
            "action items are tasks"
        );
        assert_eq!(
            blocks[6]["items"][0]["html"],
            "Send the mapping · due Fri 27 Nov"
        );
        let t = &blocks[11]["segments"];
        assert_eq!(
            t[1],
            json!({"t": "03:12", "t_ms": 192_000, "speaker": "Jazer", "speaker_index": 1,
                   "html": "The mandate flow &lt;b&gt;works&lt;/b&gt;"})
        );
        assert_eq!(t[2]["speaker_index"], 0, "a speaker keeps their number");
        assert_eq!(status, "3 lines · type to filter the transcript");
        assert_eq!(p["title"], "Weekly sync");

        let (p, status) = meeting_detail(&transcript_meeting(), "mandate");
        let segs = p["blocks"].as_array().unwrap().last().unwrap()["segments"].clone();
        let hits: Vec<bool> = segs
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["hit"] == json!(true))
            .collect();
        assert_eq!(
            hits,
            [false, true, true],
            "every line stays; the matching ones are flagged"
        );
        assert_eq!(status, "2 of 3 lines match");
        let (_, status) = meeting_detail(&transcript_meeting(), "zebra");
        assert_eq!(status, "No line says “zebra”");
    }

    #[test]
    fn a_transcript_too_long_for_one_preview_keeps_the_hits_or_the_start_and_says_so() {
        let mut v = transcript_meeting();
        let long: Vec<Value> = (0..2000)
            .map(|i| json!({"t_ms": i * 1000, "speaker": "Me", "text": format!("line {i} {}", if i == 1500 { "zebra" } else { "words words words" })}))
            .collect();
        v["transcript"] = json!(long);
        let (p, _) = meeting_detail(&v, "zebra");
        let blocks = p["blocks"].as_array().unwrap();
        let t = &blocks[blocks.len() - 2];
        assert_eq!(t["segments"].as_array().unwrap().len(), 1);
        assert_eq!(p["truncated"], json!({"shown": 1, "total": 2000}));
        assert!(blocks.last().unwrap()["html"]
            .as_str()
            .unwrap()
            .contains("Showing the 1 line that matches of 2000."));
        let (p, _) = meeting_detail(&v, "");
        assert!(p.to_string().len() < 64 * 1024, "{}", p.to_string().len());
        assert!(p["truncated"]["shown"].as_u64().unwrap() < 2000);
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
        // When is the subtitle (never ISO); who was there is a property, said once.
        let sub = p["subtitle"].as_str().unwrap();
        assert!(sub.ends_with(" · 38 min") && !sub.contains("2026"), "{p}");
        assert!(!sub.contains("Sasha"), "{p}");
        let labels: Vec<&str> = p["properties"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|x| x["label"].as_str())
            .collect();
        assert_eq!(
            labels,
            ["State", "People", "Note", "Language", "Todos", "Recording"]
        );
        assert_eq!(p["properties"][1]["value"], "Sasha, Mara");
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
            &json!({"summary": ["We agreed to ship Friday."]}),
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
        let f = speaker_form(&sp, &[], &["Mara".to_string()]);
        assert_eq!(
            f["fields"].as_array().unwrap().len(),
            1,
            "no transcript, nothing to read"
        );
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

    #[test]
    fn the_note_starts_as_a_short_summary_until_the_person_writes_one() {
        let notes = json!({"summary": [
            "V3 is deployed and being monitored. Takedowns seem to work, but no Dolby release came in.",
            "You showed a first prototype of phone-number sign-in. It uses the same session logic.",
            "Open issues: duplicate phone numbers in the database. PayCo needs an email.",
            "A fourth point that is never reached."]});
        let gist = summary_gist(&notes);
        assert_eq!(
            gist,
            "V3 is deployed and being monitored. You showed a first prototype of phone-number sign-in. \
             Open issues: duplicate phone numbers in the database."
        );
        assert!(gist.chars().count() <= 280);
        let empty = m(json!({"description": null}));
        assert_eq!(
            details_form(&empty, &notes, &[])["fields"][1]["value"],
            gist
        );
        assert_eq!(
            details_form(&m(json!({"description": "  "})), &notes, &[])["fields"][1]["value"],
            gist,
            "a blank note is no note"
        );
        assert_eq!(
            details_form(&m(json!({"description": "Mine"})), &notes, &[])["fields"][1]["value"],
            "Mine",
            "what the person wrote is kept"
        );
        assert_eq!(
            details_form(&empty, &json!(null), &[])["fields"][1]["value"],
            ""
        );
        // One long point is cut at a word.
        let long = summary_gist(&json!({"summary": ["word ".repeat(100)]}));
        assert!(
            long.ends_with("word…") && long.chars().count() <= 280,
            "{long}"
        );
    }

    fn line(ms: i64, who: &str, text: &str) -> Value {
        json!({"t_ms": ms, "speaker": who, "text": text})
    }

    #[test]
    fn naming_a_voice_shows_what_it_said_and_what_it_answered() {
        let t = vec![
            line(0, "Me", "Hello, can you hear me?"),
            line(2_000, "Speaker 1", "Yes."),
            line(4_000, "Me", "Did the V3 deploy go through?"),
            line(6_000, "Speaker 1", "It did, we are monitoring it today."),
            line(
                8_000,
                "Speaker 1",
                "Takedowns and deliveries both look fine.",
            ),
            line(65_000, "Them", "Who is on the release this week?"),
            line(70_000, "Speaker 1", "I will take the Dolby release myself."),
        ];
        let x = voice_excerpt(&t, "Speaker 1");
        // Few lines: all of them, in one block (they follow each other), each with what it answered.
        assert_eq!(
            x,
            "00:00  Me: Hello, can you hear me?\n\
             00:02  Speaker 1: Yes.\n\
             00:04  Me: Did the V3 deploy go through?\n\
             00:06  Speaker 1: It did, we are monitoring it today.\n\
             00:08  Speaker 1: Takedowns and deliveries both look fine.\n\
             01:05  Them: Who is on the release this week?\n\
             01:10  Speaker 1: I will take the Dolby release myself."
        );
        assert_eq!(voice_excerpt(&t, "Speaker 9"), "");
        // A long meeting: eight moments spread from start to end, each its own block, no "Yes." while longer lines exist.
        let many: Vec<Value> = (0..100)
            .flat_map(|i| {
                [
                    line(i * 20_000, "Me", &format!("question {i}?")),
                    line(
                        i * 20_000 + 5_000,
                        "Speaker 1",
                        &format!("point number {i} of the talk"),
                    ),
                    line(i * 20_000 + 9_000, "Speaker 1", "Yes."),
                ]
            })
            .collect();
        let x = voice_excerpt(&many, "Speaker 1");
        assert_eq!(x.matches("Speaker 1:").count(), 8);
        assert_eq!(x.matches("\n\n").count(), 7, "{x}");
        assert!(!x.contains("Yes."), "{x}");
        assert!(
            x.starts_with("00:00  Me: question 0?\n00:05  Speaker 1: point number 0"),
            "{x}"
        );
        assert!(x.contains("point number 87"), "{x}");

        let sp =
            json!({"idx": 0, "name": null, "label": "Speaker 1", "seconds": 60.0, "words": "Yes."});
        let f = speaker_form(&sp, &t, &[]);
        assert_eq!(f["fields"][0]["id"], "who", "the name comes first");
        assert_eq!(
            (
                f["fields"][1]["kind"].clone(),
                f["fields"][1]["label"].clone()
            ),
            (json!("readonly"), json!("What Speaker 1 said"))
        );
        assert!(f["fields"][1]["value"]
            .as_str()
            .unwrap()
            .contains("Dolby release"));
    }

    #[test]
    fn every_review_row_without_a_form_has_a_preview() {
        let tasks = [
            json!({"text": "Send the *QC* notes"}),
            json!({"text": "Fix SSO"}),
        ];
        let speakers = [json!({"idx": 0, "name": null, "label": "Speaker 1"})];
        let mx = review_row_preview("mx", &m(json!({})), &speakers, &[]);
        assert_eq!(mx["title"], "No tasks for you");
        let ma = review_row_preview("ma", &m(json!({})), &speakers, &tasks);
        assert_eq!(
            ma["markdown"],
            "These 2 go on your list as open todos:\n\n- Send the \\*QC\\* notes\n- Fix SSO"
        );
        let md = review_row_preview("md", &m(json!({})), &speakers, &tasks[..1]);
        assert!(md["markdown"]
            .as_str()
            .unwrap()
            .starts_with("Nothing is added; this suggestion go"));
        let mf = review_row_preview("mf", &m(json!({})), &speakers, &tasks);
        let text = mf["markdown"].as_str().unwrap();
        for want in [
            "Nobody is named",
            "1 voice is not named",
            "2 tasks are still waiting",
        ] {
            assert!(text.contains(want), "{want}\n{text}");
        }
        let done = review_row_preview(
            "mf",
            &m(json!({"details_saved": true})),
            &[json!({"idx": 0, "name": "Jazer"})],
            &[],
        );
        assert!(done["markdown"]
            .as_str()
            .unwrap()
            .starts_with("Everything is reviewed"));
    }
}
