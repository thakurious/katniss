//! What the panel draws for her learning (D73, `docs/LEARNING.md` §5; `design/system/06-views-katniss.md`, "What she's
//! learned"): the Settings chip of lessons: the ones waiting for the person's yes, the ones in use, a status row (is she
//! learning, how she is doing, the last daily look-back) and each lesson's detail. Pure functions over the JSON the
//! daemon's `learn` op returns; every action is that op (D40), nothing is worked out here.

use serde_json::{json, Value};

use crate::panel_ext::glyph;

/// The Settings chip this page is.
pub const CHIP: &str = "learned";

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}

fn n(v: &Value, k: &str) -> i64 {
    v[k].as_i64().unwrap_or(0)
}

fn plural(count: i64, one: &str, many: &str) -> String {
    if count == 1 {
        format!("1 {one}")
    } else {
        format!("{count} {many}")
    }
}

/// A capability of hers (`jira:create`) as the person says it ("Jira tickets").
pub fn capability_words(cap: &str) -> String {
    let known = match cap {
        "" | "(general)" => "General",
        "jira:create" | "jira:create_issue" => "Jira tickets",
        "jira:edit" | "jira:update" | "jira:update_issue" => "Jira edits",
        "jira:comment" => "Jira comments",
        "jira:worklog" => "Jira worklogs",
        "jira:transition" | "jira:move" => "Jira moves",
        "slack:post" | "slack:post_message" => "Slack posts",
        "slack:dm" => "Slack messages",
        "gmail:compose" | "gmail:send" | "mail:compose" => "Mail drafts",
        "linkedin:post" | "social:post" => "LinkedIn posts",
        _ => "",
    };
    if !known.is_empty() {
        return known.to_string();
    }
    match cap.split_once(':') {
        Some((a, b)) => {
            let mut a = a.to_string();
            if let Some(c) = a.get_mut(0..1) {
                c.make_ascii_uppercase();
            }
            format!("{a} {}", b.replace('_', " "))
        }
        None => {
            let mut a = cap.replace('_', " ");
            if let Some(c) = a.get_mut(0..1) {
                c.make_ascii_uppercase();
            }
            a
        }
    }
}

/// A scope as a short accessory: nothing for global, the name for a person or project, the capability in words.
pub fn scope_words(scope: &str) -> String {
    match scope.split_once(':') {
        Some(("capability", c)) => capability_words(c),
        Some((_, rest)) => rest.to_string(),
        None => String::new(),
    }
}

/// What kind of lesson, in two words at most.
pub fn kind_words(kind: &str) -> &'static str {
    match kind {
        "alias" => "Name",
        "default" => "Default",
        "style" => "Style",
        "workflow" => "Skill",
        "example" => "Example",
        "extraction" => "Todo rule",
        "arming" => "Standing approval",
        "code" => "Her own change",
        _ => "Lesson",
    }
}

/// Where a lesson came from, in the person's words.
pub fn source_words(l: &Value) -> &'static str {
    match s(l, "source") {
        "taught" => "told",
        "observed" => "noticed",
        _ => "worked out",
    }
}

/// A day (`2026-12-01`) in words: "Today", "Yesterday", "Tue 1 Dec".
pub fn day_words(day: &str, today: &str) -> String {
    let parse = |d: &str| chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").ok();
    let (Some(d), Some(t)) = (parse(day), parse(today)) else {
        return day.to_string();
    };
    match (t - d).num_days() {
        0 => "Today".into(),
        1 => "Yesterday".into(),
        _ => d.format("%a %-d %b").to_string(),
    }
}

/// "today", "yesterday" or "on Tue 1 Dec": a day inside a sentence.
fn day_phrase(day: &str, today: &str) -> String {
    match day_words(day, today).as_str() {
        "Today" => "today".into(),
        "Yesterday" => "yesterday".into(),
        other => format!("on {other}"),
    }
}

fn can_keep(l: &Value) -> bool {
    !matches!(s(l, "kind"), "arming" | "code")
}

/// The status glyph of a lesson: a dashed ring while it waits for a yes; a tick when she was told; a half ring when she
/// noticed it; a dot when she worked it out.
fn lesson_glyph(l: &Value) -> Value {
    if s(l, "state") == "candidate" {
        return glyph("dashed", "");
    }
    match s(l, "source") {
        "taught" => glyph("tick", "success"),
        "observed" => glyph("half", "info"),
        _ => glyph("dot", "accent"),
    }
}

/// A lesson's actions. A candidate: ↵ keeps it (or, for what only the person can turn on, shows why she suggests it);
/// an active one: ↵ shows why she has it. Every one can be edited (Ctrl E), explained and forgotten.
pub fn actions(l: &Value) -> Vec<Value> {
    let candidate = s(l, "state") == "candidate";
    let mut out = Vec::new();
    if candidate {
        if can_keep(l) {
            let label = if s(l, "kind") == "workflow" {
                "Keep (saves it as a skill)"
            } else {
                "Keep"
            };
            out.push(json!({"id": "keep", "label": label, "keys": "enter"}));
            out.push(
                json!({"id": "edit", "label": "Edit first…", "keys": "ctrl+e", "opens": "form"}),
            );
            out.push(json!({"id": "why", "label": "Why this one", "keys": "ctrl+1"}));
        } else {
            out.push(json!({"id": "why", "label": "Why she suggests it", "keys": "enter"}));
            out.push(json!({"id": "edit", "label": "Edit the words…", "keys": "ctrl+e", "opens": "form"}));
        }
        out.push(json!({"id": "forget", "label": "No, forget it", "keys": "ctrl+delete", "style": "destructive"}));
    } else {
        out.push(json!({"id": "why", "label": "Why this one", "keys": "enter"}));
        out.push(json!({"id": "edit", "label": "Edit…", "keys": "ctrl+e", "opens": "form"}));
        out.push(json!({"id": "forget", "label": "Forget this", "keys": "ctrl+delete", "style": "destructive"}));
    }
    out
}

/// One lesson's row: its glyph, its words, at most two accessories (where it applies, how much it was used).
pub fn lesson_row(l: &Value) -> Value {
    let id = n(l, "id");
    let candidate = s(l, "state") == "candidate";
    // One accessory, so the sentence keeps most of the line: what only the person can turn on says so; else where it
    // applies when that isn't everything; an active lesson with no scope says how often it was used.
    let scope = scope_words(s(l, "scope"));
    let special = matches!(s(l, "kind"), "workflow" | "arming" | "code");
    let acc: Vec<Value> = if candidate && special {
        vec![json!({"text": kind_words(s(l, "kind")), "tone": "muted"})]
    } else if !scope.is_empty() {
        vec![json!({"text": scope, "tone": "muted"})]
    } else if !candidate && n(l, "uses") > 0 {
        vec![json!({"text": plural(n(l, "uses"), "use", "uses"), "tone": "muted"})]
    } else {
        Vec::new()
    };
    let mut row = json!({
        "id": format!("kl|{id}"),
        "title": s(l, "text"),
        "subtitle": "",
        "icon": "sparkles",
        "glyph": lesson_glyph(l),
        "group": if candidate { "Waiting for your yes" } else { "In use" },
        "accessories": acc,
        "keywords": [s(l, "kind"), s(l, "scope"), source_words(l), "lesson", "learned"],
        "actions": actions(l),
    });
    if candidate {
        row["group_tone"] = json!("warn");
    }
    row
}

/// The first row: is she learning (on / paused), with the last look-back in words; ↵ pauses or resumes.
pub fn status_row(status: &Value) -> Value {
    let paused = status["paused"]
        .as_array()
        .is_some_and(|p| p.iter().any(|x| x == "all"));
    let acc: Vec<Value> = if paused {
        vec![json!({"text": "Paused", "tone": "warn"})]
    } else {
        Vec::new()
    };
    json!({
        "id": "kl|status",
        "title": if paused { "She isn't learning right now" } else { "She learns from how you work" },
        "subtitle": "",
        "icon": "sparkles",
        "glyph": if paused { glyph("ring", "warning") } else { glyph("dot", "success") },
        "group": "Learning",
        "accessories": acc,
        "keywords": ["learning", "pause", "resume", "corrections", "learned"],
        "actions": [
            if paused {
                json!({"id": "resume", "label": "Start learning again", "keys": "enter"})
            } else {
                json!({"id": "pause", "label": "Pause learning", "keys": "enter"})
            },
        ],
    })
}

/// "Looked back on Tue 1 Dec: 2 new" and what the day's one call did.
pub fn look_back_words(status: &Value, today: &str) -> String {
    let l = &status["last_consolidation"];
    if l.is_null() {
        return "She hasn't looked back over your work yet. She does it once a day, when there is enough to learn from.".into();
    }
    let day = day_phrase(s(l, "day"), today);
    let made = n(l, "candidates");
    let err = s(l, "error");
    if !err.is_empty() {
        return format!(
            "She tried to look back on {day} and couldn't: {err}. She tries again tomorrow."
        );
    }
    match made {
        0 => format!("She looked back {day}: nothing new to learn."),
        m => format!(
            "She looked back {day}: {}.",
            plural(m, "new lesson", "new lessons")
        ),
    }
}

/// The correction rate in words, one line per capability: "Jira tickets: corrected 3 of 12 times".
pub fn rate_lines(status: &Value) -> Vec<String> {
    status["rates"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| n(r, "positive") + n(r, "negative") > 0)
        .map(|r| {
            let (neg, total) = (n(r, "negative"), n(r, "positive") + n(r, "negative"));
            let cap = capability_words(s(r, "capability"));
            if neg == 0 {
                format!("{cap}: right {}", plural(total, "time", "times"))
            } else {
                format!("{cap}: corrected {neg} of {total} times")
            }
        })
        .collect()
}

/// Every row for the chip: the status row, then what waits, then what is in use. `text` filters by words.
pub fn rows(list: &Value, status: &Value, text: &str) -> (Vec<Value>, String) {
    let needle = text.trim().to_lowercase();
    let matches = |l: &Value| {
        needle.is_empty()
            || format!("{} {} {}", s(l, "text"), s(l, "kind"), s(l, "scope"))
                .to_lowercase()
                .contains(&needle)
    };
    let all: Vec<&Value> = list["lessons"].as_array().into_iter().flatten().collect();
    let waiting: Vec<&&Value> = all
        .iter()
        .filter(|l| s(l, "state") == "candidate" && matches(l))
        .collect();
    let active: Vec<&&Value> = all
        .iter()
        .filter(|l| s(l, "state") == "active" && matches(l))
        .collect();
    let mut rows = Vec::new();
    let learning = "learning pause resume corrections learned";
    if needle.is_empty() || learning.contains(&needle) {
        rows.push(status_row(status));
    }
    rows.extend(waiting.iter().map(|l| lesson_row(l)));
    rows.extend(active.iter().map(|l| lesson_row(l)));
    let status_line = format!(
        "{} in use · {} waiting for your yes · ↵ on a waiting one keeps it",
        active.len(),
        waiting.len()
    );
    (rows, status_line)
}

/// The status row's detail: how she is doing, in words.
pub fn status_preview(status: &Value, today: &str) -> Value {
    let paused = status["paused"]
        .as_array()
        .is_some_and(|p| p.iter().any(|x| x == "all"));
    let lines = rate_lines(status);
    let mut body = String::new();
    body.push_str(&look_back_words(status, today));
    body.push_str("\n\n");
    if lines.is_empty() {
        body.push_str("**How she is doing.** Nothing to count yet: it starts when you correct, undo, edit or send what she prepares.\n");
    } else {
        body.push_str("**How she is doing**, from what you did with her work:\n\n");
        for l in lines {
            body.push_str(&format!("- {l}\n"));
        }
    }
    if n(&status["lessons"], "active") + n(&status["lessons"], "candidate") == 0 {
        body.push_str(
            "\n**Nothing learned yet.** Correct me, undo something, change a draft before you send it, or say \u{201c}from now on\u{2026}\u{201d}: \
             what repeats, I keep, and it shows up here for you to change.\n",
        );
    }
    body.push_str(
        "\nLessons are short sentences she reads before she answers. They never give her more permission: anything that \
         reaches someone else still waits for your ↵. Forgetting one is always undoable.",
    );
    let lessons = &status["lessons"];
    json!({"type": "markdown", "title": "How she learns",
           "properties": [
               {"label": "Learning", "value": if paused { "Paused" } else { "On" }, "tone": if paused { "warn" } else { "ok" }},
               {"label": "In use", "value": n(lessons, "active").to_string()},
               {"label": "Waiting for you", "value": n(lessons, "candidate").to_string(),
                "tone": if n(lessons, "candidate") > 0 { "warn" } else { "" }},
           ],
           "markdown": body})
}

/// Where a lesson came from, in words: told, noticed from N events, worked out from the day's look-back.
fn origin_words(l: &Value) -> String {
    let events = l["evidence"].as_array().map_or(0, Vec::len) as i64;
    match s(l, "source") {
        "taught" => "You told her.".into(),
        "observed" => format!(
            "She noticed it, from {}.",
            plural(events, "thing you did", "things you did")
        ),
        _ => format!(
            "She worked it out when she looked back over your work, from {}.",
            plural(events, "thing you did", "things you did")
        ),
    }
}

/// A lesson's detail. `events` are the evidence rows the daemon's `show` returned (`why` adds them as a list).
pub fn preview(l: &Value, events: &[Value], why: bool, time: &dyn Fn(i64) -> String) -> Value {
    let candidate = s(l, "state") == "candidate";
    let mut props = vec![json!({"label": "From", "value": source_words(l)})];
    let scope = scope_words(s(l, "scope"));
    props.push(json!({"label": "Applies to", "value": if scope.is_empty() { "Everything".to_string() } else { scope }}));
    if !candidate {
        props.push(json!({"label": "Used", "value": plural(n(l, "uses"), "time", "times")}));
        if n(l, "corrections") > 0 {
            props.push(json!({"label": "Corrected", "value": plural(n(l, "corrections"), "time", "times"), "tone": "warn"}));
        }
    }
    let mut body = format!("{}\n\n{}\n", s(l, "text"), origin_words(l));
    match (s(l, "kind"), candidate) {
        ("arming", _) => body.push_str(
            "\nShe won't do this by herself. To let her, turn it on on the routine's card; until then this is only a suggestion.\n",
        ),
        ("code", _) => body.push_str(
            "\nA change to her own way of working goes through her self-change path, with your yes. This is only a suggestion.\n",
        ),
        ("workflow", true) => body.push_str(
            "\nKeeping it saves the steps as a skill she can load when you ask for the job; it is only words.\n",
        ),
        (_, true) => body.push_str("\nShe doesn't use it until you keep it.\n"),
        _ => {}
    }
    if why {
        body.push_str("\n**What she saw**\n\n");
        if events.is_empty() {
            body.push_str(
                "- Nothing is kept about it any more: older events are dropped after 90 days.\n",
            );
        }
        for e in events.iter().take(8) {
            let when = time(n(e, "at"));
            let what = if s(e, "detail").is_empty() {
                s(e, "outcome")
            } else {
                s(e, "detail")
            };
            body.push_str(&format!(
                "- {when} · {} · {what}\n",
                s(e, "kind").replace('_', " ")
            ));
        }
        if events.len() > 8 {
            body.push_str(&format!("- and {} more\n", events.len() - 8));
        }
    } else {
        let key = if actions(l)
            .iter()
            .any(|a| a["id"] == "why" && a["keys"] == "enter")
        {
            "↵"
        } else {
            "Ctrl+1"
        };
        body.push_str(&format!("\nPress **{key}** to see what she saw.\n"));
    }
    json!({"type": "markdown", "title": kind_words(s(l, "kind")), "properties": props, "markdown": body})
}

/// The form that changes a lesson's words.
pub fn form(l: &Value) -> Value {
    json!({"type": "form", "title": "Edit what she learned",
           "description": "She reads this sentence before she answers. The old words come back with Undo.",
           "fields": [{"id": "text", "label": "In your words", "kind": "text", "required": true, "value": s(l, "text")}],
           "submit": {"id": "learn-save", "label": "Save", "keys": "ctrl+enter"}})
}

/// The words a toast says after each action.
pub fn toast_for(action: &str, said: &str) -> String {
    if !said.trim().is_empty() {
        return said.trim().to_string();
    }
    match action {
        "keep" => "Kept. She'll use it from now on",
        "forget" => "Forgotten",
        "edit" => "Saved",
        "pause" => "She has stopped learning until you start her again",
        "resume" => "She's learning again",
        _ => "Done",
    }
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lesson(
        id: i64,
        kind: &str,
        state: &str,
        source: &str,
        scope: &str,
        uses: i64,
        text: &str,
    ) -> Value {
        json!({"id": id, "kind": kind, "text": text, "scope": scope, "state": state, "source": source,
               "risk": "low", "evidence": [1, 2, 3], "uses": uses, "corrections": 0})
    }

    fn list() -> Value {
        json!({"lessons": [
            lesson(1, "default", "candidate", "observed", "capability:jira:create", 0, "New tickets get 3 points."),
            lesson(2, "arming", "candidate", "consolidated", "capability:jira:worklog", 0, "Worklogs go out unchanged."),
            lesson(3, "style", "active", "taught", "person:Mikrank", 12, "Write to Mikrank casually."),
            lesson(4, "alias", "active", "observed", "global", 0, "When you hear \"Mitrang\", the person means \"Mikrank\"."),
            lesson(5, "default", "active", "consolidated", "global", 1, "Keep replies to two sentences."),
            lesson(6, "workflow", "candidate", "consolidated", "global", 0, "Cut a release."),
        ]})
    }

    fn status() -> Value {
        json!({"events": {"edited": 5}, "lessons": {"active": 3, "candidate": 3}, "paused": [],
               "rates": [{"capability": "jira:create", "positive": 9, "negative": 3, "rate": 0.25},
                         {"capability": "slack:post_message", "positive": 4, "negative": 0, "rate": 0.0},
                         {"capability": "", "positive": 0, "negative": 0, "rate": 0.0}],
               "last_consolidation": {"day": "2026-12-01", "calls": 1, "candidates": 2, "error": null}})
    }

    #[test]
    fn the_page_has_the_status_row_first_then_what_waits_then_what_is_in_use() {
        let (rows, line) = rows(&list(), &status(), "");
        let ids: Vec<&str> = rows.iter().map(|r| r["id"].as_str().unwrap()).collect();
        assert_eq!(
            ids,
            ["kl|status", "kl|1", "kl|2", "kl|6", "kl|3", "kl|4", "kl|5"]
        );
        let groups: Vec<&str> = rows.iter().map(|r| r["group"].as_str().unwrap()).collect();
        assert_eq!(groups[0], "Learning");
        assert_eq!(groups[1], "Waiting for your yes");
        assert_eq!(groups[4], "In use");
        assert_eq!(rows[1]["group_tone"], "warn");
        assert_eq!(
            line,
            "3 in use · 3 waiting for your yes · ↵ on a waiting one keeps it"
        );
        // Typing filters by words; the status row stays only when the words are about learning.
        let (f, _) = rows_of("mikrank");
        assert_eq!(
            f.iter()
                .map(|r| r["id"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["kl|3", "kl|4"]
        );
        let (f, _) = rows_of("pause");
        assert_eq!(f[0]["id"], "kl|status");
    }

    fn rows_of(text: &str) -> (Vec<Value>, String) {
        rows(&list(), &status(), text)
    }

    #[test]
    fn rows_follow_the_design_system_one_line_two_accessories_a_glyph_dates_in_words() {
        let (all, _) = rows_of("");
        for r in &all {
            let acc = r["accessories"].as_array().unwrap();
            assert!(acc.len() <= 1, "a lesson's sentence keeps its room: {r}");
            assert!(
                r["glyph"]["kind"].is_string(),
                "a status glyph, not a status word: {r}"
            );
            assert_eq!(r["subtitle"], "", "one line: {r}");
            for a in acc {
                let t = a["text"].as_str().unwrap();
                assert!(!t.contains("2026-"), "dates are words: {t}");
                assert!(
                    !["Waiting", "Active", "Candidate"].contains(&t),
                    "a glyph says the state: {t}"
                );
            }
            for a in r["actions"].as_array().unwrap() {
                let k = a["keys"].as_str().unwrap_or("");
                assert!(
                    [
                        "",
                        "enter",
                        "ctrl+enter",
                        "shift+enter",
                        "ctrl+e",
                        "ctrl+delete",
                        "ctrl+1",
                        "ctrl+2"
                    ]
                    .contains(&k),
                    "keys only from the pool: {a}"
                );
            }
        }
        // The glyph says where it came from: told, noticed, worked out, waiting.
        let g = |id: &str| all.iter().find(|r| r["id"] == id).unwrap()["glyph"].clone();
        assert_eq!(g("kl|3"), glyph("tick", "success"));
        assert_eq!(g("kl|4"), glyph("half", "info"));
        assert_eq!(g("kl|5"), glyph("dot", "accent"));
        assert_eq!(g("kl|1"), glyph("dashed", ""));
        // A scope that isn't global and the uses are the two accessories of an active lesson.
        let acc3: Vec<&str> = all.iter().find(|r| r["id"] == "kl|3").unwrap()["accessories"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a["text"].as_str().unwrap())
            .collect();
        assert_eq!(
            acc3,
            ["Mikrank"],
            "one accessory keeps the sentence its room"
        );
        let acc1: Vec<&str> = all.iter().find(|r| r["id"] == "kl|1").unwrap()["accessories"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a["text"].as_str().unwrap())
            .collect();
        assert_eq!(acc1, ["Jira tickets"]);
        let acc_of = |id: &str| -> Vec<String> {
            all.iter().find(|r| r["id"] == id).unwrap()["accessories"]
                .as_array()
                .unwrap()
                .iter()
                .map(|a| a["text"].as_str().unwrap().to_string())
                .collect()
        };
        assert_eq!(
            acc_of("kl|2"),
            ["Standing approval"],
            "what only the person can turn on says so"
        );
        assert_eq!(acc_of("kl|6"), ["Skill"]);
        assert_eq!(
            acc_of("kl|4"),
            Vec::<String>::new(),
            "no scope and never used: nothing"
        );
        assert_eq!(acc_of("kl|5"), ["1 use"], "no scope: how often it was used");
    }

    #[test]
    fn a_waiting_lesson_is_kept_with_enter_what_only_the_person_turns_on_is_explained_instead() {
        let a = |id: i64| {
            actions(
                list()["lessons"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|l| l["id"] == id)
                    .unwrap(),
            )
        };
        let ids = |v: &[Value]| {
            v.iter()
                .map(|x| x["id"].as_str().unwrap().to_string())
                .collect::<Vec<_>>()
        };
        let keep = a(1);
        assert_eq!(ids(&keep), ["keep", "edit", "why", "forget"]);
        assert_eq!(keep[0]["keys"], "enter");
        assert_eq!(keep[3]["style"], "destructive");
        let arming = a(2);
        assert_eq!(
            ids(&arming),
            ["why", "edit", "forget"],
            "no Keep for a standing approval"
        );
        assert_eq!(arming[0]["keys"], "enter");
        assert!(
            a(6)[0]["label"].as_str().unwrap().contains("skill"),
            "a workflow says it saves a skill"
        );
        let active = a(3);
        assert_eq!(ids(&active), ["why", "edit", "forget"]);
        assert_eq!(active[0]["keys"], "enter");
        assert_eq!(
            (active[1]["keys"].as_str(), active[1]["opens"].as_str()),
            (Some("ctrl+e"), Some("form"))
        );
        assert_eq!(active[2]["keys"], "ctrl+delete");
    }

    #[test]
    fn the_status_row_pauses_or_resumes_and_says_when_she_last_looked_back() {
        let on = status_row(&status());
        assert_eq!(on["actions"][0]["id"], "pause");
        assert!(
            on["accessories"].as_array().unwrap().is_empty(),
            "the look-back is in its detail, the title keeps the row"
        );
        let mut p = status();
        p["paused"] = json!(["all"]);
        let off = status_row(&p);
        assert_eq!(off["actions"][0]["id"], "resume");
        assert_eq!(off["accessories"][0]["text"], "Paused");
        assert_eq!(off["accessories"].as_array().unwrap().len(), 1);
        let mut none = status();
        none["last_consolidation"] = Value::Null;
        assert!(look_back_words(&none, "2026-12-02").contains("hasn't looked back"));
        assert_eq!(
            look_back_words(&status(), "2026-12-02"),
            "She looked back yesterday: 2 new lessons."
        );
        let mut e = status();
        e["last_consolidation"] =
            json!({"day": "2026-11-25", "calls": 1, "candidates": 0, "error": "over budget"});
        assert!(
            look_back_words(&e, "2026-12-02").contains("on Wed 25 Nov")
                && look_back_words(&e, "2026-12-02").contains("over budget")
        );
    }

    #[test]
    fn the_correction_rate_is_said_in_words_per_capability() {
        assert_eq!(
            rate_lines(&status()),
            [
                "Jira tickets: corrected 3 of 12 times",
                "Slack posts: right 4 times"
            ],
            "a capability with nothing counted is left out"
        );
        let p = status_preview(&status(), "2026-12-02");
        let md = p["markdown"].as_str().unwrap();
        assert!(
            md.contains("- Jira tickets: corrected 3 of 12 times")
                && md.contains("looked back yesterday")
        );
        assert_eq!(p["properties"][0]["value"], "On");
        let none = status_preview(&json!({"paused": ["all"], "lessons": {}}), "2026-12-02");
        assert!(none["markdown"]
            .as_str()
            .unwrap()
            .contains("Nothing to count yet"));
        assert_eq!(none["properties"][0]["value"], "Paused");
        assert!(none["markdown"]
            .as_str()
            .unwrap()
            .contains("Nothing learned yet"));
        assert!(
            !p["markdown"]
                .as_str()
                .unwrap()
                .contains("Nothing learned yet"),
            "not once she has lessons"
        );
    }

    #[test]
    fn a_lessons_detail_says_where_it_came_from_what_it_was_used_for_and_what_she_saw() {
        let l = lesson(
            3,
            "style",
            "active",
            "taught",
            "person:Mikrank",
            12,
            "Write to Mikrank casually.",
        );
        let t = |ts: i64| format!("t{ts}");
        let p = preview(&l, &[], false, &t);
        let md = p["markdown"].as_str().unwrap();
        assert!(md.starts_with("Write to Mikrank casually.") && md.contains("You told her."));
        assert!(
            md.contains("Press **↵** to see what she saw"),
            "an active lesson's ↵ is Why this one"
        );
        let vals: Vec<(&str, &str)> = p["properties"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| (x["label"].as_str().unwrap(), x["value"].as_str().unwrap()))
            .collect();
        assert!(vals.contains(&("Applies to", "Mikrank")) && vals.contains(&("Used", "12 times")));
        let ev = vec![
            json!({"at": 5, "kind": "edited", "outcome": "tone=casual", "detail": "tone: formal → casual"}),
            json!({"at": 6, "kind": "heard_fix", "outcome": "a->b", "detail": ""}),
        ];
        let hint = |l: &Value| {
            preview(l, &[], false, &t)["markdown"]
                .as_str()
                .unwrap()
                .to_string()
        };
        assert!(hint(&lesson(
            1,
            "default",
            "candidate",
            "observed",
            "global",
            0,
            "x y z"
        ))
        .contains("**Ctrl+1**"));
        assert!(hint(&lesson(
            2,
            "arming",
            "candidate",
            "observed",
            "global",
            0,
            "x y z"
        ))
        .contains("**↵**"));
        let why = preview(
            &lesson(1, "default", "candidate", "observed", "global", 0, "x y z"),
            &ev,
            true,
            &t,
        );
        let md = why["markdown"].as_str().unwrap();
        assert!(md.contains("She noticed it, from 3 things you did."));
        assert!(
            md.contains("- t5 · edited · tone: formal → casual")
                && md.contains("- t6 · heard fix · a->b")
        );
        assert!(md.contains("She doesn't use it until you keep it."));
        let arming = preview(
            &lesson(
                2,
                "arming",
                "candidate",
                "consolidated",
                "global",
                0,
                "x y z",
            ),
            &[],
            true,
            &t,
        );
        assert!(arming["markdown"]
            .as_str()
            .unwrap()
            .contains("turn it on on the routine's card"));
        assert!(arming["markdown"]
            .as_str()
            .unwrap()
            .contains("older events are dropped after 90 days"));
    }

    #[test]
    fn the_edit_form_carries_the_words_and_saves_with_ctrl_enter() {
        let f = form(&lesson(
            3,
            "style",
            "active",
            "taught",
            "global",
            0,
            "Be brief.",
        ));
        assert_eq!(f["type"], "form");
        assert_eq!(f["fields"][0]["value"], "Be brief.");
        assert_eq!(f["submit"]["id"], "learn-save");
        assert_eq!(f["submit"]["keys"], "ctrl+enter");
    }

    #[test]
    fn capabilities_and_scopes_are_said_as_the_person_says_them() {
        assert_eq!(capability_words("jira:create"), "Jira tickets");
        assert_eq!(capability_words("notion:new_page"), "Notion new page");
        assert_eq!(capability_words(""), "General");
        assert_eq!(scope_words("global"), "");
        assert_eq!(scope_words("project:katniss"), "katniss");
        assert_eq!(scope_words("capability:jira:create"), "Jira tickets");
        assert_eq!(day_words("2026-12-02", "2026-12-02"), "Today");
        assert_eq!(day_words("nonsense", "2026-12-02"), "nonsense");
        assert_eq!(toast_for("forget", ""), "Forgotten");
        assert_eq!(toast_for("keep", "Kept it."), "Kept it.");
    }
}
