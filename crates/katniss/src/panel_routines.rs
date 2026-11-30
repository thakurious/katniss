//! What the panel draws for routines (PLAN A26.8, the canvas "Katniss routines" 3A–3C): the Routines view (a row per
//! routine, its detail, its actions) and a routine's log (pushed, a row per thing it did). Pure functions over the
//! JSON the daemon's `routine` op returns; every action is that op (D40).

use serde_json::{json, Value};

use crate::panel_ext::glyph;

/// Which scope a routine belongs to: needs (waiting for the person, holding, a failed check), running, paused, draft.
pub fn section(r: &Value) -> &'static str {
    let waiting = r["waiting"].as_array().map_or(0, Vec::len);
    let holding = !r["holding"].is_null();
    match r["state"].as_str().unwrap_or("") {
        _ if waiting > 0 || holding => "needs",
        "live" | "checking" => "running",
        // An ended one sits with the paused: nothing runs, its card and log are kept.
        "paused" | "ended" => "paused",
        _ => "draft",
    }
}

fn state_glyph(r: &Value) -> Value {
    match (section(r), r["state"].as_str().unwrap_or("")) {
        ("needs", _) => glyph("ring", "warning"),
        (_, "live") => glyph("half", "success"),
        (_, "checking") => glyph("half", "info"),
        (_, "paused") => glyph("ring", ""),
        (_, "ended") => glyph("tick", "success"),
        _ => glyph("dashed", ""),
    }
}

fn plural(n: usize, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {many}")
    }
}

/// One routine's row: its glyph, its name, at most two accessories (what waits, else its trigger or its state).
pub fn row(r: &Value) -> Value {
    let id = r["routine"].as_i64().unwrap_or(0);
    let waiting = r["waiting"].as_array().map_or(0, Vec::len);
    let mut acc: Vec<Value> = Vec::new();
    if waiting > 0 {
        acc.push(json!({"text": format!("{waiting} waiting"), "tone": "warn"}));
    } else if !r["holding"].is_null() {
        acc.push(json!({"text": "Holding", "tone": "warn"}));
    }
    acc.push(match r["state"].as_str().unwrap_or("") {
        "live" => json!({"text": r["trigger"].as_str().unwrap_or(""), "tone": "muted"}),
        "checking" => json!({"text": "Checking", "tone": "info"}),
        "paused" => json!({"text": "Paused", "tone": "muted"}),
        "ended" => json!({"text": "Ended", "tone": "muted"}),
        _ => json!({"text": "Draft", "tone": "muted"}),
    });
    // A live one with an end time says when it ends, in place of its trigger.
    if r["state"] == "live" {
        if let (Some(u), Some(last)) = (r["until"].as_str(), acc.last_mut()) {
            *last = json!({"text": format!("Ends {u}"), "tone": "muted"});
        }
    }
    let group = match (section(r), r["state"].as_str()) {
        ("needs", _) => "Needs you",
        ("running", _) => "Running",
        ("paused", Some("ended")) => "Ended",
        ("paused", _) => "Paused",
        _ => "Drafts",
    };
    let mut row = json!({
        "id": format!("rt|{id}"),
        "title": r["name"].as_str().unwrap_or("Routine"),
        "subtitle": "",
        "icon": "refresh-cw",
        "glyph": state_glyph(r),
        "group": group,
        "accessories": acc,
        "keywords": [r["trigger"], r["card"]["purpose"], "routine"],
        "actions": actions(r),
    });
    if group == "Needs you" {
        row["group_tone"] = json!("warn");
    }
    row
}

/// Its actions, the primary first (↵ is what the state makes most likely): answer what waits, resume, start, or the log.
pub fn actions(r: &Value) -> Vec<Value> {
    let id = r["routine"].as_i64().unwrap_or(0);
    let state = r["state"].as_str().unwrap_or("");
    let waiting = r["waiting"].as_array().map_or(0, Vec::len) > 0;
    let log = json!({"id": "log", "label": "Open the log", "push": {"view_id": "routine_log", "params": {"routine": id}}});
    let primary = if waiting {
        json!({"id": "answer", "label": "Answer in her console…"})
    } else {
        match state {
            "paused" => json!({"id": "resume", "label": "Resume"}),
            "ended" => json!({"id": "again", "label": "Run it again…"}),
            "draft" => json!({"id": "start", "label": "Start (checks it first)"}),
            _ => log.clone(),
        }
    };
    let mut out = vec![primary.clone()];
    out[0]["keys"] = json!("enter");
    if primary["id"] != "log" {
        let mut l = log;
        l["keys"] = json!("ctrl+enter");
        out.push(l);
    }
    out.push(json!({"id": "change", "label": "Change with Katniss…", "keys": "shift+enter"}));
    let mut numbered: Vec<Value> = Vec::new();
    match state {
        "live" => numbered.push(json!({"id": "pause", "label": "Pause"})),
        "paused" if primary["id"] != "resume" => {
            numbered.push(json!({"id": "resume", "label": "Resume"}))
        }
        _ => {}
    }
    if state == "live" {
        numbered.push(json!({"id": "run", "label": "Run now"}));
    }
    numbered.push(json!({"id": "check", "label": "Check it now"}));
    numbered.push(json!({"id": "rehearse", "label": "Rehearse on yesterday"}));
    numbered.push(json!({"id": "rules", "label": "Rules and history",
                         "push": {"view_id": "routine_rules", "params": {"routine": id}}}));
    for (i, mut a) in numbered.into_iter().enumerate() {
        a["keys"] = json!(format!("ctrl+{}", i + 1));
        out.push(a);
    }
    out.push(
        json!({"id": "remove", "label": "Remove", "keys": "ctrl+delete", "style": "destructive"}),
    );
    out
}

fn list_words(card: &Value, key: &str) -> String {
    let items: Vec<String> = card[key]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|x| {
            x.as_str().map(str::to_string).or_else(|| {
                let tool = x["tool"].as_str()?;
                let when = x["when"].as_str().unwrap_or("").trim();
                Some(if when.is_empty() {
                    tool.replace('_', " ")
                } else {
                    format!("{} ({when})", tool.replace('_', " "))
                })
            })
        })
        .collect();
    if items.is_empty() {
        "Nothing".into()
    } else {
        items.join("; ")
    }
}

fn hours_words(card: &Value) -> String {
    let h = &card["hours"];
    if h.is_null() {
        return "Any time the laptop is awake".into();
    }
    format!(
        "{} to {}, {}, while the laptop is awake",
        h["from"].as_str().unwrap_or(""),
        h["to"].as_str().unwrap_or(""),
        h["days"]
            .as_array()
            .map(|d| d
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(" "))
            .unwrap_or_default()
    )
}

fn today_words(r: &Value) -> String {
    let ev = &r["today"]["events"];
    let n = |k: &str| ev[k].as_i64().unwrap_or(0) as usize;
    let mut parts = Vec::new();
    for (k, one, many) in [
        ("acted", "done", "done"),
        ("drafted", "draft", "drafts"),
        ("asked", "question", "questions"),
        ("handed", "handed on", "handed on"),
        ("passed", "let pass", "let pass"),
    ] {
        if n(k) > 0 {
            parts.push(plural(n(k), one, many));
        }
    }
    if parts.is_empty() {
        "Nothing yet".into()
    } else {
        parts.join(" · ")
    }
}

/// The detail of a routine (3A): its state and trigger as tags, then what waits, today, what it may do, its hours and
/// cost; its rules as a numbered list and the last few things it did.
pub fn preview(r: &Value, time: &dyn Fn(i64) -> String) -> Value {
    let card = &r["card"];
    let state = r["state"].as_str().unwrap_or("");
    let (word, tone) = match (section(r), state) {
        ("needs", "live") => ("Live · needs you", "warn"),
        (_, "live") => ("Live", "success"),
        (_, "checking") => ("Checking", "info"),
        (_, "paused") => ("Paused", "muted"),
        (_, "ended") => ("Ended", "muted"),
        _ => ("Draft", "muted"),
    };
    let mut props = vec![
        json!({"label": "Status", "value": word, "tone": tone}),
        json!({"label": if card["trigger"]["kind"] == "source" { "Watches" } else { "When" },
        "value": match card["trigger"]["where"].as_str().filter(|w| !w.is_empty()) {
            Some(w) => format!("{} · {w}", r["trigger"].as_str().unwrap_or("")),
            None => r["trigger"].as_str().unwrap_or("").to_string(),
        }}),
    ];
    if let Some(n) = r["next_at"].as_i64() {
        props.push(json!({"label": "Next", "value": time(n)}));
    }
    if let Some(u) = r["until"].as_str() {
        props.push(json!({"label": if state == "ended" { "Ended" } else { "Ends" }, "value": u}));
    }
    if let Some(h) = r["holding"].as_str() {
        props.push(json!({"label": "Holding", "value": h, "tone": "warn"}));
    } else if let Some(n) = r["note"].as_str().filter(|_| state != "live") {
        props.push(json!({"label": "Why", "value": n}));
    }
    for w in r["waiting"].as_array().into_iter().flatten() {
        props.push(
            json!({"label": if w["kind"] == "asked" { "Asks" } else { "Draft" },
                          "value": w["title"].as_str().unwrap_or(""), "tone": "warn"}),
        );
    }
    props.push(json!({"label": "Today", "value": today_words(r)}));
    props.push(json!({"label": "On its own", "value": list_words(card, "on_its_own")}));
    props.push(json!({"label": "Asks first", "value": list_words(card, "asks_first")}));
    props.push(json!({"label": "Never", "value": list_words(card, "never")}));
    props.push(json!({"label": "Runs", "value": hours_words(card)}));
    props.push(json!({"label": "Costs", "value": format!("{} requests today · stops at {}",
        r["today"]["requests"].as_i64().unwrap_or(0), card["daily_requests"].as_i64().unwrap_or(50))}));
    if r["check"]["ok"] == json!(false) {
        let problems: Vec<&str> = r["check"]["result"]["problems"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        props.push(json!({"label": "Check", "value": problems.join(" "), "tone": "warn"}));
    }
    let mut md = format!("{}\n\n## Rules\n\n", card["purpose"].as_str().unwrap_or(""));
    for (i, rule) in card["rules"].as_array().into_iter().flatten().enumerate() {
        md.push_str(&format!("{}. {}\n", i + 1, rule.as_str().unwrap_or("")));
    }
    let recent: Vec<String> = r["recent"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|e| e["rehearsal"] != json!(true))
        .take(5)
        .map(|e| {
            format!(
                "- `{}` {}",
                time(e["at"].as_i64().unwrap_or(0)),
                e["title"].as_str().unwrap_or("")
            )
        })
        .collect();
    if !recent.is_empty() {
        md.push_str("\n## Recent\n\n");
        md.push_str(&recent.join("\n"));
        md.push('\n');
    }
    json!({"type": "markdown", "title": r["name"].as_str().unwrap_or("Routine"),
           "tags": [{"text": format!("version {}", r["version"].as_i64().unwrap_or(1)), "tone": "muted"}],
           "properties": props, "markdown": md})
}

/// The scopes' rows and counts, and the status line ("5 routines · 2 need you").
pub fn rows(list: &[Value], chip: &str) -> (Vec<Value>, String, Value) {
    let mut sorted: Vec<&Value> = list.iter().collect();
    let order = |r: &Value| match section(r) {
        "needs" => 0,
        "running" => 1,
        "paused" => 2,
        _ => 3,
    };
    sorted.sort_by_key(|r| order(r));
    let count = |s: &str| list.iter().filter(|r| section(r) == s).count();
    let rows: Vec<Value> = sorted
        .iter()
        .filter(|r| chip == "all" || section(r) == chip)
        .map(|r| row(r))
        .collect();
    let needs = count("needs");
    let status = if list.is_empty() {
        "No routines yet · ask Katniss for one".to_string()
    } else if needs > 0 {
        format!(
            "{} · {needs} need you",
            plural(list.len(), "routine", "routines")
        )
    } else {
        plural(list.len(), "routine", "routines")
    };
    let counts = json!({"all": list.len(), "needs": needs, "running": count("running"),
                        "paused": count("paused"), "draft": count("draft")});
    (rows, status, counts)
}

fn event_glyph(e: &Value) -> Value {
    match (e["kind"].as_str().unwrap_or(""), e["state"].as_str()) {
        (_, Some("open")) => glyph("ring", "warning"),
        ("acted" | "handed" | "started" | "resumed", _) | ("check", _)
            if e["level"] != "needs_you" =>
        {
            glyph("tick", "success")
        }
        ("error" | "stopped", _) => glyph("ring", "danger"),
        ("passed", _) => glyph("dashed", ""),
        _ => glyph("ring", ""),
    }
}

/// One line of a routine's log (3B): what it did, when; a question or draft still waiting says so.
pub fn log_row(e: &Value, time: &dyn Fn(i64) -> String) -> Value {
    let acc = if e["state"] == "open" {
        json!({"text": "Waiting", "tone": "warn"})
    } else {
        json!({"text": time(e["at"].as_i64().unwrap_or(0)), "tone": "muted"})
    };
    json!({"id": format!("rl|{}", e["event"]), "title": e["title"].as_str().unwrap_or(""), "subtitle": "",
           "icon": "list", "glyph": event_glyph(e), "accessories": [acc],
           "keywords": [e["kind"], e["detail"]["why"], e["answer"]], "actions": []})
}

/// A log line's detail: what it did and why, the rule, what it sent, the person's answer.
pub fn log_preview(e: &Value, time: &dyn Fn(i64) -> String) -> Value {
    let d = &e["detail"];
    let kind = e["kind"].as_str().unwrap_or("");
    let did = match kind {
        "acted" => "Did it on its own",
        "drafted" => "Drafted it for you",
        "handed" => "Handed it on",
        "passed" => "Let it pass",
        "asked" => "Asked you",
        "check" => "Its check",
        "error" => "A run failed",
        _ => "Noted",
    };
    let mut props = vec![
        json!({"label": "What", "value": did}),
        json!({"label": "When", "value": time(e["at"].as_i64().unwrap_or(0))}),
    ];
    for (label, key) in [
        ("Why", "why"),
        ("Context", "context"),
        ("Would", "would"),
        ("About", "about"),
    ] {
        if let Some(v) = d[key].as_str().filter(|s| !s.trim().is_empty()) {
            props.push(json!({"label": label, "value": v}));
        }
    }
    if !d["rule"].is_null() {
        props.push(json!({"label": "Rule", "value": d["rule"].to_string().trim_matches('"')}));
    }
    if let Some(a) = e["answer"].as_str() {
        props.push(json!({"label": "You said", "value": a}));
    }
    let mut md = String::new();
    if let Some(s) = d["detail"]
        .as_str()
        .or(d["preview"].as_str())
        .filter(|s| !s.trim().is_empty())
    {
        md.push_str(&format!(
            "## {}\n\n{s}\n",
            if kind == "drafted" {
                "The draft"
            } else {
                "Sent"
            }
        ));
    }
    if let Some(p) = d["problems"].as_array().filter(|p| !p.is_empty()) {
        md.push_str("## Problems\n\n");
        for x in p {
            md.push_str(&format!("- {}\n", x.as_str().unwrap_or("")));
        }
    }
    json!({"type": "markdown", "title": e["title"].as_str().unwrap_or(""), "properties": props, "markdown": md})
}

/// Its rules (3C), numbered as she and the person point at them ("drop rule 3").
pub fn rule_rows(v: &Value) -> Vec<Value> {
    let id = v["routine"].as_i64().unwrap_or(0);
    v["rules"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .map(|(i, r)| {
            json!({"id": format!("rr|{id}|{}", i + 1), "title": format!("{}. {}", i + 1, r.as_str().unwrap_or("")),
                   "subtitle": "", "icon": "list-checks", "group": "Rules",
                   "accessories": [], "keywords": [format!("rule {}", i + 1)],
                   "actions": [{"id": "change", "label": "Change with Katniss…", "keys": "enter"}]})
        })
        .collect()
}

/// When a rule came in: the newest version whose changes added it.
fn rule_since(v: &Value, text: &str) -> Option<i64> {
    v["versions"]
        .as_array()?
        .iter()
        .rev()
        .find(|x| {
            x["changes"].as_array().is_some_and(|c| {
                c.iter()
                    .any(|l| l.as_str() == Some(&format!("+ rule: {text}")))
                    || (x["changes"][0] == "first version")
            })
        })
        .and_then(|x| x["version"].as_i64())
}

pub fn rule_preview(v: &Value, n: usize, time: &dyn Fn(i64) -> String) -> Value {
    let text = v["rules"][n.saturating_sub(1)].as_str().unwrap_or("");
    let mut props = vec![json!({"label": "Rule", "value": n.to_string()})];
    if let Some(ver) = rule_since(v, text) {
        let at = v["versions"]
            .as_array()
            .and_then(|a| a.iter().find(|x| x["version"] == ver))
            .and_then(|x| x["at"].as_i64())
            .map(time)
            .unwrap_or_default();
        props.push(json!({"label": "Since", "value": format!("version {ver} · {at}")}));
    }
    json!({"type": "markdown", "title": format!("Rule {n}"), "properties": props,
           "markdown": format!("{text}\n\n*↵ changes it with Katniss: say what it should say instead.*")})
}

/// Its versions (3C), newest first, each with why and when; the started one ticked.
pub fn version_rows(v: &Value, time: &dyn Fn(i64) -> String) -> Vec<Value> {
    let id = v["routine"].as_i64().unwrap_or(0);
    v["versions"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|x| {
            let n = x["version"].as_i64().unwrap_or(0);
            let why = x["why"].as_str().filter(|w| !w.is_empty()).unwrap_or_else(|| {
                x["changes"][0].as_str().unwrap_or("")
            });
            json!({"id": format!("rv|{id}|{n}"), "title": format!("Version {n} · {why}"), "subtitle": "",
                   "icon": "list", "group": "History",
                   "glyph": if x["started"] == json!(true) { glyph("tick", "success") } else { glyph("ring", "") },
                   "accessories": [{"text": time(x["at"].as_i64().unwrap_or(0)), "tone": "muted"}],
                   "keywords": x["changes"], "actions": []})
        })
        .collect()
}

pub fn version_preview(v: &Value, n: i64, time: &dyn Fn(i64) -> String) -> Value {
    let Some(x) = v["versions"]
        .as_array()
        .and_then(|a| a.iter().find(|x| x["version"] == n))
    else {
        return json!({"type": "markdown", "markdown": "This version is gone."});
    };
    let mut props = vec![json!({"label": "When", "value": time(x["at"].as_i64().unwrap_or(0))})];
    if let Some(w) = x["why"].as_str() {
        props.push(json!({"label": "Why", "value": w}));
    }
    if x["started"] == json!(true) {
        props.push(
            json!({"label": "Started", "value": "The version you started", "tone": "success"}),
        );
    }
    let lines: Vec<&str> = x["changes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    json!({"type": "markdown", "title": format!("Version {n}"), "properties": props,
           "markdown": format!("## What changed\n\n```diff\n{}\n```\n", lines.join("\n"))})
}

/// The row Settings → Agents carries for routines (3D): how many, what needs the person; ↵ opens the manager.
pub fn settings_row(list: &Value) -> Value {
    let rows: Vec<Value> = list["routines"].as_array().cloned().unwrap_or_default();
    let needs = rows.iter().filter(|r| section(r) == "needs").count();
    let mut acc = Vec::new();
    if needs > 0 {
        acc.push(json!({"text": format!("{needs} need you"), "tone": "warn"}));
    }
    acc.push(json!({"text": rows.len().to_string(), "tone": "muted"}));
    json!({"id": "rtset", "title": "Your routines", "subtitle": "", "icon": "refresh-cw", "accessories": acc,
           "keywords": ["routine", "routines", "bots", "automation"],
           "actions": [{"id": "open", "label": "Open Routines", "keys": "enter", "push": {"view_id": "routines", "params": {}}}]})
}

/// The command in the panel's search (3A: "routines" opens it).
pub fn command() -> Value {
    json!({"id": "routines", "name": "Routines", "subtitle": "What Katniss keeps doing on her own: status, log, pause",
           "keywords": ["routine", "routines", "bot", "bots", "automation", "schedule", "recurring", "katniss"],
           "opens_view": "routines", "icon": "refresh-cw"})
}

pub fn views() -> Vec<Value> {
    vec![
        json!({"id": "routines", "title": "Routines", "placeholder": "Filter routines", "layout": "list-preview",
               "default_chip": "all",
               "chips": [{"id": "all", "label": "All"}, {"id": "needs", "label": "Needs you"},
                         {"id": "running", "label": "Running"}, {"id": "paused", "label": "Paused"},
                         {"id": "draft", "label": "Drafts"}],
               "empty": {"title": "No routines yet", "subtitle": "Ask Katniss to keep doing something for you, like \u{201c}every weekday at 9:30 tell me what's due\u{201d}, or type /routine in her console"}}),
        json!({"id": "routine_rules", "title": "Rules", "placeholder": "Filter rules and versions", "layout": "list-preview",
               "default_chip": "rules",
               "chips": [{"id": "rules", "label": "Rules"}, {"id": "history", "label": "History"}],
               "empty": {"title": "No rules yet", "subtitle": "A routine's rules are what you agreed with Katniss; change them by talking to her."}}),
        json!({"id": "routine_log", "title": "Log", "placeholder": "Filter the log", "layout": "list-preview",
               "default_chip": "all",
               "chips": [{"id": "all", "label": "All"}, {"id": "waiting", "label": "Waiting"},
                         {"id": "acted", "label": "Done"}, {"id": "asked", "label": "Asked"},
                         {"id": "passed", "label": "Let pass"}, {"id": "error", "label": "Errors"}],
               "empty": {"title": "Nothing yet", "subtitle": "What this routine sees and does appears here, with why."}}),
    ]
}

/// The words a typed request to her console carries for "Change with Katniss…" and "Answer in her console…".
pub fn console_words(r: &Value, action: &str) -> String {
    let name = r["name"].as_str().unwrap_or("the routine");
    match action {
        "answer" => format!("What is {name} waiting on?"),
        "again" => format!("My routine {name} ended; I want it running again with a new end time."),
        _ => format!("About my routine {name}: "),
    }
}

/// A moment as a row says it: "13:02" today, "Fri 13:02" within the week, "27 Nov" before.
pub fn when(ts: i64) -> String {
    use chrono::{Local, TimeZone};
    let Some(t) = Local.timestamp_opt(ts, 0).single() else {
        return String::new();
    };
    let days = (Local::now().date_naive() - t.date_naive()).num_days();
    match days {
        0 => t.format("%H:%M").to_string(),
        1..=6 => t.format("%a %H:%M").to_string(),
        _ => t.format("%-d %b").to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(state: &str, waiting: usize) -> Value {
        json!({"routine": 4, "name": "Slack desk", "state": state, "version": 2, "trigger": "Slack, every 1 min",
               "card": {"purpose": "Answer payout questions.", "trigger": {"kind": "source", "where": "#artist-support"},
                        "rules": ["FAQ answers: reply in the thread.", "Else ask."],
                        "on_its_own": [{"tool": "slack_post_message", "when": "rule 1"}], "asks_first": [], "never": ["Promise a date."],
                        "daily_requests": 150, "hours": null},
               "waiting": (0..waiting).map(|i| json!({"event": i, "kind": "asked", "title": "Who answers Kabir?"})).collect::<Vec<_>>(),
               "today": {"events": {"acted": 7, "asked": 1}, "requests": 31}, "holding": null,
               "recent": [{"at": 100, "title": "Answered Mara", "rehearsal": false}]})
    }

    fn t(_: i64) -> String {
        "13:02".into()
    }

    #[test]
    fn a_row_is_one_line_with_its_glyph_and_at_most_two_accessories() {
        let row = row(&r("live", 1));
        assert_eq!(row["group"], "Needs you");
        assert_eq!(row["glyph"], json!({"kind": "ring", "tone": "warning"}));
        let acc = row["accessories"].as_array().unwrap();
        assert!(acc.len() <= 2);
        assert_eq!(acc[0]["text"], "1 waiting");
        assert_eq!(row["actions"][0]["keys"], "enter");
        assert_eq!(row["actions"][0]["id"], "answer");
        let ended = super::row(&r("ended", 0));
        assert_eq!(ended["group"], "Ended");
        assert_eq!(ended["actions"][0]["id"], "again");
        assert!(!ended["actions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["id"] == "resume"));
        let mut ends = r("live", 0);
        ends["until"] = json!("today 20:00");
        assert_eq!(
            super::row(&ends)["accessories"][0]["text"],
            "Ends today 20:00"
        );
        let quiet = super::row(&r("live", 0));
        assert_eq!(quiet["group"], "Running");
        assert_eq!(quiet["actions"][0]["id"], "log");
        assert_eq!(quiet["actions"][0]["push"]["view_id"], "routine_log");
        let keys: Vec<&str> = quiet["actions"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|a| a["keys"].as_str())
            .collect();
        let mut u = keys.clone();
        u.sort();
        u.dedup();
        assert_eq!(u.len(), keys.len(), "one key each: {keys:?}");
        assert_eq!(super::row(&r("paused", 0))["actions"][0]["id"], "resume");
        assert_eq!(super::row(&r("draft", 0))["actions"][0]["id"], "start");
    }

    #[test]
    fn the_detail_says_each_thing_once_and_lists_the_rules() {
        let p = preview(&r("live", 1), &t);
        let labels: Vec<&str> = p["properties"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|x| x["label"].as_str())
            .collect();
        for want in [
            "Status",
            "Watches",
            "Asks",
            "Today",
            "On its own",
            "Never",
            "Runs",
            "Costs",
        ] {
            assert!(labels.contains(&want), "{want}: {labels:?}");
        }
        let md = p["markdown"].as_str().unwrap();
        assert!(
            md.contains("1. FAQ answers")
                && md.contains("2. Else ask.")
                && md.contains("Answered Mara"),
            "{md}"
        );
        let today = p["properties"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["label"] == "Today")
            .unwrap();
        assert_eq!(today["value"], "7 done · 1 question");
    }

    #[test]
    fn scopes_count_and_the_status_line_says_what_needs_you() {
        let list = vec![r("live", 1), r("live", 0), r("paused", 0)];
        let (rows, status, counts) = rows(&list, "all");
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0]["group"], "Needs you");
        assert_eq!(status, "3 routines · 1 need you");
        assert_eq!(counts["running"], 1);
        assert_eq!(super::rows(&list, "paused").0.len(), 1);
    }

    #[test]
    fn a_log_line_and_its_detail() {
        let e = json!({"event": 9, "kind": "drafted", "level": "needs_you", "state": "open", "title": "Reply to Studio Nine",
                       "at": 100, "detail": {"why": "rule 5: a VIP", "preview": "Hi team …"}});
        let row = log_row(&e, &t);
        assert_eq!(row["accessories"][0]["text"], "Waiting");
        let p = log_preview(&e, &t);
        assert!(p["markdown"].as_str().unwrap().contains("The draft"));
    }
}
