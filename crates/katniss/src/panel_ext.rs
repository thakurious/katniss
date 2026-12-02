//! `katniss panel-ext` (PLAN A5): Katniss as a Katniss extension. It connects to `katniss-paneld.sock` as an
//! extension, registers what Katniss adds (the `?` Ask source, "From your work" rows, the Memory and
//! Inbox views, two commands), and answers Katniss's events with data from `katnissd`. Everything it
//! registered disappears from Katniss the moment this process exits; Katniss restarts it when it is a
//! managed extension. Katniss itself knows nothing about Katniss.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use katniss_core::paths::Paths;
use katniss_panel_link::{Link, Msg, Reader, Writer};
use serde_json::{json, Value};

use crate::client::Client;

mod assistant;
mod change;
mod connect;
mod posts;
mod ui4;
mod v5;

pub const EXT_ID: &str = "katniss";

// ---------------------------------------------------------------- pure parts

/// What an empty chip says: `(view, chip, title, subtitle)`, why that chip is empty, in the person's words. Sent as
/// each view's `empty.by_chip` (Katniss draws it instead of the view's own `empty` while that chip is selected).
const CHIP_EMPTY: &[(&str, &str, &str, &str)] = &[
    ("todos", "open", "Nothing to do", "Type + and a todo to add one, or take one from Suggested."),
    ("todos", "waiting", "Not waiting on anyone", "Todos you mark as waiting on someone else (Ctrl+3) wait here."),
    ("todos", "done", "Nothing done yet", "Todos you finish show up here."),
    ("todos", "suggested", "No suggestions", "Follow-ups from your sessions, meetings and Slack appear here."),
    ("todos", "all", "No todos yet", "Type + and a todo to add your first one."),
    ("jira", "all", "No sprint tasks", "Your tasks in an active sprint appear here, grouped by sprint. If Jira is off, turn it on in Agents and integrations."),
    ("jira", "todo", "Nothing to start", "Sprint tasks you haven't started yet appear here."),
    ("jira", "doing", "Nothing in progress", "Sprint tasks you've started appear here."),
    ("jira", "done", "Nothing done yet", "Sprint tasks you finish appear here."),
    ("jira", "waiting", "Nothing waiting", "Edits, moves and comments you prepare wait here until you press ↵."),
    ("worklog", "today", "Nothing logged today", "Start the timer on a todo (Ctrl+T in Todos) or log time by hand (Ctrl+L)."),
    ("worklog", "yesterday", "Nothing logged yesterday", "Time you logged yesterday shows up here."),
    ("worklog", "week", "Nothing logged this week", "Time you log on your todos over the last seven days shows up here."),
    ("settings", "agents", "No agent settings match", "Clear the filter to see every agent setting."),
    ("settings", "integrations", "No integrations match", "Clear the filter to see Jira, Slack and Gmail."),
    ("settings", "follow", "Nothing to follow yet", "Turn on Slack or Gmail under Integrations, then pick what Katniss may read here."),
    ("settings", "meetings", "No settings match", "Clear the filter to see the call and time settings."),
    ("settings", "usage", "No model calls yet", "Every call Katniss makes to Claude or opencode is counted here."),
    ("settings", "remembers", "Nothing remembered yet", "Correct her (\u{201c}no, I meant Sasha\u{201d}) or tell her a preference and she keeps it here."),
    ("settings", "learned", "Nothing she's learned matches", "Clear the filter, or tell her \u{201c}from now on\u{2026}\u{201d} and she keeps it."),
    ("mail", "write", "Nothing to write from", "Turn on Gmail and its compose switch in Agents and integrations, then write a mail here."),
    ("mail", "waiting", "Nothing waiting to send", "Mail you prepare waits here until you press ↵ on it."),
    ("memory", "all", "Nothing yet", "Your work appears here as Katniss learns about it."),
    ("memory", "day", "No Daybooks yet", "A day gets its Daybook when it is closed, by itself in the evening or with Close the day."),
    ("memory", "feature", "No features yet", "Katniss groups your sessions into features as it summarises them."),
    ("memory", "session", "No sessions yet", "Your coding-agent sessions appear here once Katniss has read them."),
    ("memory", "pr", "No pull requests yet", "Your pull requests appear here once Katniss has read GitHub."),
    ("memory", "meeting", "No meetings yet", "Calls you record appear here with their notes."),
    ("meetings", "all", "No meetings yet", "Record a call from the bar; its notes and todos appear here."),
    ("meetings", "processing", "Nothing in progress", "Meetings being transcribed or written up show here until their notes are ready."),
    ("meetings", "failed", "Nothing stopped", "A meeting whose transcript or notes failed shows here, ready to try again."),
    ("inbox", "open", "Nothing needs you", "Katniss asks here when it isn't sure."),
    ("inbox", "done", "Nothing resolved yet", "Questions you answer move here."),
    ("posts", "write", "Nothing to write with", "Katniss isn't answering; start it with katniss start."),
    ("posts", "waiting", "Nothing waiting", "A post waits here until you press ↵ on its preview. Agents can prepare posts; only you post them."),
    ("posts", "sent", "Nothing posted yet", "Posts you send appear here with their link."),
    ("posts", "problems", "No problems", "A post LinkedIn refused, or one that may not have gone out, waits here for you."),
];

/// `(command or view, Lucide icon for protocol v5, the glyph an older Katniss draws)`. Every command's icon differs.
const ICONS: &[(&str, &str, &str)] = &[
    ("ask", "sparkles", "sparkles"),
    ("todos", "circle-check", "clipboard"),
    ("jira", "ticket", "clipboard"),
    ("memory", "book", "files"),
    ("worklog", "timer", "timer"),
    ("meetings", "mic", "audio"),
    ("settings", "settings", "settings"),
    ("mail", "mail", "text"),
    ("inbox", "inbox", "inbox"),
    ("close-day", "book-check", "text"),
    ("copy-standup", "clipboard-copy", "snippet"),
    ("answer", "sparkles", "sparkles"),
    ("meeting", "mic", "audio"),
    ("item", "book", "files"),
    ("change", "sparkles", "sparkles"),
    ("posts", "send", "text"),
    ("media", "images", "image"),
    ("assistant", "audio-lines", "audio"),
    ("routines", "refresh-cw", "clipboard"),
    ("routine_log", "list", "files"),
    ("routine_rules", "list-checks", "files"),
    ("conversation", "audio-lines", "audio"),
];

fn icon_of(id: &str, v5: bool) -> &'static str {
    ICONS
        .iter()
        .find(|(i, ..)| *i == id)
        .map_or("doc", |(_, lucide, old)| if v5 { lucide } else { old })
}

/// What Katniss registers. `v5`: Katniss's `hello` listed `ext-ui-3`, so the reading views (`detail` layout: an Ask
/// conversation, a meeting, a Memory item) exist and icons are Lucide names; an older Katniss gets what it always got.
#[cfg(test)]
pub fn registration(v5: bool) -> Value {
    registration_for(v5, false)
}

/// The registration for a Katniss that also lists `ext-ui-4` (`ui4`, only with `v5`): the Work log gets its
/// "Pick a day…" date accessory.
pub fn registration_for(v5: bool, ui4: bool) -> Value {
    let mut r = registration_base();
    r["icon"] = json!(if v5 { "book" } else { "timer" });
    if v5 {
        let views = r["views"].as_array_mut().expect("views");
        views.push(json!({"id": "answer", "title": "Answer", "layout": "detail", "placeholder": "Ask a follow-up",
            "empty": {"title": "Ask about anything you've worked on", "subtitle": "Your sessions, commits, PRs, meetings and todos are searched first; Claude answers from them."}}));
        views.push(json!({"id": "meeting", "title": "Meeting", "layout": "detail", "placeholder": "Filter the transcript",
            "empty": {"title": "This meeting is gone", "subtitle": "It was forgotten or isn't recorded any more."}}));
        views.push(
            json!({"id": "item", "title": "Memory", "layout": "detail", "placeholder": "",
            "empty": {"title": "Nothing to show", "subtitle": "This item is gone from Katniss."}}),
        );
        if ui4 {
            views.push(json!({"id": "media", "title": "Recent media", "layout": "grid",
                "placeholder": "Filter by file name, or type a path",
                "empty": {"title": "No images or videos yet", "subtitle": "Katniss looks in Pictures and Videos; the folders are social.media_dirs in config.toml."}}));
        }
        // Her screen (A17.5): the conversations and one conversation, live.
        views.extend(assistant::views());
        // Routines (A26.8): the manager and a routine's log.
        views.extend(crate::panel_routines::views());
        views.push(json!({"id": "change", "title": "Change with AI", "layout": "detail",
            "placeholder": "Say what should change, like log 1h 30m today",
            "empty": {"title": "This todo is gone", "subtitle": "It was finished elsewhere, merged or forgotten."}}));
    }
    if v5 {
        if let Some(cmds) = r["commands"].as_array_mut() {
            cmds.insert(0, assistant::command());
            cmds.push(crate::panel_routines::command());
        }
    }
    for c in r["commands"].as_array_mut().into_iter().flatten() {
        let id = c["id"].as_str().unwrap_or("").to_string();
        c["icon"] = json!(icon_of(&id, v5));
    }
    for v in r["views"].as_array_mut().into_iter().flatten() {
        let id = v["id"].as_str().unwrap_or("").to_string();
        v["icon"] = json!(icon_of(&id, v5));
        if v5 && v["layout"] == "list-preview" {
            v["layout"] = json!("list-detail");
        }
        if v5 && ui4 && id == "worklog" {
            v["search_accessory"] = ui4::worklog_accessory(None);
        }
        let by_chip: serde_json::Map<String, Value> = CHIP_EMPTY
            .iter()
            .filter(|(view, ..)| *view == id)
            .map(|(_, chip, title, subtitle)| {
                (
                    chip.to_string(),
                    json!({"title": title, "subtitle": subtitle}),
                )
            })
            .collect();
        if !by_chip.is_empty() {
            v["empty"]["by_chip"] = Value::Object(by_chip);
        }
    }
    r
}

fn registration_base() -> Value {
    json!({
        "ext": EXT_ID, "name": "Work", "version": env!("CARGO_PKG_VERSION"), "icon": "timer",
        "commands": [
            {"id": "ask", "name": "Ask Katniss", "subtitle": "Ask about anything you've worked on",
             "keywords": ["ask", "question", "search", "find", "history", "answer", "katniss"],
             "opens_view": "ask", "icon": "sparkles"},
            {"id": "todos", "name": "Todos", "subtitle": "Your task list: add, finish, snooze",
             "keywords": ["tasks", "task", "to do", "todo", "action items", "reminders", "katniss"],
             "opens_view": "todos", "icon": "clipboard"},
            {"id": "jira", "name": "Jira sprint", "subtitle": "Your tasks in the active sprints: status, points, estimates; edit them here",
             "keywords": ["jira", "sprint", "tickets", "tasks", "issues", "story points", "katniss"],
             "opens_view": "jira", "icon": "clipboard"},
            {"id": "memory", "name": "Memory", "subtitle": "Everything you worked on, by day",
             "keywords": ["history", "log", "timeline", "sessions", "features", "katniss"],
             "opens_view": "memory", "icon": "files"},
            {"id": "worklog", "name": "Work log", "subtitle": "Time on your todos: the timer and what you did each day",
             "keywords": ["time", "timer", "hours", "timesheet", "tracking", "worklog", "log", "katniss"],
             "opens_view": "worklog", "icon": "timer"},
            {"id": "meetings", "name": "Meetings", "subtitle": "Recorded calls: notes, transcripts and todos",
             "keywords": ["calls", "recordings", "transcripts", "notes", "katniss"],
             "opens_view": "meetings", "icon": "audio"},
            {"id": "settings", "name": "Agents and integrations", "subtitle": "Agents, integrations, meetings and usage",
             "keywords": ["settings", "preferences", "config", "agent", "agents", "claude", "opencode", "model", "backup",
                          "usage", "katniss"],
             "opens_view": "settings", "icon": "settings"},
            {"id": "mail", "name": "Compose mail", "subtitle": "Write or answer a mail; you see it whole before it is sent",
             "keywords": ["email", "gmail", "write", "reply", "send", "compose", "katniss"],
             "opens_view": "mail", "icon": "text"},
            {"id": "posts", "name": "Posts", "subtitle": "Write a LinkedIn post and see it whole before it goes out",
             "keywords": ["linkedin", "post", "share", "social", "publish", "build in public", "katniss"],
             "opens_view": "posts", "icon": "text"},
            {"id": "inbox", "name": "Inbox", "subtitle": "Questions and warnings from Katniss",
             "keywords": ["approvals", "review", "questions", "katniss"], "opens_view": "inbox", "icon": "inbox"},
            {"id": "close-day", "name": "Close the day", "subtitle": "Write today's Daybook now",
             "keywords": ["daybook", "standup", "katniss"], "action": "close-day", "icon": "text"},
            {"id": "copy-standup", "name": "Copy standup", "subtitle": "The latest standup to the clipboard",
             "keywords": ["standup", "status", "katniss"], "action": "copy-standup", "icon": "snippet"}
        ],
        "sources": [
            {"id": "memory", "name": "From your work", "global": true, "deadline_ms": 120, "max_rows": 3}
        ],
        "views": [
            {"id": "ask", "title": "Ask Katniss", "placeholder": "Ask about your work, then press ↵",
             "layout": "list-preview",
             "empty": {"title": "Ask about your work", "subtitle": "Type a question and press ↵. Earlier questions are listed here."}},
            {"id": "todos", "title": "Todos", "placeholder": "Filter, or type + and a todo (+ send invoice fri #project @person)",
             "layout": "list-preview", "default_chip": "open",
             "chips": [{"id": "open", "label": "Open"}, {"id": "waiting", "label": "Waiting on"},
                       {"id": "done", "label": "Done"}, {"id": "suggested", "label": "Suggested"},
                       {"id": "all", "label": "All"}],
             "empty": {"title": "Nothing to do", "subtitle": "Type + and a todo to add one. Follow-ups from your sessions appear under Suggested."}},
            {"id": "jira", "title": "Jira sprint", "placeholder": "Filter by key, words, label, status or sprint",
             "layout": "list-preview", "default_chip": "all",
             "chips": [{"id": "all", "label": "All"}, {"id": "todo", "label": "To do"}, {"id": "doing", "label": "In progress"},
                       {"id": "done", "label": "Done"}, {"id": "waiting", "label": "Waiting to send"}],
             "empty": {"title": "No Jira tasks", "subtitle": "Turn Jira on in Agents and integrations; tasks of yours in an active sprint appear here, grouped by sprint"}},
            {"id": "worklog", "title": "Work log", "placeholder": "Filter by todo or note",
             "layout": "list-preview", "default_chip": "today",
             "chips": [{"id": "today", "label": "Today"}, {"id": "yesterday", "label": "Yesterday"},
                       {"id": "week", "label": "This week"}],
             "empty": {"title": "Nothing logged", "subtitle": "Start the timer on a todo (Ctrl+T in Todos) or log time by hand (Ctrl+L)"}},
            {"id": "settings", "title": "Agents and integrations", "placeholder": "Filter settings",
             "layout": "list-preview", "default_chip": "agents",
             "chips": [{"id": "agents", "label": "Agents"}, {"id": "integrations", "label": "Integrations"},
                       {"id": "follow", "label": "Follow"}, {"id": "meetings", "label": "Meetings and time"},
                       {"id": "usage", "label": "Usage"}, {"id": "remembers", "label": "She remembers"},
                       {"id": "learned", "label": "What she's learned"}],
             "empty": {"title": "Nothing matches", "subtitle": "Settings are saved in ~/.config/katniss/settings.toml; config.toml is never rewritten"}},
            {"id": "mail", "title": "Compose mail", "placeholder": "Filter recent mail, or the actions waiting",
             "layout": "list-preview", "default_chip": "write",
             "chips": [{"id": "write", "label": "Write"}, {"id": "waiting", "label": "Waiting to send"}],
             "empty": {"title": "Nothing here", "subtitle": "Turn on Gmail and its compose switch in Agents and integrations, then write a mail here"}},
            {"id": "memory", "title": "Memory", "placeholder": "Filter by title or project",
             "layout": "list-preview", "default_chip": "all",
             "chips": [{"id": "all", "label": "All"}, {"id": "day", "label": "Daybooks"},
                       {"id": "feature", "label": "Features"}, {"id": "session", "label": "Sessions"},
                       {"id": "pr", "label": "PRs"}, {"id": "meeting", "label": "Meetings"}],
             "empty": {"title": "Nothing yet", "subtitle": "Work appears here as Katniss learns about it"}},
            {"id": "meetings", "title": "Meetings", "placeholder": "Filter by title or person",
             "layout": "list-preview", "default_chip": "all",
             "chips": [{"id": "all", "label": "All"}, {"id": "processing", "label": "In progress"},
                       {"id": "failed", "label": "Stopped"}],
             "empty": {"title": "No meetings yet", "subtitle": "Record a call from the bar; its notes and todos appear here"}},
            {"id": "posts", "title": "Posts", "placeholder": "Filter posts by their words",
             "layout": "list-preview", "default_chip": "write",
             "chips": [{"id": "write", "label": "Write"}, {"id": "waiting", "label": "Waiting"},
                       {"id": "sent", "label": "Sent"}, {"id": "problems", "label": "Problems"}],
             "empty": {"title": "Nothing here", "subtitle": "Write a post under Write; it waits for your ↵ before it goes to LinkedIn"}},
            {"id": "inbox", "title": "Inbox", "placeholder": "Filter", "layout": "list-preview", "default_chip": "open",
             "chips": [{"id": "open", "label": "Open"}, {"id": "done", "label": "Resolved"}],
             "empty": {"title": "Nothing needs you", "subtitle": "Katniss asks here when it isn't sure"}}
        ]
    })
}

/// `Today`, `Yesterday` or `Mon 17 Nov` for a `YYYY-MM-DD` day, given today's day.
pub fn day_label(day: &str, today: &str) -> String {
    use chrono::{Duration as D, NaiveDate};
    let (Ok(d), Ok(t)) = (
        NaiveDate::parse_from_str(day, "%Y-%m-%d"),
        NaiveDate::parse_from_str(today, "%Y-%m-%d"),
    ) else {
        return day.to_string();
    };
    if d == t {
        "Today".into()
    } else if d == t - D::days(1) {
        "Yesterday".into()
    } else {
        d.format("%a %-d %b").to_string()
    }
}

/// A day on a row or in a subtitle, by the design system's date rules: `Today`, `Yesterday`, `Tomorrow`, the
/// weekday within six days either way (`Fri`), else `27 Nov`, or `27 Nov 2025` in another year. Never ISO.
pub fn short_day(day: &str, today: &str) -> String {
    use chrono::{Datelike, NaiveDate};
    let (Ok(d), Ok(t)) = (
        NaiveDate::parse_from_str(day, "%Y-%m-%d"),
        NaiveDate::parse_from_str(today, "%Y-%m-%d"),
    ) else {
        return day.to_string();
    };
    match (d - t).num_days() {
        0 => "Today".into(),
        -1 => "Yesterday".into(),
        1 => "Tomorrow".into(),
        -6..=6 => d.format("%a").to_string(),
        _ if d.year() == t.year() => d.format("%-d %b").to_string(),
        _ => d.format("%-d %b %Y").to_string(),
    }
}

/// Markdown from elsewhere (a Jira description, a note, a mail) made clean for Katniss's renderer: a line indented by
/// spaces outside a code block and not a nested list item loses its indent (it would draw as an indented block or a
/// code block), lines holding only no-break spaces (spacing hacks) become blank, and runs of blank lines become one.
pub fn tidy_markdown(md: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut fence: Option<&str> = None;
    for line in md.lines() {
        let t = line.trim_start();
        if let Some(f) = fence {
            out.push(line.to_string());
            if t.starts_with(f) {
                fence = None;
            }
            continue;
        }
        if t.starts_with("```") || t.starts_with("~~~") {
            fence = Some(&t[..3]);
            out.push(t.to_string());
            continue;
        }
        let blank = t.chars().all(|c| c.is_whitespace() || c == '\u{a0}');
        if blank {
            if out.last().is_some_and(|l: &String| !l.is_empty()) {
                out.push(String::new());
            }
            continue;
        }
        if line.starts_with(' ') && !is_list_item(t) {
            out.push(t.to_string());
        } else {
            out.push(line.trim_end_matches('\u{a0}').to_string());
        }
    }
    while out.last().is_some_and(String::is_empty) {
        out.pop();
    }
    out.join("\n")
}

/// `- x`, `* x`, `+ x`, `1. x`, `1) x`: a list item's marker at the start of a trimmed line.
fn is_list_item(t: &str) -> bool {
    if ["- ", "* ", "+ "].iter().any(|m| t.starts_with(m)) {
        return true;
    }
    let digits = t.chars().take_while(char::is_ascii_digit).count();
    digits > 0 && (t[digits..].starts_with(". ") || t[digits..].starts_with(") "))
}

/// A row's status glyph (it replaces the icon in a Katniss that knows it): `ring` to do, `half` in progress,
/// `dashed` suggested, `tick` done, `spinner` working, `dot` a state; `tone` colours it (`""` neutral).
pub fn glyph(kind: &str, tone: &str) -> Value {
    json!({"kind": kind, "tone": tone})
}

/// `obsidian://open?vault=<name>&file=<note without .md>` (the daemon returns it too, as `obsidian_url`).
pub fn obsidian_url(vault_path: &str, note_rel: &str) -> String {
    katniss_core::paths::obsidian_url(vault_path, note_rel)
}

fn icon_for(kind: &str) -> &'static str {
    match kind {
        "feature" => "folder",
        "session" => "terminal",
        "pr" => "code",
        "commit" => "code",
        "meeting" => "audio",
        "todo" => "pin",
        "day" => "text",
        _ => "doc",
    }
}

fn kind_label(kind: &str) -> &'static str {
    match kind {
        "feature" => "Feature",
        "session" => "Session",
        "pr" => "PR",
        "commit" => "Commit",
        "meeting" => "Meeting",
        "todo" => "Todo",
        "day" => "Daybook",
        _ => "Item",
    }
}

/// The tag a Memory row gets for its status, only when it says something: merged (green), active or open (blue).
fn status_tag(status: &str) -> Option<Value> {
    match status.to_lowercase().as_str() {
        "merged" => Some(json!({"text": "Merged", "tone": "ok"})),
        "active" | "open" | "in progress" | "in_progress" => {
            let mut c = status.chars();
            let word: String = c
                .next()
                .map(|f| f.to_uppercase().chain(c).collect())
                .unwrap_or_default();
            Some(json!({"text": word.replace('_', " "), "tone": "blue"}))
        }
        _ => None,
    }
}

/// A row for one entity of the Memory view (`grouped`: under its day, the project inline and a status tag only
/// when it means something) or a "From your work" search hit ("Commit · katniss" inline and its day as the tag).
pub fn entity_row(prefix: &str, it: &Value, today: &str, grouped: bool) -> Value {
    let kind = it["kind"].as_str().unwrap_or("");
    let id = it["id"].as_str().unwrap_or("");
    let project = it["project"].as_str().filter(|p| !p.is_empty());
    let status = it["status"].as_str().filter(|_| kind != "session");
    let day = it["day"].as_str().unwrap_or("");
    let mut actions = Vec::new();
    if it["note"].as_str().is_some() {
        actions.push(json!({"id": "open", "label": "Open in Obsidian", "keys": "enter"}));
    }
    if kind == "pr" {
        actions.push(json!({"id": "open-pr", "label": "Open the pull request",
                            "keys": if actions.is_empty() { "enter" } else { "ctrl+enter" }}));
    }
    if kind == "commit" {
        actions.push(
            json!({"id": "open-commit", "label": "Open the commit on GitHub",
                            "keys": if actions.is_empty() { "enter" } else { "ctrl+enter" }}),
        );
        actions.push(json!({"id": "copy-hash", "label": "Copy the hash"}));
    }
    if it["note"].as_str().is_some() {
        actions.push(json!({"id": "copy-link", "label": "Copy Obsidian link"}));
    }
    // No row is inert: without a note or a page, ↵ copies what the row says.
    if !actions.iter().any(|a| a["keys"] == "enter") {
        actions.insert(0, json!({"id": "copy-title", "label": if kind == "todo" { "Copy the todo" } else { "Copy the title" }, "keys": "enter"}));
    }
    let mut keywords: Vec<&str> = vec![kind_label(kind)];
    keywords.extend(status);
    let gist = it["summary"].as_str().filter(|_| kind == "day");
    let (subtitle, accessories) = if grouped {
        // A Daybook still open is the evening's draft.
        let tag = if kind == "day" {
            (status == Some("open")).then(|| json!({"text": "Draft", "tone": "muted"}))
        } else {
            status.and_then(status_tag)
        };
        (
            gist.or(project).unwrap_or("").to_string(),
            tag.into_iter().collect::<Vec<_>>(),
        )
    } else if kind == "day" {
        // "Daybook" is its title already; its day is the tag.
        let acc = if day.is_empty() {
            Vec::new()
        } else {
            vec![json!({"text": short_day(day, today), "tone": "muted"})]
        };
        (gist.unwrap_or("").to_string(), acc)
    } else {
        let mut sub = vec![kind_label(kind)];
        sub.extend(project);
        let acc = if day.is_empty() {
            Vec::new()
        } else {
            vec![json!({"text": short_day(day, today), "tone": "muted"})]
        };
        (sub.join(" · "), acc)
    };
    let mut row = json!({
        "id": format!("{prefix}|{kind}|{id}"),
        "title": it["title"].as_str().filter(|t| !t.is_empty()).unwrap_or("(untitled)"),
        "subtitle": subtitle,
        "icon": icon_for(kind),
        "accessories": accessories,
        "keywords": keywords,
        "actions": actions,
    });
    if grouped {
        row["group"] = json!(day_label(day, today));
    }
    row
}

/// Usage's footer: how many calls over how many days, not how many rows.
fn usage_status(list: &Value) -> String {
    let days = list["usage"]["days"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let calls: i64 = days.iter().map(|d| d["calls"].as_i64().unwrap_or(0)).sum();
    let n = days
        .iter()
        .filter_map(|d| d["day"].as_str())
        .collect::<std::collections::BTreeSet<_>>()
        .len();
    if calls == 0 {
        return "every model call is counted here".into();
    }
    format!(
        "{calls} model call{} over {n} day{} · every one is counted here",
        if calls == 1 { "" } else { "s" },
        if n == 1 { "" } else { "s" }
    )
}

/// A Daybook's day as its title: `Today`, `Yesterday`, else `Tue 24 Nov` (`Mon 2 Nov 2025` in another year).
pub fn day_title(day: &str, today: &str) -> String {
    use chrono::{Datelike, NaiveDate};
    match (
        NaiveDate::parse_from_str(day, "%Y-%m-%d"),
        NaiveDate::parse_from_str(today, "%Y-%m-%d"),
    ) {
        (Ok(d), Ok(t)) if d.year() != t.year() => d.format("%a %-d %b %Y").to_string(),
        _ => day_label(day, today),
    }
}

/// The week a day falls in, weeks starting on Monday: `This week`, `Last week` or `Earlier` (also a day after
/// today, which only a clock change makes).
pub fn week_group(day: &str, today: &str) -> &'static str {
    use chrono::{Datelike, NaiveDate};
    let (Ok(d), Ok(t)) = (
        NaiveDate::parse_from_str(day, "%Y-%m-%d"),
        NaiveDate::parse_from_str(today, "%Y-%m-%d"),
    ) else {
        return "Earlier";
    };
    let monday = t - chrono::Duration::days(i64::from(t.weekday().num_days_from_monday()));
    if d >= monday && d <= t {
        "This week"
    } else if d >= monday - chrono::Duration::days(7) && d < monday {
        "Last week"
    } else {
        "Earlier"
    }
}

/// A row of Memory's Daybooks scope: titled with its day, the first sentence of its summary below, under its week.
/// The id, icon and actions are any Memory row's (`m|day|YYYY-MM-DD`).
pub fn daybook_row(it: &Value, today: &str, v5: bool) -> Value {
    let mut row = if v5 {
        entity_row_v5("m", it, today, true)
    } else {
        entity_row("m", it, today, true)
    };
    let day = it["day"].as_str().unwrap_or("");
    row["title"] = json!(day_title(day, today));
    row["group"] = json!(week_group(day, today));
    row
}

/// An entity's preview made to read like the rest of Katniss: days in words (never ISO), the agent's name, a status
/// as a word; a session's first line (outcome, prompts, agent, times: all said by its properties) becomes its
/// Outcome; a Daybook loses the ISO heading that repeats its title and says when it was updated as a property.
pub fn tidy_entity_preview(kind: &str, id: &str, mut p: Value, today: &str) -> Value {
    let mut md = p["markdown"].as_str().unwrap_or("").to_string();
    let mut props: Vec<Value> = p["properties"].as_array().cloned().unwrap_or_default();
    let mut extra: Vec<Value> = Vec::new();
    if kind == "day" {
        let mut rest = md.trim_start();
        if let Some(r) = rest.strip_prefix(&format!("# {id}")) {
            rest = r.trim_start();
        }
        let first = rest.lines().next().unwrap_or("").trim();
        if let Some(at) = first
            .strip_prefix("_Updated ")
            .and_then(|r| r.strip_suffix('_'))
        {
            extra.push(json!({"label": "Updated", "value": at}));
            rest = rest[first.len()..].trim_start();
        } else if first == "_Draft_" {
            // The State says it ("Draft").
            rest = rest[first.len()..].trim_start();
            if !props.iter().any(|x| x["label"] == "State") {
                extra.push(json!({"label": "State", "value": "Draft"}));
            }
        }
        md = rest.to_string();
    }
    if kind == "session" {
        let first = md.lines().next().unwrap_or("");
        let parts: Vec<&str> = first
            .strip_prefix("> ")
            .map(|l| l.split(" \u{b7} ").collect())
            .unwrap_or_default();
        if parts.len() >= 3 && parts[1].contains("prompt") {
            let outcome = capitalized(parts[0].trim());
            if !outcome.is_empty() {
                extra.push(json!({"label": "Outcome", "value": outcome}));
            }
            md = md[first.len()..].trim_start().to_string();
        }
    }
    for x in props.iter_mut() {
        let label = x["label"].as_str().unwrap_or("").to_string();
        let Some(v) = x["value"].as_str().map(str::to_string) else {
            continue;
        };
        let nv = match label.as_str() {
            "Agent" => ui4::tool_label(&v).to_string(),
            "State" if kind == "day" && v == "open" => "Draft".to_string(),
            "State" | "Status" => capitalized(&v.replace('_', " ")),
            "When" | "Worked on" | "Day" => v
                .split(' ')
                .map(|w| {
                    if w.len() == 10 && chrono::NaiveDate::parse_from_str(w, "%Y-%m-%d").is_ok() {
                        day_title(w, today)
                    } else {
                        w.to_string()
                    }
                })
                .collect::<Vec<_>>()
                .join(" "),
            _ => v,
        };
        x["value"] = json!(nv);
        if label == "Turns" {
            x["label"] = json!("Prompts");
        }
    }
    // What the note's first line said goes right after the Kind.
    let at = props
        .iter()
        .position(|x| x["label"] == "Kind")
        .map_or(0, |i| i + 1);
    for (i, x) in extra.into_iter().enumerate() {
        props.insert(at + i, x);
    }
    if !props.is_empty() {
        p["properties"] = json!(props);
    }
    p["markdown"] = json!(md);
    p
}

fn capitalized(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

/// `push` on an action (protocol v5): running it opens the extension's view `view_id` on top, without a round trip.
/// The `Shift ↵` **Change with AI…** action of an item's row.
pub fn change_row_action(kind: &str, id: &str) -> Value {
    change::row_action(kind, id)
}

fn push_action(id: &str, label: &str, view: &str, params: Value) -> Value {
    json!({"id": id, "label": label, "keys": "enter", "push": {"view_id": view, "params": params}})
}

/// The view and params that show an entity in full: a meeting's own view, else a Memory item.
pub fn detail_target(kind: &str, id: &str) -> (&'static str, Value) {
    if kind == "meeting" {
        ("meeting", json!({"id": id}))
    } else {
        ("item", json!({"kind": kind, "id": id}))
    }
}

/// An entity row for a Katniss that speaks protocol v5. A Memory row's ↵ reads the item in full (its detail view) and
/// Obsidian moves to Ctrl+↵; a search hit's ↵ opens a commit or PR on GitHub (else copies the hash) and reads
/// anything else in full.
pub fn entity_row_v5(prefix: &str, it: &Value, today: &str, grouped: bool) -> Value {
    let mut row = entity_row(prefix, it, today, grouped);
    let kind = it["kind"].as_str().unwrap_or("");
    let id = it["id"].as_str().unwrap_or("");
    let web = prefix == HIT && matches!(kind, "commit" | "pr");
    let actions = row["actions"].as_array_mut().expect("actions");
    actions.retain(|a| a["id"] != "copy-title");
    for a in actions.iter_mut() {
        let id = a["id"].as_str().unwrap_or("").to_string();
        let keys = match id.as_str() {
            "open-pr" | "open-commit" if web => "enter",
            "open" => "ctrl+enter",
            "copy-link" | "copy-hash" => "ctrl+shift+c",
            _ => "",
        };
        if keys.is_empty() {
            a.as_object_mut().map(|o| o.remove("keys"));
        } else {
            a["keys"] = json!(keys);
        }
    }
    if !web {
        let (view, params) = detail_target(kind, id);
        let label = if kind == "todo" {
            "Show the todo"
        } else {
            "Read it"
        };
        actions.insert(0, push_action("read", label, view, params));
    }
    row
}

/// The prefix of a "From your work" search hit's row id (Katniss's main list and the Ask view's "Found in your
/// work"). Not `s`: that is a setting's row (`s|<key>`), and a hit routed there previewed as "This setting is gone".
pub const HIT: &str = "hit";

/// `(kind, id)` of an entity row id made by `entity_row`: a Memory row (`m|`), a source of an answer (`src|`) or a
/// search hit (`hit|`). Any other row id is `None`, so another view's row can't be taken for an entity.
pub fn parse_entity_row(row_id: &str) -> Option<(&str, &str)> {
    let mut p = row_id.splitn(3, '|');
    if !matches!(p.next()?, "m" | "src" | HIT) {
        return None;
    }
    Some((p.next()?, p.next()?))
}

/// The preview of an entity from the daemon's `entity_get` answer: its title and facts (project, status, …) as a
/// properties block when the daemon has them, then its note or what the index holds.
pub fn entity_preview_of(v: &Value) -> Value {
    let md: String = v["markdown"]
        .as_str()
        .unwrap_or("")
        .chars()
        .take(60_000)
        .collect();
    let mut p = json!({"type": "markdown", "markdown": tidy_markdown(&md)});
    if let Some(t) = v["title"].as_str().filter(|t| !t.is_empty()) {
        p["title"] = json!(t);
        // The note's own first heading repeats the title drawn above it.
        if let Some(rest) = md.strip_prefix(&format!("# {t}")) {
            p["markdown"] = json!(tidy_markdown(rest.trim_start()));
        }
    }
    if let Some(props) = v["properties"].as_array().filter(|a| !a.is_empty()) {
        p["properties"] = json!(props.iter().take(12).collect::<Vec<_>>());
    }
    p
}

/// What an entity's preview says when it can't be read: in words, never the daemon's error code.
pub fn entity_error_preview(kind: &str, error: &str) -> Value {
    let what = match kind {
        "feature" => "this feature",
        "session" => "this session",
        "pr" => "this pull request",
        "meeting" => "this meeting",
        _ => "this",
    };
    let md = if error.contains("(not_found)") {
        format!("Katniss holds nothing more about {what} yet. It fills in as sessions are summarised and notes are written.")
    } else if error.contains("isn't running") || error.contains("closed") {
        "Katniss isn't answering right now. Try again in a moment.".to_string()
    } else {
        // The daemon's reason without the code in brackets at its end.
        let why = error
            .rsplit_once(" (")
            .filter(|(_, code)| code.ends_with(')') && !code.contains(' '))
            .map_or(error, |(why, _)| why);
        format!("Can't show {what}: {why}.")
    };
    json!({"type": "markdown", "markdown": md})
}

fn action_label(a: &str) -> &str {
    match a {
        "yes" => "Yes, file it there",
        "new_feature" => "Make it a new feature",
        "skip" => "Skip",
        "keep" => "Keep my edits",
        "regenerate" => "Regenerate it",
        "retry" => "Retry",
        "dismiss" => "Dismiss",
        "send" => "Send it",
        "discard" => "Throw it away",
        other => other,
    }
}

pub fn inbox_row(it: &Value) -> Value {
    let open = it["state"] == "open";
    let actions: Vec<Value> = if open {
        it["actions"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .enumerate()
            .map(|(i, a)| {
                let mut v = json!({"id": a, "label": action_label(a)});
                // As on the Waiting to send list: red, without a question (nothing was sent, it can be prepared again).
                if a == "discard" {
                    v["style"] = json!("destructive");
                }
                // ↵ is the first answer; the others are Ctrl+2, Ctrl+3 (one key each).
                if i == 0 {
                    v["keys"] = json!("enter");
                } else if i < 9 {
                    v["keys"] = json!(format!("ctrl+{}", i + 1));
                }
                v
            })
            .collect()
    } else {
        Vec::new()
    };
    // A feature question reads as "<session>" over "Part of “<feature>”?"; the long form stays in the preview.
    let (title, feature) = match it["kind"].as_str() {
        Some("feature_guess") => (
            it["session_title"].as_str().map(str::to_string),
            guessed_feature(it),
        ),
        _ => (None, None),
    };
    let kind = it["kind"].as_str().unwrap_or("");
    let subtitle = match kind {
        "feature_guess" => feature.map_or("Which feature is this work part of?".to_string(), |f| {
            format!("Part of “{f}”?")
        }),
        k => inbox_kind_words(k).to_string(),
    };
    let tag = if open {
        inbox_kind_tag(kind)
    } else {
        json!({"text": "Resolved", "tone": "muted"})
    };
    json!({
        "id": format!("i|{}", it["id"]),
        "title": title.unwrap_or_else(|| it["title"].as_str().unwrap_or("(no title)").to_string()),
        "subtitle": subtitle,
        "icon": if open { "inbox" } else { "checkcircle" },
        "accessories": [tag],
        "actions": actions,
    })
}

/// What an Inbox item is, in a few words (its row's subtitle and its preview's "What happened").
fn inbox_kind_words(kind: &str) -> &'static str {
    match kind {
        "feature_guess" => "Which feature is this work part of?",
        "vault_edit" => "You edited a generated note",
        "vault_conflict" => "Sync conflict in the vault",
        "job_dead" => "A background job keeps failing",
        "collector_format" => "A source's format changed",
        "pending_action" => "Waiting for your \u{21b5}: nothing has been sent",
        "integration" => "A connected service needs you",
        _ => "Katniss needs you",
    }
}

/// The one tag on an open Inbox row: what kind of thing it is.
fn inbox_kind_tag(kind: &str) -> Value {
    let (text, tone) = match kind {
        "feature_guess" => ("Question", "blue"),
        "pending_action" => ("Not sent", "warn"),
        "vault_edit" => ("Your edit", "muted"),
        "vault_conflict" => ("Conflict", "warn"),
        "job_dead" => ("Failing", "warn"),
        "collector_format" => ("Format changed", "warn"),
        "integration" => ("Needs you", "warn"),
        _ => ("Katniss", "muted"),
    };
    json!({"text": text, "tone": tone})
}

/// The properties and Markdown of an Inbox item Katniss raised by itself (a failing job, a changed format, a sync
/// conflict, a service): a sentence saying what happened and what to do, with the detail as a quote or a property,
/// never a raw code block.
pub fn inbox_detail(kind: &str, body: &str) -> (Vec<Value>, String) {
    let mut props = vec![json!({"label": "What happened", "value": inbox_kind_words(kind)})];
    let sentence = match kind {
        "job_dead" => "Katniss tried this job several times and stopped. **Retry** runs it again; **Dismiss** leaves it.",
        "collector_format" => "Katniss couldn't read this source the way it used to, so nothing new was taken from it. Its tool may have changed how it stores its files.",
        "vault_conflict" => "Your sync tool made a conflict copy beside a note Katniss writes. Keep the version you want in Obsidian and delete the other.",
        "integration" => "A connected service stopped answering the way Katniss expects. Open Agents and integrations, Integrations, to see why.",
        _ => "Katniss stopped here and needs you to decide.",
    };
    let body = body.trim();
    let mut md = sentence.to_string();
    if kind == "vault_conflict" && !body.is_empty() && !body.contains('\n') {
        props.push(json!({"label": "Copy", "value": body}));
    } else if !body.is_empty() {
        let quoted: Vec<String> = tidy_markdown(body)
            .lines()
            .map(|l| {
                if l.is_empty() {
                    ">".to_string()
                } else {
                    format!("> {l}")
                }
            })
            .collect();
        md.push_str("\n\n");
        md.push_str(&quoted.join("\n"));
    }
    (props, md)
}

/// The start of a note for a decision: whole paragraphs up to about `max` characters (a single long
/// paragraph is cut at a word), then "…".
pub fn first_paragraphs(text: &str, max: usize) -> String {
    let mut out = String::new();
    for para in text.split("\n\n") {
        let para = para.trim();
        let room = max.saturating_sub(out.chars().count());
        if !out.is_empty() && para.chars().count() > room {
            out.push_str("\n\n…");
            return out;
        }
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        if para.chars().count() > max {
            let cut: String = para.chars().take(max).collect();
            let at = cut.rfind(char::is_whitespace).unwrap_or(cut.len());
            out.push_str(cut[..at].trim_end());
            out.push('…');
            return out;
        }
        out.push_str(para);
    }
    out
}

/// The feature a `feature_guess` item asks about: its stored title, or the one quoted in the item's own title.
fn guessed_feature(it: &Value) -> Option<String> {
    serde_json::from_str::<Value>(it["body"].as_str()?)
        .ok()
        .and_then(|b| b["title"].as_str().map(str::to_string))
        .filter(|t| !t.is_empty())
        .or_else(|| {
            let t = it["title"].as_str()?;
            let (_, rest) = t.split_once('“')?;
            let (name, _) = rest.rsplit_once('”')?;
            // Older items quote "<slug> <title>": the slug is an internal name, not something to read.
            Some(match name.split_once(' ') {
                Some((slug, title))
                    if slug.contains('-')
                        && slug
                            .chars()
                            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-') =>
                {
                    title.to_string()
                }
                _ => name.to_string(),
            })
        })
}

/// The `Sources` footer of an answer.
pub fn sources_footer(citations: &[Value], mode: &str) -> String {
    let mut s = String::new();
    if !citations.is_empty() {
        s.push_str("\n\nSources\n");
        for c in citations {
            s.push_str(&format!(
                "[{}] {} · {} · {}\n",
                c["n"],
                c["title"].as_str().unwrap_or(""),
                c["project"].as_str().unwrap_or("no project"),
                c["day"].as_str().unwrap_or("")
            ));
        }
    }
    if mode == "keyword" {
        s.push_str("\n(keyword search only: Katniss's embedder wasn't available)\n");
    }
    s
}

/// `3` as `³`; longer numbers digit by digit.
pub fn superscript(n: usize) -> String {
    const D: [char; 10] = ['⁰', '¹', '²', '³', '⁴', '⁵', '⁶', '⁷', '⁸', '⁹'];
    n.to_string()
        .bytes()
        .map(|b| D[usize::from(b - b'0')])
        .collect()
}

/// A streamed answer in progress, as Markdown: Katniss parses the text so far into blocks itself, so the marks stay.
/// Only a mark cut in half at the end of a chunk (`**`, `` ` ``, `_`) is held back until its other half arrives.
pub fn clean_stream(raw: &str) -> String {
    raw.trim_end_matches(['*', '`', '_']).to_string()
}

/// The answer as the preview pane draws it: clean Markdown paragraphs with the citations kept as `[n]` (Katniss draws
/// them as chips), then the sources it cites. The question is not repeated; it is in the field and on the row.
/// Spacing is the renderer's: no filler lines.
pub fn answer_markdown(answer: &str, citations: &[Value], today: &str) -> String {
    let paras: Vec<&str> = answer
        .trim()
        .split("\n\n")
        .map(str::trim)
        .filter(|p| !p.is_empty() && p.chars().any(|c| !c.is_whitespace() && c != '\u{a0}'))
        .collect();
    let mut md = paras.join("\n\n");
    if citations.iter().any(|c| c["title"].is_string()) {
        md.push_str("\n\n## Sources\n\n");
        for c in citations.iter().filter(|c| c["title"].is_string()) {
            let mut meta = vec![kind_label(c["kind"].as_str().unwrap_or("")).to_string()];
            meta.extend(
                c["project"]
                    .as_str()
                    .filter(|p| !p.is_empty())
                    .map(str::to_string),
            );
            meta.extend(
                c["day"]
                    .as_str()
                    .filter(|d| !d.is_empty())
                    .map(|d| short_day(d, today)),
            );
            md.push_str(&format!(
                "- [{}] {} · {}\n",
                c["n"],
                c["title"].as_str().unwrap_or(""),
                meta.join(" · ")
            ));
        }
    }
    md.trim_end().to_string()
}

/// What the `ask|…` row needs to know about its question.
#[derive(Default, Clone, Copy)]
pub struct AskProgress {
    pub running: bool,
    pub answered: bool,
    pub sources: usize,
    pub has_note: bool,
}

pub fn ask_row(q: &str, p: AskProgress, group: &str) -> Value {
    let subtitle = if p.running {
        "Answering…".to_string()
    } else if p.answered {
        format!("Answered · {} sources", p.sources)
    } else {
        "↵ to ask · uses your Claude subscription".to_string()
    };
    let mut actions = Vec::new();
    if p.answered && p.has_note {
        actions
            .push(json!({"id": "open-source", "label": "Open the first source", "keys": "enter"}));
        actions.push(json!({"id": "again", "label": "Ask again"}));
    } else if p.answered {
        actions.push(json!({"id": "again", "label": "Ask again", "keys": "enter"}));
    } else if !p.running {
        actions.push(json!({"id": "ask", "label": "Ask", "keys": "enter"}));
    }
    if !p.running {
        actions.push(json!({"id": "follow-up", "label": "Ask as a follow-up to the last answer", "keys": "shift+enter"}));
    }
    if p.answered {
        actions.push(json!({"id": "copy", "label": "Copy the answer"}));
    }
    if p.answered {
        for n in 1..=p.sources.min(3) {
            actions.push(json!({"id": format!("source-{n}"), "label": format!("Open source {n}"), "keys": format!("ctrl+{}", n + 1)}));
        }
    }
    json!({"id": format!("ask|{q}"), "title": q, "subtitle": subtitle, "icon": "sparkles",
           "group": group, "actions": actions})
}

/// The Ask row for a Katniss that speaks protocol v5: ↵ opens the answer view, which asks (or shows the answer already
/// there); Shift+↵ asks there as a follow-up to the last answer.
pub fn ask_row_v5(q: &str) -> Value {
    let mut follow = push_action(
        "follow-up",
        "Ask as a follow-up to the last answer",
        "answer",
        json!({"question": q, "follow_up": true}),
    );
    follow["keys"] = json!("shift+enter");
    json!({"id": format!("ask|{q}"), "title": q, "subtitle": "↵ asks Claude", "icon": "sparkles",
           "group": "Ask", "actions": [push_action("ask", "Ask", "answer", json!({"question": q})), follow]})
}

/// An earlier question for a Katniss that speaks protocol v5: ↵ opens its stored answer with its stored sources.
pub fn history_row_v5(item: &Value, today: &str) -> Value {
    let mut r = history_row(item, today);
    // Asking again happens in the answer view (Ctrl+R), where the new answer shows.
    r["actions"] = json!([
        push_action("show", "Show the answer", "answer", json!({"history": item["ask"]})),
        {"id": "copy", "label": "Copy the answer"}
    ]);
    r
}

/// The `sources` items of an answer: `[n] title` with "Session · ledger · Fri" as the meta.
pub fn source_items(citations: &[Value], today: &str) -> Vec<Value> {
    citations
        .iter()
        .filter(|c| c["title"].is_string())
        .map(|c| {
            let mut meta = vec![kind_label(c["kind"].as_str().unwrap_or("")).to_string()];
            meta.extend(
                c["project"]
                    .as_str()
                    .filter(|p| !p.is_empty())
                    .map(str::to_string),
            );
            meta.extend(
                c["day"]
                    .as_str()
                    .filter(|d| !d.is_empty())
                    .map(|d| short_day(d, today)),
            );
            let mut s = json!({"n": c["n"], "title": c["title"], "meta": meta.join(" · "),
                               "kind": c["kind"]});
            if let Some(n) = c["note"].as_str() {
                s["target"] = json!(n);
            }
            s
        })
        .collect()
}

/// An answer as blocks: its prose with `[n]` citations, then its sources; an answer that cites nothing says so.
pub fn answer_blocks(answer: &str, citations: &[Value], today: &str) -> Vec<Value> {
    use crate::panel_blocks as b;
    if answer.trim_start().starts_with("I couldn't find") && citations.is_empty() {
        return vec![b::callout(
            "neutral",
            None,
            "Nothing in your history mentions this.",
        )];
    }
    let mut out = b::from_markdown(answer);
    let items = source_items(citations, today);
    if items.is_empty() {
        out.push(b::callout(
            "neutral",
            None,
            "This answer cites none of your notes.",
        ));
    } else {
        out.push(b::sources(items));
    }
    out
}

/// A source of an answer, numbered as the answer cites it: "Session · ledger" inline, its day as the tag.
pub fn source_row(c: &Value, today: &str) -> Value {
    let mut r = entity_row("src", c, today, false);
    let n = c["n"].as_u64().unwrap_or(0) as usize;
    r["title"] = json!(format!(
        "{} {}",
        superscript(n),
        c["title"].as_str().unwrap_or("")
    ));
    r["group"] = json!("Sources");
    r
}

/// An earlier question.
pub fn history_row(item: &Value, today: &str) -> Value {
    let n = item["citations"].as_array().map_or(0, Vec::len);
    json!({
        "id": format!("h|{}", item["ask"]),
        "title": item["question"].as_str().unwrap_or(""),
        "subtitle": match n { 0 => "no sources".to_string(), 1 => "1 source".to_string(), n => format!("{n} sources") },
        "accessories": [{"text": short_day(item["day"].as_str().unwrap_or(""), today), "tone": "muted"}],
        "icon": "sparkles", "group": "Earlier",
        "actions": [
            {"id": "show", "label": "Show the answer", "keys": "enter"},
            {"id": "again", "label": "Ask again"},
            {"id": "copy", "label": "Copy the answer"}
        ]
    })
}

// ---------------------------------------------------------------- the process

/// What a view's list is: rows, the footer line, and the numbers on its chips.
type ViewOut = (Vec<Value>, String, Option<Value>);

/// The last change a toast's Undo can take back.
enum Undo {
    /// A todo's status was changed from this one.
    Status(i64, String),
    /// A todo's due date was moved from this one (`""` = it had none).
    Due(i64, String),
    /// A todo was added: undoing drops it.
    Added(i64),
    /// A time entry was deleted: undoing logs it again `(todo, seconds, day, note)`.
    Time(i64, i64, String, String),
    /// A project's public switch was flipped from this value.
    Public(i64, bool),
    /// A waiting post was changed: undoing puts back `post_edit`'s `previous`.
    Post(i64, Value),
    /// Something she remembered was forgotten: undoing remembers it again `(kind, text)`.
    Remembered(String, String),
    /// A routine was paused or removed: undoing is the inverse action `(routine, action)` (A26.8).
    Routine(i64, &'static str),
    /// A lesson she learned was forgotten: undoing brings it back (D73).
    LessonForgotten(i64),
    /// A lesson's words were changed from these: undoing puts them back.
    LessonEdited(i64, String),
    /// Learning was paused (`true`) or resumed (`false`): undoing does the other.
    LearningPaused(bool),
}

/// The form showing in the Todos or Work log preview, besides a todo's own edit form.
#[derive(Clone, Copy, PartialEq)]
enum TimeForm {
    /// Log time on this todo.
    Log(i64),
    /// Stop this todo's timer with a note.
    Stop(i64),
    /// Edit this time entry.
    Entry(i64),
}

struct ViewState {
    view: String,
    text: String,
    chip: String,
    gen: u64,
    /// The Ask view: the question whose answer is on screen.
    current: Option<String>,
    /// The Todos view: the todo whose edit form is showing.
    editing: Option<i64>,
    /// The Meetings view: the meeting being reviewed (names, a note, the tasks it found).
    review: Option<String>,
    /// Whether that meeting was already reviewed when its review was opened (`None` until the first list is made).
    /// Only a review that becomes complete while open goes back to the list by itself; reopening a reviewed meeting
    /// to edit it (Ctrl+E) stays until "Done reviewing".
    review_was_done: Option<bool>,
    /// The Todos and Work log views: the time form showing (log time, stop with a note, edit an entry).
    timeform: Option<TimeForm>,
    /// The Settings view: the key whose form is showing.
    setting: Option<String>,
    /// What the view was opened with (`ext_view_open.params`): a detail view's subject.
    params: Value,
    /// The Memory view: the page shown (0 = the newest).
    page: u64,
    /// The mail view: the mail whose reply form is showing (its preview is the mail until ↵).
    composing: Option<String>,
    /// The answer view: the questions of the conversation, oldest first.
    turns: Vec<String>,
    /// The Work log: the day picked with the date accessory (`ext-ui-4`); `None` shows the chip's days.
    day: Option<String>,
    /// The Posts view: the waiting post whose edit form is showing.
    post_editing: Option<i64>,
    /// The Posts view: a composer submit that was refused, kept with `(field, reason)` so nothing typed is lost.
    post_draft: Option<(Value, Option<(String, String)>)>,
    /// The answer view (`ext-ui-4`): the finished stream whose parts this view was last sent, so typing in the
    /// follow-up field (each keystroke redraws the view) doesn't send them again.
    parts_sent: Option<String>,
}

#[derive(Default, Clone)]
struct AskState {
    stream: String,
    running: bool,
    /// When this run started, for `finish.elapsed_ms`.
    started: Option<std::time::Instant>,
    elapsed_ms: Option<u64>,
    model: Option<String>,
    /// How many notes the answer read.
    reading: u64,
    /// The answer so far, as plain text, for a preview that is requested while it streams.
    partial: String,
    answer: Option<String>,
    citations: Vec<Value>,
    error: Option<String>,
    runs: u64,
}

impl AskState {
    fn progress(&self) -> AskProgress {
        AskProgress {
            running: self.running,
            answered: self.answer.is_some(),
            sources: self.citations.len(),
            has_note: self.citations.iter().any(|c| c["note"].as_str().is_some()),
        }
    }
}

pub struct Ext {
    panel: Writer,
    /// Katniss's `hello` listed `ext-ui-3` (protocol v5): detail views, `ext_push`, stream parts, Lucide icons.
    v5: bool,
    /// Katniss's `hello` also listed `ext-ui-4`: timeline and metrics blocks, `ext_view_state`, the date accessory,
    /// answer suggestions.
    ui4: bool,
    /// Views whose loading bar is on, by session: how many slow fetches are running for each.
    loading: Arc<Mutex<HashMap<u64, u32>>>,
    socket: PathBuf,
    daemon: Mutex<Option<Client>>,
    views: Mutex<HashMap<u64, ViewState>>,
    asks: Mutex<HashMap<String, AskState>>,
    /// The last answered questions, for Shift+↵ follow-ups.
    chain: Mutex<Vec<(String, String)>>,
    vault: Mutex<String>,
    gen: std::sync::atomic::AtomicU64,
    clock: katniss_core::day::DayClock,
    /// The day the 16:00 todo reminder was last posted.
    reminded: Mutex<Option<String>>,
    undo: Mutex<Option<Undo>>,
    /// The next list sent empties the view's field (an add row was just taken).
    clear_next: std::sync::atomic::AtomicBool,
    /// Meetings the Island has already bounced for (it bounces once per meeting).
    alerted: Mutex<std::collections::HashSet<String>>,
    /// Meetings whose review notice the person put off ("Later"); it is not posted again for them, and the meeting
    /// stays in the Meetings view to review.
    review_later: Mutex<std::collections::HashSet<String>>,
    /// Where `review_later` is kept, so a restart of the panel or the machine doesn't ask again.
    review_later_file: std::path::PathBuf,
    /// The meeting the posted review notice is for.
    review_shown: Mutex<Option<String>>,
}

/// The meetings whose review notice the person put off; a missing or unreadable file is an empty list.
fn load_review_later(path: &std::path::Path) -> std::collections::HashSet<String> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str::<Vec<String>>(&t).ok())
        .map(|v| v.into_iter().collect())
        .unwrap_or_default()
}

fn save_review_later(path: &std::path::Path, later: &std::collections::HashSet<String>) {
    let mut ids: Vec<&String> = later.iter().collect();
    ids.sort();
    let tmp = path.with_extension("json.tmp");
    let done = serde_json::to_string(&ids)
        .ok()
        .and_then(|t| std::fs::write(&tmp, t).ok())
        .and_then(|()| std::fs::rename(&tmp, path).ok());
    if done.is_none() {
        eprintln!("katniss panel-ext: can't save {}", path.display());
    }
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

fn short(s: &str) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut h);
    format!("{:x}", h.finish())
}

impl Ext {
    fn dcall(&self, op: &str, params: Value) -> anyhow::Result<Value> {
        let mut g = self.daemon.lock().unwrap_or_else(|e| e.into_inner());
        for attempt in 0..2 {
            if g.is_none() {
                *g = Some(Client::connect(&self.socket)?);
            }
            match g.as_mut().expect("connected").call(op, params.clone()) {
                Ok(v) => return Ok(v),
                Err(e) => {
                    // A closed connection is retried once on a fresh one; a refusal is the answer.
                    let msg = e.to_string();
                    if attempt == 0 && (msg.contains("closed") || msg.contains("Broken pipe")) {
                        *g = None;
                        continue;
                    }
                    return Err(e);
                }
            }
        }
        unreachable!("two attempts")
    }

    fn toast(&self, text: &str) {
        let _ = self
            .panel
            .send("ext_toast", json!({"text": text, "ttl_ms": 4000}));
    }

    /// A toast with an Undo button (Ctrl+Z); `undo` is what pressing it does.
    fn toast_undo(&self, text: &str, undo: Undo) {
        *self.undo.lock().unwrap_or_else(|e| e.into_inner()) = Some(undo);
        let _ = self.panel.send(
            "ext_toast",
            json!({"text": text, "ttl_ms": 6000,
                   "action": {"id": "undo", "label": "Undo", "keys": "ctrl+z"}}),
        );
    }

    fn rows(&self, request_id: u64, rows: Vec<Value>) {
        let _ = self.panel.send(
            "ext_rows",
            json!({"request_id": request_id, "rows": rows, "done": true}),
        );
    }

    fn view_rows(&self, session: u64, out: ViewOut) {
        let (rows, status, counts) = out;
        // Only the Todos view (where the todo was typed) takes the flag: another view's refresh that happens to
        // be sent first must not use it up.
        let is_todos = self
            .views
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&session)
            .is_some_and(|v| v.view == "todos");
        let clear = is_todos
            && self
                .clear_next
                .swap(false, std::sync::atomic::Ordering::SeqCst);
        let mut msg = json!({"view_session": session, "rows": rows, "status": status});
        if let Some(c) = counts {
            msg["counts"] = c;
        }
        if clear {
            msg["clear_query"] = json!(true);
        }
        let _ = self.panel.send("ext_view_rows", msg);
    }

    fn vault_path(&self) -> String {
        self.vault.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn on_query(self: &Arc<Self>, body: &Value) {
        let request_id = body["request_id"].as_u64().unwrap_or(0);
        let text = body["text"].as_str().unwrap_or("").trim();
        let today = self.today_key();
        let rows = match self.dcall(
            "search",
            json!({"query": text, "limit": 3, "semantic": false}),
        ) {
            Ok(v) => v["hits"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|h| {
                    if self.v5 {
                        entity_row_v5(HIT, h, &today, false)
                    } else {
                        entity_row(HIT, h, &today, false)
                    }
                })
                .collect(),
            Err(_) => Vec::new(),
        };
        self.rows(request_id, rows);
    }

    fn push_view(&self, session: u64, gen: u64, with_hits: bool) {
        let (view, text, chip, current, review, page, day, params) = {
            let g = self.views.lock().unwrap_or_else(|e| e.into_inner());
            match g.get(&session) {
                Some(v) if v.gen == gen => (
                    v.view.clone(),
                    v.text.clone(),
                    v.chip.clone(),
                    v.current.clone(),
                    v.review.clone(),
                    v.page,
                    v.day.clone(),
                    v.params.clone(),
                ),
                _ => return,
            }
        };
        // Reading views answer through `detail_view`.
        if v5::DETAIL_VIEWS.contains(&view.as_str()) {
            return;
        }
        // A slow fetch (Slack's conversations, a long list) shows the view's loading bar until it ends, error or not.
        let _loading = self.loading(Some(session));
        let result = match view.as_str() {
            "memory" => self.memory_rows(&text, &chip, page),
            "inbox" => self
                .dcall(
                    "inbox_list",
                    json!({"state": if chip == "done" { "done" } else { "open" }, "text": text.trim()}),
                )
                .map(|v| {
                    let rows: Vec<Value> = v["items"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(inbox_row)
                        .collect();
                    let n = rows.len();
                    let other = self
                        .dcall(
                            "inbox_list",
                            json!({"state": if chip == "done" { "open" } else { "done" }}),
                        )
                        .ok()
                        .and_then(|o| o["items"].as_array().map(Vec::len))
                        .unwrap_or(0);
                    let counts = if chip == "done" {
                        json!({"open": other, "done": n})
                    } else {
                        json!({"open": n, "done": other})
                    };
                    (rows, format!("{n} items"), Some(counts))
                }),
            "ask" => self.ask_view_rows(text.trim(), current.as_deref(), with_hits),
            "assistant" => self.assistant_rows(&text),
            "todos" => self.todos_view_rows(&text, &chip),
            "worklog" => self.worklog_view_rows(&text, &chip, day.as_deref()),
            "routines" => self.routines_rows(&text, &chip),
            "routine_log" => self.routine_log_rows(&params, &text, &chip),
            "routine_rules" => self.routine_rules_rows(&params, &text, &chip),
            "settings" => self.settings_view_rows(&text, &chip),
            "mail" => self.mail_view_rows(&text, &chip),
            "posts" => self.posts_view_rows(&text, &chip),
            "media" => self.media_view_rows(&text),
            "jira" => self.jira_view_rows(&text, &chip),
            "meetings" => match review {
                Some(id) => self.meeting_review_rows(session, &id),
                None => self.meetings_view_rows(&text, &chip),
            },
            // Reading views answer through `detail_view`.
            v if v5::DETAIL_VIEWS.contains(&v) => return,
            _ => return,
        };
        // A newer keystroke replaced this one while the daemon answered.
        let still = self
            .views
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&session)
            .is_some_and(|v| v.gen == gen);
        if !still {
            return;
        }
        match result {
            Ok(out) => self.view_rows(session, out),
            Err(e) => self.view_rows(
                session,
                (Vec::new(), format!("Katniss isn't answering: {e}"), None),
            ),
        }
    }

    fn on_view(self: &Arc<Self>, name: &str, body: &Value) {
        let Some(session) = body["view_session"].as_u64() else {
            return;
        };
        let gen = self.gen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        // The Work log left a picked day for a scope tab: its accessory, scope and empty text say so.
        let mut day_dropped: Option<String> = None;
        {
            let mut g = self.views.lock().unwrap_or_else(|e| e.into_inner());
            match name {
                "ext_view_open" => {
                    let view = body["view_id"].as_str().unwrap_or("").to_string();
                    let chip = if matches!(view.as_str(), "inbox" | "todos") {
                        "open"
                    } else if view == "worklog" {
                        "today"
                    } else if view == "settings" {
                        "agents"
                    } else if view == "mail" || view == "posts" {
                        "write"
                    } else {
                        "all"
                    };
                    g.insert(
                        session,
                        ViewState {
                            view,
                            text: String::new(),
                            chip: chip.into(),
                            gen,
                            current: None,
                            editing: None,
                            review: body["params"]["review"].as_str().map(str::to_string),
                            review_was_done: None,
                            timeform: body["params"]["entry"].as_i64().map(TimeForm::Entry),
                            setting: None,
                            params: body["params"].clone(),
                            page: 0,
                            composing: None,
                            turns: Vec::new(),
                            day: None,
                            post_editing: None,
                            post_draft: None,
                            parts_sent: None,
                        },
                    );
                }
                "ext_view_query" => {
                    if let Some(v) = g.get_mut(&session) {
                        let text = body["text"].as_str().unwrap_or("").to_string();
                        let filter = body["filter"].as_str();
                        if ui4::leaves_picked_day(v.day.is_some(), &v.chip, &v.text, filter, &text)
                        {
                            v.day = None;
                            day_dropped = filter.map(str::to_string);
                        }
                        if let Some(c) = filter.filter(|c| !c.is_empty()) {
                            if v.chip != c {
                                v.page = 0;
                                v.composing = None;
                            }
                            v.chip = c.to_string();
                        }
                        if v.text != text {
                            v.page = 0;
                        }
                        v.text = text;
                        v.gen = gen;
                    }
                }
                _ => {
                    g.remove(&session);
                    change::forget(session);
                    return;
                }
            }
        }
        if let Some(chip) = day_dropped {
            self.view_state(
                session,
                ui4::worklog_day_state(None, &chip, &self.today_key()),
            );
        }
        let me = self.clone();
        let detail = self
            .views
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&session)
            .is_some_and(|v| v5::DETAIL_VIEWS.contains(&v.view.as_str()));
        std::thread::spawn(move || {
            if detail {
                me.detail_view(session, gen);
                return;
            }
            me.push_view(session, gen, false);
            // Matches from your work follow a pause in typing: each one is an embedding on Katniss's GPU.
            std::thread::sleep(Duration::from_millis(300));
            me.push_view(session, gen, true);
        });
    }

    fn on_preview(self: &Arc<Self>, body: &Value) {
        let request_id = body["request_id"].as_u64().unwrap_or(0);
        let row_id = body["row_id"].as_str().unwrap_or("").to_string();
        // A slow preview (a Jira issue, a long note) shows the view's loading bar.
        let _loading = self.loading(body["view_session"].as_u64());
        let preview = if row_id.starts_with("a|") {
            self.assistant_preview(&row_id).unwrap_or_else(
                || json!({"type": "markdown", "markdown": "This conversation is gone."}),
            )
        } else if let Some(q) = row_id.strip_prefix("ask|").filter(|_| self.v5) {
            self.ask_row_preview(q)
        } else if let Some(q) = row_id.strip_prefix("ask|") {
            let st = self.ask_state(q);
            if st.running {
                json!({"type": "text", "stream_id": st.stream,
                       "initial": if st.partial.is_empty() { "Searching your history…".to_string() } else { st.partial.clone() }})
            } else if let Some(a) = &st.answer {
                json!({"type": "markdown", "markdown": answer_markdown(a, &st.citations, &self.today_key())})
            } else if let Some(e) = &st.error {
                json!({"type": "markdown", "markdown": format!("## {q}\n\nCouldn't answer: {e}\n\nPress **↵** to try again.")})
            } else {
                json!({"type": "markdown", "markdown": format!(
                    "## {q}\n\nPress **↵** to ask. The question and the matching work notes go to Claude, on your subscription.\n\n**Shift+↵** asks as a follow-up to the last answer.")})
            }
        } else if let Some(p) = v5::page_row_preview(&row_id) {
            p
        } else if let Some((kind, id)) = parse_entity_row(&row_id) {
            // Before every other prefix: a hit is the same entity wherever it is listed. A Daybook opens with the
            // timeline of its day (`ext-ui-4`).
            let p = self.entity_preview(kind, id);
            if kind == "day" {
                self.with_timeline(id, p)
            } else {
                p
            }
        } else if let Some(id) = row_id.strip_prefix("mt|") {
            match self.dcall("meeting_get", json!({"meeting": id})) {
                Ok(v) => crate::panel_meetings::meeting_preview(
                    &v["meeting"],
                    &v["markdown"]
                        .as_str()
                        .unwrap_or("")
                        .chars()
                        .take(60_000)
                        .collect::<String>(),
                ),
                Err(e) => {
                    json!({"type": "markdown", "markdown": format!("Can't read this meeting: {e}")})
                }
            }
        } else if let Some(rest) = row_id.strip_prefix("ms|") {
            self.speaker_preview(rest)
        } else if let Some(id) = row_id
            .strip_prefix("mr|")
            .or_else(|| row_id.strip_prefix("mn|"))
        {
            self.meeting_review_preview(id, row_id.starts_with("mr|"))
        } else if let Some((kind, id)) = row_id
            .split_once('|')
            .filter(|(k, _)| matches!(*k, "mx" | "ma" | "md" | "mf"))
        {
            self.review_row_preview(kind, id)
        } else if let Some(p) = self.posts_preview(&row_id, body["view_session"].as_u64()) {
            p
        } else if let Some(p) = self.connect_preview(&row_id, body["view_session"].as_u64()) {
            p
        } else if let Some(id) = row_id.strip_prefix("kl|") {
            self.learned_preview(id, body["view_session"].as_u64())
        } else if let Some(key) = row_id.strip_prefix("s|") {
            self.settings_preview(key, body["view_session"].as_u64())
        } else if let Some(id) = row_id.strip_prefix("su|") {
            match self.dcall("settings_list", json!({})) {
                Ok(l) if self.ui4 && id == "util" => {
                    crate::panel_settings::usage_summary_preview(&l, &self.today_key())
                }
                Ok(l) => crate::panel_settings::usage_preview(
                    &l,
                    id,
                    &self.today().format("%Y-%m-%d").to_string(),
                ),
                Err(e) => {
                    json!({"type": "markdown", "markdown": format!("Can't read the usage: {e}")})
                }
            }
        } else if row_id == "new" {
            self.todo_form_preview(None)
        } else if let Some(text) = row_id.strip_prefix("add|") {
            self.add_preview(text)
        } else if let Some(form) = row_id
            .strip_prefix("t|")
            .and_then(|id| id.parse::<i64>().ok())
            .and_then(|id| self.jira_form_preview(id, body["view_session"].as_u64()))
        {
            form
        } else if let Some(id) = row_id.strip_prefix("t|") {
            let (editing, timeform) = body["view_session"]
                .as_u64()
                .and_then(|n| {
                    self.views
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .get(&n)
                        .map(|v| (v.editing, v.timeform))
                })
                .unwrap_or((None, None));
            let want = id.parse::<i64>().unwrap_or(-1);
            if editing == Some(want) {
                self.todo_form_preview(Some(want))
            } else if let Some(form @ (TimeForm::Log(_) | TimeForm::Stop(_))) =
                timeform.filter(|f| matches!(f, TimeForm::Log(t) | TimeForm::Stop(t) if *t == want))
            {
                let text = self
                    .dcall("todo_get", json!({"todo": want}))
                    .ok()
                    .and_then(|v| v["todo"]["text"].as_str().map(str::to_string))
                    .unwrap_or_default();
                crate::panel_worklog::log_form(
                    &text,
                    &self.today().format("%Y-%m-%d").to_string(),
                    matches!(form, TimeForm::Stop(_)),
                )
            } else {
                match self.dcall("todo_get", json!({"todo": want})) {
                    Ok(v) => {
                        let today = self.clock.day_key(now_secs());
                        // A Jira task's preview has the issue's summary and description.
                        let issue = crate::panel_todos::jira_key(&v["todo"])
                            .filter(|_| v["todo"]["jira_issue"].is_object())
                            .and_then(|k| self.dcall("jira_issue", json!({"key": k})).ok());
                        crate::panel_todos::todo_preview(&v["todo"], &today, issue.as_ref())
                    }
                    Err(e) => {
                        json!({"type": "markdown", "markdown": format!("Can't read this todo: {e}")})
                    }
                }
            }
        } else if let Some(id) = row_id.strip_prefix("w|") {
            self.entry_preview(id, body["view_session"].as_u64())
        } else if let Some(id) = row_id.strip_prefix("rt|") {
            match self.dcall(
                "routine",
                json!({"action": "get", "routine": id.parse::<i64>().unwrap_or(0)}),
            ) {
                Ok(r) => crate::panel_routines::preview(&r, &crate::panel_routines::when),
                Err(e) => {
                    json!({"type": "markdown", "markdown": format!("Can't read this routine: {e}")})
                }
            }
        } else if let Some(rest) = row_id.strip_prefix("rl|") {
            self.routine_log_preview(rest)
        } else if let Some(rest) = row_id
            .strip_prefix("rr|")
            .or_else(|| row_id.strip_prefix("rv|"))
        {
            self.routine_rules_preview(&row_id[..3], rest)
        } else if row_id == "rtset" {
            json!({"type": "markdown", "title": "Your routines",
                   "markdown": "What Katniss keeps doing on her own. **↵** opens them: status, log, rules, pause and remove."})
        } else if let Some(id) = row_id.strip_prefix("h|") {
            match self.dcall("ask_history", json!({"limit": 200})) {
                Ok(v) => match v["items"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|i| i["ask"] == id.parse::<i64>().unwrap_or(-1))
                {
                    Some(it) => {
                        let cites = it["citations"].as_array().cloned().unwrap_or_default();
                        let today = v["today"]
                            .as_str()
                            .map_or_else(|| self.today_key(), str::to_string);
                        json!({"type": "markdown", "markdown": answer_markdown(it["answer"].as_str().unwrap_or(""), &cites, &today)})
                    }
                    None => json!({"type": "markdown", "markdown": "That question is gone."}),
                },
                Err(e) => {
                    json!({"type": "markdown", "markdown": format!("Katniss isn't answering: {e}")})
                }
            }
        } else if let Some(id) = row_id.strip_prefix("i|") {
            self.inbox_preview(id)
        } else {
            // Every request gets an answer: Katniss draws a skeleton until one comes, so a row with nothing to show
            // would keep it forever.
            json!({"type": "markdown", "markdown": ""})
        };
        let _ = self.panel.send(
            "ext_preview",
            json!({"request_id": request_id, "preview": preview}),
        );
    }

    /// A feature, session, PR or other stored thing: its note, or what the index holds.
    fn entity_preview(&self, kind: &str, id: &str) -> Value {
        if kind == "meeting" {
            if let Ok(v) = self.dcall("meeting_get", json!({"meeting": id})) {
                let md = v["markdown"].as_str().unwrap_or("");
                return crate::panel_meetings::meeting_preview(
                    &v["meeting"],
                    md.split("\n## Transcript").next().unwrap_or(md),
                );
            }
        }
        if kind == "todo" {
            if let Ok(id) = id.parse::<i64>() {
                if let Ok(v) = self.dcall("todo_get", json!({"todo": id})) {
                    return crate::panel_todos::todo_preview(&v["todo"], &self.today_key(), None);
                }
            }
        }
        match self.dcall("entity_get", json!({"kind": kind, "entity": id})) {
            Ok(v) => {
                let today = self.today_key();
                let mut p = tidy_entity_preview(kind, id, entity_preview_of(&v), &today);
                if kind == "day" {
                    p["title"] = json!(format!("Daybook · {}", day_title(id, &today)));
                }
                p
            }
            Err(e) => entity_error_preview(kind, &e.to_string()),
        }
    }

    fn inbox_preview(&self, id: &str) -> Value {
        let items = self.dcall("inbox_list", json!({"state": "open"}));
        let items = match items {
            Ok(v) => v,
            Err(e) => {
                return json!({"type": "markdown", "markdown": format!("Katniss isn't answering: {e}")})
            }
        };
        let mut all: Vec<Value> = items["items"].as_array().cloned().unwrap_or_default();
        if let Ok(v) = self.dcall("inbox_list", json!({"state": "done"})) {
            all.extend(v["items"].as_array().cloned().unwrap_or_default());
        }
        let Some(it) = all
            .iter()
            .find(|i| i["id"] == id.parse::<i64>().unwrap_or(-1))
        else {
            return json!({"type": "markdown", "markdown": "This item is gone."});
        };
        let body = it["body"].as_str().unwrap_or("");
        let title = it["title"].as_str().unwrap_or("").to_string();
        let mut props: Vec<Value> = Vec::new();
        let mut md = String::new();
        if it["kind"] == "feature_guess" {
            let sid = serde_json::from_str::<Value>(body)
                .ok()
                .and_then(|b| b["session"].as_str().map(str::to_string))
                .unwrap_or_else(|| body.to_string());
            props.push(
                json!({"label": "Asked because", "value": "Katniss wasn't sure", "tone": "muted"}),
            );
            match self.dcall("entity_get", json!({"kind": "session", "entity": sid})) {
                Ok(v) => md.push_str(&tidy_markdown(&first_paragraphs(
                    v["markdown"].as_str().unwrap_or(""),
                    900,
                ))),
                Err(_) => md.push_str("The session can't be read any more."),
            }
            props.push(
                json!({"label": "Choose", "value": "↵ yes · Ctrl+2 new feature · Ctrl+3 skip"}),
            );
        } else if it["kind"] == "pending_action" {
            props.push(json!({"label": "Choose", "value": "\u{21b5} send exactly this \u{b7} Ctrl+2 throw it away"}));
            md.push_str(&tidy_markdown(body));
        } else if it["kind"] == "vault_edit" {
            props.push(json!({"label": "What happened", "value": "You edited generated text"}));
            md.push_str("**Keep my edits** freezes that part of the note; **Regenerate it** replaces it at the next sync.");
        } else {
            let (p, m) = inbox_detail(it["kind"].as_str().unwrap_or(""), body);
            props.extend(p);
            md.push_str(&m);
        }
        json!({"type": "markdown", "title": title, "properties": props, "markdown": md})
    }

    fn open_url(&self, url: &str) {
        let _ = std::process::Command::new("xdg-open")
            .arg(url)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
    }

    fn copy(&self, text: &str) -> bool {
        use std::io::Write;
        let Ok(mut c) = std::process::Command::new("wl-copy")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
        else {
            return false;
        };
        if let Some(mut i) = c.stdin.take() {
            let _ = i.write_all(text.as_bytes());
        }
        true
    }

    fn open_note(&self, note: &str) {
        self.open_url(&obsidian_url(&self.vault_path(), note));
    }

    fn on_action(self: &Arc<Self>, body: &Value) {
        let row_id = body["row_id"].as_str().unwrap_or("").to_string();
        let action = body["action_id"].as_str().unwrap_or("").to_string();
        let view = body["view_session"].as_u64();
        let form = body["form"].clone();
        let me = self.clone();
        let query = body["query"].as_str().unwrap_or("").trim().to_string();
        let value = body["value"].clone();
        std::thread::spawn(move || {
            if row_id == "toast" {
                me.toast_action(&action, view);
            } else if row_id == "accessory" {
                // A search accessory changed (`ext-ui-4`): the Work log's day picker.
                me.accessory_action(view, &action, &value);
            } else if row_id.is_empty() && view.is_some() {
                // A detail view's own action (protocol v5): ↵ with text in the field brings it as `query`.
                me.detail_action(view.unwrap_or(0), &action, &query);
            } else if let Some(page) = row_id.strip_prefix("mpage|") {
                me.memory_page(view, page);
            } else if row_id.starts_with("a|") {
                me.assistant_row_action(&row_id, &action);
            } else if me.v5 && me.push_instead(&row_id, &action, view) {
                // A `push` action Katniss sent back: the view is pushed from here.
            } else if let Some(cmd) = row_id.strip_prefix("cmd:") {
                me.command(cmd, &action);
            } else if let Some(q) = row_id.strip_prefix("ask|") {
                me.ask_action(q, &action);
            } else if let Some(id) = row_id.strip_prefix("h|") {
                me.history_action(id, &action);
            } else if let Some((kind, id)) = parse_entity_row(&row_id) {
                me.entity_action(kind, id, &action);
            } else if row_id == "new" || row_id.starts_with("add|") || row_id.starts_with("t|") {
                me.todo_action(&row_id, &action, view, &form);
            } else if me.posts_action(&row_id, &action, &form, view) {
                // a post, the composer, Recent media, the LinkedIn card or a public project
            } else if me.connect_action(&row_id, &action, &form, view) {
                // an integration card, something to follow, a pending action or the composer
            } else if let Some(id) = row_id.strip_prefix("km|") {
                me.remembered_action(id, &action);
            } else if let Some(id) = row_id.strip_prefix("kl|") {
                me.learned_action(id, &action, view, &form);
            } else if let Some(key) = row_id.strip_prefix("s|") {
                me.settings_action(key, &action, view, &form);
            } else if let Some(id) = row_id.strip_prefix("w|") {
                me.entry_action(id, &action, view, &form);
            } else if let Some(id) = row_id.strip_prefix("rt|") {
                me.routine_action(id, &action);
            } else if let Some(rest) = row_id.strip_prefix("rr|") {
                me.routine_rule_action(rest, &action);
            } else if let Some(id) = row_id.strip_prefix("mt|") {
                me.meeting_action(id, &action, view);
            } else if let Some((kind, id)) = row_id
                .split_once('|')
                .filter(|(k, _)| matches!(*k, "mr" | "mn" | "ma" | "md" | "mf" | "mx" | "ms"))
            {
                me.meeting_review_action(kind, id, &action, view, &form);
            } else if let Some(id) = row_id.strip_prefix("i|") {
                me.inbox_action(id, &action, view);
            }
        });
    }

    fn command(self: &Arc<Self>, cmd: &str, action: &str) {
        match if action.is_empty() { cmd } else { action } {
            "close-day" if self.v5 => self.close_day_v5(),
            "copy-standup" if self.v5 => self.copy_standup_v5(),
            "close-day" => match self.dcall("day_close", json!({})) {
                Ok(v) => self.toast(&format!(
                    "Closing {}: the Daybook appears in Obsidian in a minute",
                    v["day"].as_str().unwrap_or("today")
                )),
                Err(e) => self.toast(&format!("Can't close the day: {e}")),
            },
            "copy-standup" => match self.dcall("days_list", json!({})) {
                Ok(v) => {
                    let standup = v["days"].as_array().into_iter().flatten().find_map(|d| {
                        d["standup"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                            .map(str::to_string)
                    });
                    match standup {
                        Some(s) if self.copy(&s) => self.toast("Standup copied"),
                        Some(_) => self.toast("Can't copy: wl-copy isn't available"),
                        None => {
                            self.toast("No standup yet: a day gets one when its Daybook is written")
                        }
                    }
                }
                Err(e) => self.toast(&format!("Katniss isn't answering: {e}")),
            },
            _ => {}
        }
    }

    fn entity_action(&self, kind: &str, id: &str, action: &str) {
        // A todo's title is its text.
        if kind == "todo" && action == "copy-title" {
            let text = id
                .parse::<i64>()
                .ok()
                .and_then(|t| self.dcall("todo_get", json!({"todo": t})).ok())
                .and_then(|v| v["todo"]["text"].as_str().map(str::to_string));
            match text {
                Some(t) if self.copy(&t) => self.toast("Todo copied"),
                _ => self.toast("Nothing to copy"),
            }
            return;
        }
        let got = self.dcall("entity_get", json!({"kind": kind, "entity": id}));
        let Ok(v) = got else {
            self.toast("Can't read this item");
            return;
        };
        match action {
            "open" => match v["note"].as_str() {
                Some(n) => self.open_note(n),
                None => self.toast("This item has no note in Obsidian yet"),
            },
            "open-pr" => match v["url"].as_str() {
                Some(u) => self.open_url(u),
                None => self.toast("No link for this pull request"),
            },
            "copy-link" => match v["obsidian_url"].as_str() {
                Some(u) if self.copy(u) => self.toast("Link copied"),
                _ => self.toast("Nothing to copy"),
            },
            "open-commit" => match v["url"].as_str() {
                Some(u) => self.open_url(u),
                None if self.copy(id) => {
                    self.toast("No GitHub page for this commit: its hash is copied")
                }
                None => self.toast("Can't copy: wl-copy isn't available"),
            },
            "copy-hash" => {
                if self.copy(id) {
                    self.toast("Hash copied");
                }
            }
            "copy-title" => match v["title"].as_str().filter(|t| !t.is_empty()) {
                Some(t) if self.copy(t) => self.toast("Copied"),
                _ => self.toast("Nothing to copy"),
            },
            _ => {}
        }
    }

    fn meetings_view_rows(&self, text: &str, chip: &str) -> anyhow::Result<ViewOut> {
        // The chip and the filter are the op's (V1): the assistant asks the same thing.
        let v = self.dcall(
            "meeting_list",
            json!({"limit": 200, "state": chip, "text": text.trim()}),
        )?;
        let today = v["today"].as_str().unwrap_or("").to_string();
        let all: Vec<Value> = v["items"].as_array().cloned().unwrap_or_default();
        let rows: Vec<Value> = all
            .iter()
            .map(|m| {
                if self.v5 {
                    crate::panel_meetings::meeting_row_v5(m, &today)
                } else {
                    crate::panel_meetings::meeting_row(m, &today)
                }
            })
            .collect();
        let n = rows.len();
        Ok((
            rows,
            format!("{n} meeting{}", if n == 1 { "" } else { "s" }),
            Some(v["counts"].clone()),
        ))
    }

    fn meeting_action(&self, id: &str, action: &str, view: Option<u64>) {
        let op = |a: &str| self.dcall("meeting_do", json!({"meeting": id, "action": a}));
        match action {
            "open" => match self.dcall("meeting_get", json!({"meeting": id})) {
                Ok(v) => match v["meeting"]["note"].as_str() {
                    Some(n) => self.open_note(n),
                    None => {
                        self.toast("The note isn't in Obsidian yet: it appears within two minutes")
                    }
                },
                Err(e) => self.toast(&format!("Can't open it: {e}")),
            },
            "copy" => match self.dcall("meeting_get", json!({"meeting": id})) {
                Ok(v) => {
                    let md = v["markdown"].as_str().unwrap_or("");
                    let summary = md.split("\n## Transcript").next().unwrap_or(md).trim();
                    if self.copy(summary) {
                        self.toast("Summary copied");
                    } else {
                        self.toast("Can't copy: wl-copy isn't available");
                    }
                }
                Err(e) => self.toast(&format!("Can't read it: {e}")),
            },
            "retry" | "retry-now" => match op(&action.replace('-', "_")) {
                Ok(v) => self.toast(&format!(
                    "Trying {} again",
                    v["queued"].as_str().unwrap_or("it")
                )),
                Err(e) => self.toast(&format!("Can't retry: {e}")),
            },
            "review" => {
                if let Some(session) = view {
                    if let Some(v) = self
                        .views
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .get_mut(&session)
                    {
                        v.review = Some(id.to_string());
                        v.review_was_done = None;
                    }
                }
            }
            "resummarize" => match op("resummarize") {
                Ok(_) => self.toast("Writing the notes again"),
                Err(e) => self.toast(&format!("Can't do that: {e}")),
            },
            "delete-audio" => match op("delete_audio") {
                Ok(v) => self.toast(&format!(
                    "Recording deleted ({:.0} MB freed); the notes and transcript stay",
                    v["freed_bytes"].as_f64().unwrap_or(0.0) / 1e6
                )),
                Err(e) => self.toast(&format!("Can't delete it: {e}")),
            },
            "forget" => match op("forget") {
                Ok(_) => self.toast("Meeting forgotten"),
                Err(e) => self.toast(&format!("Can't forget it: {e}")),
            },
            _ => return,
        }
        if let Some(session) = view {
            let gen = self.gen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if let Some(v) = self
                .views
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get_mut(&session)
            {
                v.gen = gen;
            }
            self.push_view(session, gen, false);
        }
    }

    /// The review of one meeting: the form for names and a note, the notes, the tasks it found for the person.
    fn meeting_review_rows(&self, session: u64, id: &str) -> anyhow::Result<ViewOut> {
        let v = self.dcall("meeting_get", json!({"meeting": id}))?;
        let m = v["meeting"].clone();
        let reviewed = m["reviewed"] == json!(true);
        let was_done = self
            .views
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get_mut(&session)
            .map_or(reviewed, |v| *v.review_was_done.get_or_insert(reviewed));
        // Names saved and every task answered while the review was open: it is done. Back to the list, and the
        // Island lets go. A meeting that was already reviewed when opened (to edit it) stays until "Done reviewing".
        if reviewed && !was_done {
            let was_open = {
                let mut g = self.views.lock().unwrap_or_else(|e| e.into_inner());
                g.values_mut()
                    .filter(|v| v.review.as_deref() == Some(id) && v.review_was_done != Some(true))
                    .map(|v| {
                        v.review = None;
                        v.review_was_done = None;
                    })
                    .count()
                    > 0
            };
            if was_open {
                self.toast("Review complete");
            }
            self.review_notice();
            return self.meetings_view_rows("", "all");
        }
        let today = self.clock.day_key(now_secs());
        let tasks: Vec<Value> = self
            .meeting_tasks(id)?
            .iter()
            .map(|t| crate::panel_todos::todo_row(t, &today, "Tasks it found for you"))
            .collect();
        let n = tasks.len();
        Ok((
            crate::panel_meetings::review_rows(
                &m,
                v["speakers"].as_array().map_or(&[][..], |a| a.as_slice()),
                tasks,
            ),
            format!("Review · {n} task{} for you", if n == 1 { "" } else { "s" }),
            None,
        ))
    }

    /// `rest` is `<meeting>|<idx>`: the form that names one voice.
    fn speaker_preview(&self, rest: &str) -> Value {
        let (id, idx) = rest.split_once('|').unwrap_or((rest, "0"));
        let (Ok(v), Ok(idx)) = (
            self.dcall("meeting_get", json!({"meeting": id})),
            idx.parse::<i64>(),
        ) else {
            return json!({"type": "markdown", "markdown": "Can't read this voice"});
        };
        let Some(sp) = v["speakers"]
            .as_array()
            .and_then(|a| a.iter().find(|s| s["idx"] == idx))
        else {
            return json!({"type": "markdown", "markdown": "This voice is gone"});
        };
        let people: Vec<String> = self
            .dcall("people_list", json!({}))
            .ok()
            .and_then(|p| p["names"].as_array().cloned())
            .unwrap_or_default()
            .iter()
            .filter_map(|n| n.as_str().map(str::to_string))
            .collect();
        crate::panel_meetings::speaker_form(sp, &people)
    }

    fn meeting_review_preview(&self, id: &str, form: bool) -> Value {
        match self.dcall("meeting_get", json!({"meeting": id})) {
            Ok(v) if form => {
                let people: Vec<String> = self
                    .dcall("people_list", json!({}))
                    .ok()
                    .and_then(|p| p["names"].as_array().cloned())
                    .unwrap_or_default()
                    .iter()
                    .filter_map(|n| n.as_str().map(str::to_string))
                    .collect();
                crate::panel_meetings::details_form(
                    &v["meeting"],
                    v["note_suggestion"].as_str().unwrap_or(""),
                    &people,
                )
            }
            Ok(v) => crate::panel_meetings::meeting_preview(
                &v["meeting"],
                v["markdown"]
                    .as_str()
                    .unwrap_or("")
                    .split("\n## Transcript")
                    .next()
                    .unwrap_or(""),
            ),
            Err(e) => {
                json!({"type": "markdown", "markdown": format!("Can't read this meeting: {e}")})
            }
        }
    }

    /// The suggested todos a meeting found for the person (`todo_list` items).
    fn meeting_tasks(&self, id: &str) -> anyhow::Result<Vec<Value>> {
        Ok(
            self.dcall("todo_list", json!({"status": "suggested", "limit": 300}))?["todos"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|t| {
                    t["source_kind"] == "meeting"
                        && t["source_id"]
                            .as_str()
                            .is_some_and(|s| s.split(':').next() == Some(id))
                })
                .cloned()
                .collect(),
        )
    }

    /// The preview of "No tasks", "Add all", "Discard all" or "Done reviewing" in a meeting's review.
    fn review_row_preview(&self, kind: &str, id: &str) -> Value {
        match (
            self.dcall("meeting_get", json!({"meeting": id})),
            self.meeting_tasks(id),
        ) {
            (Ok(v), Ok(tasks)) => crate::panel_meetings::review_row_preview(
                kind,
                &v["meeting"],
                v["speakers"].as_array().map_or(&[][..], |a| a.as_slice()),
                &tasks,
            ),
            (Err(e), _) | (_, Err(e)) => {
                json!({"type": "markdown", "markdown": format!("Can't read this meeting: {e}")})
            }
        }
    }

    fn meeting_review_action(
        self: &Arc<Self>,
        kind: &str,
        id: &str,
        action: &str,
        view: Option<u64>,
        form: &Value,
    ) {
        let op = |a: &str, extra: Value| {
            let mut p = json!({"meeting": id, "action": a});
            if let (Some(o), Some(e)) = (p.as_object_mut(), extra.as_object()) {
                o.extend(e.clone());
            }
            self.dcall("meeting_do", p)
        };
        let mut leave = false;
        match (kind, action) {
            ("mr", "save-details") => {
                // The tags field sends a list of names; an older form sends text.
                let names = if form["attendees"].is_array() {
                    form["attendees"].clone()
                } else {
                    json!(Self::form_value(form, "attendees").unwrap_or_default())
                };
                let note = Self::form_value(form, "description").unwrap_or_default();
                let title = Self::form_value(form, "title").unwrap_or_default();
                match op(
                    "details",
                    json!({"attendees": names, "description": note, "title": title}),
                ) {
                    Ok(v) => {
                        if v["reviewed"] == json!(true) {
                            self.review_notice();
                        }
                        let who: Vec<&str> = v["attendees"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(Value::as_str)
                            .collect();
                        self.toast(&if who.is_empty() {
                            "Saved. No names yet: you can add them any time".to_string()
                        } else {
                            format!("Saved: {}. Ask about them any time", who.join(", "))
                        });
                    }
                    Err(e) => self.toast(&format!("Can't save: {e}")),
                }
            }
            ("ms", "save-speaker") => {
                // `id` is `<meeting>|<idx>` for a voice.
                let (mid, idx) = id.split_once('|').unwrap_or((id, "0"));
                let name = form["who"].clone();
                match self.dcall(
                    "meeting_do",
                    json!({"meeting": mid, "action": "speaker", "idx": idx.parse::<i64>().unwrap_or(0), "name": name}),
                ) {
                    Ok(v) => self.toast(&format!("Saved: {}", v["label"].as_str().unwrap_or("voice"))),
                    Err(e) => self.toast(&format!("Can't save: {e}")),
                }
            }
            ("mn", "open") => {
                match self.dcall("meeting_get", json!({"meeting": id})) {
                    Ok(v) => match v["meeting"]["note"].as_str() {
                        Some(n) => self.open_note(n),
                        None => self
                            .toast("The note isn't in Obsidian yet: it appears within two minutes"),
                    },
                    Err(e) => self.toast(&format!("Can't open it: {e}")),
                }
                return;
            }
            ("ma", "add_all") => match op("add_all", json!({})) {
                Ok(v) => self.toast(&format!("{} added to your todos", v["changed"])),
                Err(e) => self.toast(&format!("Can't add them: {e}")),
            },
            ("md", "drop_all") => match op("drop_all", json!({})) {
                Ok(v) => self.toast(&format!("{} discarded", v["changed"])),
                Err(e) => self.toast(&format!("Can't discard them: {e}")),
            },
            ("mf", "finish") => {
                match op("finish_review", json!({})) {
                    Ok(_) => self.toast("Review done"),
                    Err(e) => self.toast(&format!("Can't finish: {e}")),
                }
                leave = true;
            }
            _ => return,
        }
        if let Some(session) = view {
            let gen = self.gen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if let Some(v) = self
                .views
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get_mut(&session)
            {
                v.gen = gen;
                if leave {
                    v.review = None;
                    v.review_was_done = None;
                }
            }
            self.push_view(session, gen, false);
        }
    }

    fn inbox_action(&self, id: &str, action: &str, view: Option<u64>) {
        let Ok(item) = id.parse::<i64>() else { return };
        match self.dcall("inbox_resolve", json!({"item": item, "action": action})) {
            Ok(v) => self.toast(v["said"].as_str().unwrap_or("Done")),
            Err(e) => self.toast(&format!("Can't do that: {e}")),
        }
        if let Some(session) = view {
            let gen = self.gen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if let Some(v) = self
                .views
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get_mut(&session)
            {
                v.gen = gen;
            }
            self.push_view(session, gen, false);
        }
    }

    fn ask_state(&self, q: &str) -> AskState {
        self.asks
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(q)
            .cloned()
            .unwrap_or_default()
    }

    /// The Ask view's list: the question being typed, the answer on screen with its sources, matches from
    /// your work, and (while the field is empty) earlier questions.
    fn ask_view_rows(
        &self,
        text: &str,
        current: Option<&str>,
        with_hits: bool,
    ) -> anyhow::Result<ViewOut> {
        let mut rows = Vec::new();
        if !text.is_empty() && Some(text) != current {
            rows.push(if self.v5 {
                ask_row_v5(text)
            } else {
                ask_row(text, self.ask_state(text).progress(), "Ask")
            });
        }
        if let Some(c) = current {
            let st = self.ask_state(c);
            rows.push(ask_row(c, st.progress(), "Answer"));
            let today = self.today_key();
            rows.extend(st.citations.iter().map(|c| source_row(c, &today)));
        }
        if with_hits && text.chars().count() >= 3 && Some(text) != current {
            if let Ok(v) = self.dcall("search", json!({"query": text, "limit": 8})) {
                for h in v["hits"].as_array().into_iter().flatten() {
                    let mut r = if self.v5 {
                        entity_row_v5(HIT, h, &self.today_key(), false)
                    } else {
                        entity_row(HIT, h, &self.today_key(), false)
                    };
                    r["group"] = json!("Found in your work");
                    rows.push(r);
                }
            }
        }
        if text.is_empty() {
            let v = self.dcall("ask_history", json!({"limit": 15}))?;
            let today = v["today"].as_str().unwrap_or("").to_string();
            for it in v["items"].as_array().into_iter().flatten() {
                if it["question"].as_str() != current {
                    rows.push(if self.v5 {
                        history_row_v5(it, &today)
                    } else {
                        history_row(it, &today)
                    });
                }
            }
        }
        Ok((
            rows,
            if self.v5 {
                "↵ asks · Earlier answers open with their sources".into()
            } else {
                "↵ asks · Shift+↵ follows up on the last answer".into()
            },
            None,
        ))
    }

    /// Re-sends every open Ask view, which also makes Katniss ask for the selected row's preview again.
    fn refresh_ask_views(self: &Arc<Self>, set_current: Option<&str>) {
        let sessions: Vec<(u64, u64)> = {
            let mut g = self.views.lock().unwrap_or_else(|e| e.into_inner());
            g.iter_mut()
                .filter(|(_, v)| v.view == "ask")
                .map(|(n, v)| {
                    let gen = self.gen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    v.gen = gen;
                    if let Some(q) = set_current {
                        v.current = Some(q.to_string());
                    }
                    (*n, gen)
                })
                .collect()
        };
        for (n, gen) in sessions {
            let me = self.clone();
            std::thread::spawn(move || me.push_view(n, gen, true));
        }
    }

    fn ask_action(self: &Arc<Self>, q: &str, action: &str) {
        let state = self.ask_state(q);
        match action {
            "copy" => match &state.answer {
                Some(a) if self.copy(a) => self.toast("Answer copied"),
                _ => self.toast("Nothing to copy yet"),
            },
            "open-source" => match state.citations.iter().find_map(|c| c["note"].as_str()) {
                Some(note) => self.open_note(note),
                None => self.toast("This answer has no source note to open"),
            },
            "ask" | "again" | "retry" | "follow-up" => {
                if state.running {
                    return;
                }
                self.refresh_ask_views(Some(q));
                self.run_ask(q, action == "follow-up");
            }
            _ => {}
        }
    }

    fn history_action(self: &Arc<Self>, id: &str, action: &str) {
        let Ok(v) = self.dcall("ask_history", json!({"limit": 200})) else {
            self.toast("Katniss isn't answering");
            return;
        };
        let Some(it) = v["items"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|i| i["ask"] == id.parse::<i64>().unwrap_or(-1))
        else {
            self.toast("That question is gone");
            return;
        };
        let q = it["question"].as_str().unwrap_or("").to_string();
        match action {
            "copy" => {
                if !self.copy(it["answer"].as_str().unwrap_or("")) {
                    self.toast("Can't copy: wl-copy isn't available");
                }
            }
            "again" => self.ask_action(&q, "again"),
            "show" => {
                {
                    let mut g = self.asks.lock().unwrap_or_else(|e| e.into_inner());
                    let st = g.entry(q.clone()).or_default();
                    if !st.running {
                        st.answer = Some(it["answer"].as_str().unwrap_or("").to_string());
                        st.citations = it["citations"].as_array().cloned().unwrap_or_default();
                        st.error = None;
                    }
                }
                self.refresh_ask_views(Some(&q));
            }
            _ => {}
        }
    }

    /// The last answered questions (Shift+↵'s history), or none: an ask that isn't a follow-up starts a new chain.
    fn chain_history(&self, follow_up: bool) -> Vec<Value> {
        let mut chain = self.chain.lock().unwrap_or_else(|e| e.into_inner());
        if !follow_up {
            chain.clear();
        }
        chain.iter().map(|(q, a)| json!({"q": q, "a": a})).collect()
    }

    /// Marks `q` as being asked and gives its new stream id; `None` while it is already being asked.
    fn begin_ask(&self, q: &str) -> Option<String> {
        let mut g = self.asks.lock().unwrap_or_else(|e| e.into_inner());
        let st = g.entry(q.to_string()).or_default();
        if st.running {
            return None;
        }
        st.runs += 1;
        st.stream = format!("ask-{}-{}", short(q), st.runs);
        st.running = true;
        // v5 shows its thinking as `status`, not as text of the answer.
        st.partial = if self.v5 {
            String::new()
        } else {
            "Searching your history…".into()
        };
        st.answer = None;
        st.error = None;
        st.citations.clear();
        st.model = None;
        st.elapsed_ms = None;
        st.reading = 0;
        st.started = Some(std::time::Instant::now());
        Some(st.stream.clone())
    }

    fn run_ask(self: &Arc<Self>, q: &str, follow_up: bool) {
        let history = self.chain_history(follow_up);
        if let Some(stream) = self.begin_ask(q) {
            self.stream_ask(q, &stream, history);
        }
    }

    /// Asks the daemon and streams the answer to Katniss as `ext_text` events on `stream`: text as it is written, and
    /// on a Katniss that speaks v5 the thinking (`status`), the `sources` and `finish` too.
    fn stream_ask(self: &Arc<Self>, q: &str, stream: &str, history: Vec<Value>) {
        let v5 = self.v5;
        let send = |v: Value| {
            let mut o = v;
            o["stream_id"] = json!(stream);
            let _ = self.panel.send("ext_text", o);
        };
        let set_partial = |t: &str| {
            if let Some(st) = self
                .asks
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get_mut(q)
            {
                st.partial = t.to_string();
            }
        };
        if v5 {
            send(json!({"status": "Searching your history…"}));
        } else {
            send(json!({"replace": "Searching your history…"}));
        }
        let mut client = match Client::connect(&self.socket) {
            Ok(c) => c,
            Err(e) => {
                send(json!({"error": format!("Katniss isn't running: {e}")}));
                self.finish_ask(q, Err(format!("Katniss isn't running: {e}")));
                return;
            }
        };
        let mut raw = String::new();
        let mut outcome: Option<(String, Vec<Value>)> = None;
        let mut failure: Option<String> = None;
        let mut model: Option<String> = None;
        let r = client.call_events(
            "ask",
            json!({"question": q, "history": history}),
            Duration::from_secs(120),
            &mut |ev| match ev["event"].as_str() {
                Some("ask_reading") => {
                    let n = ev["documents"].as_u64().unwrap_or(0);
                    if let Some(st) = self
                        .asks
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .get_mut(q)
                    {
                        st.reading = n;
                    }
                    if v5 && n > 0 {
                        let notes = if n == 1 { "note" } else { "notes" };
                        send(json!({"status": format!("Reading {n} {notes}")}));
                    } else if n > 0 && raw.is_empty() {
                        let t = format!("Reading {n} documents…");
                        set_partial(&t);
                        send(json!({"replace": t}));
                    }
                    true
                }
                Some("ask_delta") => {
                    raw.push_str(ev["delta"].as_str().unwrap_or(""));
                    let t = clean_stream(&raw);
                    set_partial(&t);
                    send(json!({"replace": t}));
                    true
                }
                Some("ask_done") => {
                    outcome = Some((
                        ev["text"].as_str().unwrap_or("").to_string(),
                        ev["citations"].as_array().cloned().unwrap_or_default(),
                    ));
                    model = ev["model"].as_str().map(str::to_string);
                    false
                }
                Some("ask_waiting") => {
                    failure = Some(format!(
                        "Claude isn't available right now: {}",
                        ev["why"].as_str().unwrap_or("usage limit")
                    ));
                    false
                }
                Some("ask_error") => {
                    failure = Some(
                        ev["message"]
                            .as_str()
                            .unwrap_or("something went wrong")
                            .to_string(),
                    );
                    false
                }
                _ => true,
            },
        );
        let elapsed_ms = self
            .ask_state(q)
            .started
            .map_or(0, |t| t.elapsed().as_millis() as u64);
        if let Some(st) = self
            .asks
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get_mut(q)
        {
            st.elapsed_ms = Some(elapsed_ms);
            st.model = model.clone();
        }
        match (r, outcome, failure) {
            (_, Some((text, citations)), _) => {
                if v5 {
                    // The final text (the daemon drops citations of notes it didn't give), its sources, the time.
                    let mut finish = json!({"elapsed_ms": elapsed_ms});
                    if let Some(m) = &model {
                        finish["model"] = json!(m);
                    }
                    let mut parts = json!({"replace": text, "sources": source_items(&citations, &self.today_key()),
                                           "finish": finish, "done": true});
                    // Follow-ups from the sources it cites (`ext-ui-4`), made here without a model call.
                    let suggestions = ui4::suggestions(&citations, &[q.to_string()]);
                    if self.ui4 && !suggestions.is_empty() {
                        parts["suggestions"] = json!(suggestions);
                    }
                    send(parts);
                } else {
                    send(json!({"done": true}));
                }
                if !text.starts_with("I couldn't find") {
                    let mut chain = self.chain.lock().unwrap_or_else(|e| e.into_inner());
                    chain.push((q.to_string(), text.clone()));
                    let drop = chain.len().saturating_sub(3);
                    chain.drain(..drop);
                }
                self.finish_ask(q, Ok((text, citations)));
            }
            (_, None, Some(msg)) => {
                send(json!({"error": msg.clone()}));
                self.finish_ask(q, Err(msg));
            }
            (Err(e), None, None) => {
                send(json!({"error": e.to_string()}));
                self.finish_ask(q, Err(e.to_string()));
            }
            (Ok(_), None, None) => {
                let m = "Katniss ended the answer early".to_string();
                send(json!({"error": m.clone()}));
                self.finish_ask(q, Err(m));
            }
        }
    }

    fn finish_ask(self: &Arc<Self>, q: &str, result: Result<(String, Vec<Value>), String>) {
        {
            let mut g = self.asks.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(st) = g.get_mut(q) {
                st.running = false;
                match result {
                    Ok((text, citations)) => {
                        st.answer = Some(text);
                        st.citations = citations;
                    }
                    Err(e) => st.error = Some(e),
                }
            }
        }
        // The list gains its sources, and the preview is requested again: now as Markdown.
        self.refresh_ask_views(None);
        // An answer view showing it draws the finished conversation, with the status line.
        self.refresh_answer_views(q);
    }

    fn handle(self: &Arc<Self>, name: &str, body: &Value) {
        match name {
            "ext_query" => {
                let me = self.clone();
                let body = body.clone();
                std::thread::spawn(move || me.on_query(&body));
            }
            "ext_view_open" | "ext_view_query" | "ext_view_close" => self.on_view(name, body),
            "ext_preview_request" => {
                let me = self.clone();
                let body = body.clone();
                std::thread::spawn(move || me.on_preview(&body));
            }
            "ext_action" => self.on_action(body),
            "island_action" => {
                let me = self.clone();
                let body = body.clone();
                std::thread::spawn(move || me.on_island_action(&body));
            }
            _ => {}
        }
    }
}

impl Ext {
    /// Today as `YYYY-MM-DD`, Katniss's day key.
    fn today_key(&self) -> String {
        self.today().format("%Y-%m-%d").to_string()
    }

    fn today(&self) -> chrono::NaiveDate {
        self.clock.day_of(now_secs())
    }

    fn projects(&self) -> Vec<(i64, String)> {
        let mut p: Vec<(i64, String)> = self
            .dcall("projects_list", json!({}))
            .ok()
            .and_then(|v| v["projects"].as_array().cloned())
            .unwrap_or_default()
            .iter()
            .filter(|p| p["excluded"] != true)
            .filter_map(|p| Some((p["id"].as_i64()?, p["name"].as_str()?.to_string())))
            .collect();
        p.sort_by_key(|a| a.1.to_lowercase());
        p
    }

    /// The Todos view's list (PLAN A7.2): due groups for open work, `+ text` as an add row, a New row.
    fn todos_view_rows(&self, text: &str, chip: &str) -> anyhow::Result<ViewOut> {
        let status = match chip {
            "waiting" | "done" | "suggested" | "all" => chip,
            _ => "open",
        };
        let adding = text.trim_start().strip_prefix('+').map(str::trim);
        let v = self.dcall(
            "todo_list",
            json!({"status": status, "text": if adding.is_some() { "" } else { text.trim() }, "limit": 300}),
        )?;
        let today_key = v["today"].as_str().unwrap_or("").to_string();
        let mut rows = Vec::new();
        match adding {
            Some(t) if !t.is_empty() => {
                let q = self
                    .dcall("todo_parse", json!({"text": t}))
                    .unwrap_or(Value::Null);
                rows.push(crate::panel_todos::add_row(t, &q, &today_key));
            }
            _ if text.trim().is_empty() && matches!(chip, "" | "open" | "waiting" | "all") => {
                rows.push(crate::panel_todos::new_row());
            }
            _ => {}
        }
        let todos = v["todos"].as_array().cloned().unwrap_or_default();
        for t in &todos {
            let mut row = crate::panel_todos::todo_row(
                t,
                &today_key,
                &crate::panel_todos::group_for(t, status),
            );
            if self.v5 && matches!(t["status"].as_str(), Some("open" | "waiting")) {
                crate::panel_todos::add_change_action(&mut row, &t["todo"].to_string());
            }
            rows.push(row);
        }
        let n = todos.len();
        Ok((
            rows,
            format!("{n} todos · + adds one · #project @person fri"),
            v.get("counts").cloned(),
        ))
    }

    fn todo_form_preview(&self, todo: Option<i64>) -> Value {
        let t = todo
            .and_then(|id| self.dcall("todo_get", json!({"todo": id})).ok())
            .map(|v| v["todo"].clone());
        crate::panel_todos::todo_form(t.as_ref(), &self.projects())
    }

    fn add_preview(&self, text: &str) -> Value {
        let q = self
            .dcall("todo_parse", json!({"text": text}))
            .unwrap_or(Value::Null);
        crate::panel_todos::add_preview(text, &q, &self.today().format("%Y-%m-%d").to_string())
    }

    /// Re-sends every open Todos view (which also makes Katniss ask for the selected row's preview again).
    /// `editing`: `(Some(view), todo)` sets which todo's form shows in one view, `(None, todo)` in all.
    fn refresh_todo_views(self: &Arc<Self>, editing: Option<(Option<u64>, Option<i64>)>) {
        let sessions: Vec<(u64, u64)> = {
            let mut g = self.views.lock().unwrap_or_else(|e| e.into_inner());
            g.iter_mut()
                .filter(|(_, v)| {
                    matches!(v.view.as_str(), "todos" | "meetings" | "worklog" | "jira")
                })
                .map(|(n, v)| {
                    let gen = self.gen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    v.gen = gen;
                    match editing {
                        Some((Some(only), e)) if only == *n => {
                            v.editing = e;
                            v.timeform = None;
                        }
                        Some((None, e)) => {
                            v.editing = e;
                            v.timeform = None;
                        }
                        _ => {}
                    }
                    (*n, gen)
                })
                .collect()
        };
        for (n, gen) in sessions {
            let me = self.clone();
            std::thread::spawn(move || me.push_view(n, gen, false));
        }
    }

    /// Shows a time form in the preview of the row that is selected.
    fn show_timeform(self: &Arc<Self>, view: Option<u64>, form: TimeForm) {
        {
            let mut g = self.views.lock().unwrap_or_else(|e| e.into_inner());
            for (n, v) in g.iter_mut() {
                if view.is_none_or(|only| only == *n) {
                    v.timeform = Some(form);
                    v.editing = None;
                }
            }
        }
        self.refresh_todo_views(None);
    }

    /// The Settings view: one chip of settings, or the usage.
    fn settings_view_rows(&self, text: &str, chip: &str) -> anyhow::Result<ViewOut> {
        if chip == "follow" {
            return self.follow_rows(text);
        }
        if chip == "remembers" {
            return self.remembered_rows(text);
        }
        if chip == crate::panel_learned::CHIP {
            return self.learned_rows(text);
        }
        let list = self.dcall("settings_list", json!({}))?;
        let today = self.today().format("%Y-%m-%d").to_string();
        let mut rows = if chip == "integrations" {
            let mut r = self.integration_cards(text)?;
            r.extend(self.social_settings_rows(text));
            r
        } else {
            Vec::new()
        };
        if chip == "usage" && self.ui4 {
            rows.extend(crate::panel_settings::usage_rows_ui4(&list, &today));
        } else {
            rows.extend(crate::panel_settings::rows(&list, chip, text, &today));
        }
        // Settings → Agents ends with the routines (3D): ↵ opens the manager.
        if chip == "agents"
            && (text.trim().is_empty() || "your routines".contains(&text.trim().to_lowercase()))
        {
            if let Ok(l) = self.dcall("routine", json!({"action": "list"})) {
                rows.push(crate::panel_routines::settings_row(&l));
            }
        }
        let n = rows.len();
        let status = match chip {
            "usage" => usage_status(&list),
            "integrations" => format!("{n} rows · ↵ on a service reads it now · the switches below are saved in settings.toml"),
            _ => format!("{n} settings · ↵ changes one · saved in settings.toml, config.toml is never rewritten"),
        };
        Ok((rows, status, None))
    }

    /// What she was told to remember (A22.7): one row each, Ctrl+Delete forgets it (with an Undo).
    fn remembered_rows(&self, text: &str) -> anyhow::Result<ViewOut> {
        let v = self.dcall("memories", json!({}))?;
        let needle = text.trim().to_lowercase();
        let rows: Vec<Value> = v["memories"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|m| needle.is_empty() || m["text"].as_str().unwrap_or("").to_lowercase().contains(&needle))
            .map(|m| {
                let kind = m["kind"].as_str().unwrap_or("fact");
                let label = match kind {
                    "alias" => "Name",
                    "preference" => "Preference",
                    _ => "Fact",
                };
                json!({"id": format!("km|{}", m["memory"]), "title": m["text"], "icon": "bookmark",
                       "accessories": [{"text": label, "tone": "muted"}], "keywords": [kind],
                       "actions": [{"id": "forget", "label": "Forget this", "keys": "ctrl+delete"}]})
            })
            .collect();
        let status = format!(
            "{} kept · she reads them every day · Ctrl+Delete forgets one",
            rows.len()
        );
        Ok((rows, status, None))
    }

    fn remembered_action(self: &Arc<Self>, id: &str, action: &str) {
        let Ok(id) = id.parse::<i64>() else { return };
        if action != "forget" {
            return;
        }
        match self.dcall("forget", json!({"memory": id})) {
            Ok(v) => self.toast_undo(
                "Forgotten",
                Undo::Remembered(
                    v["kind"].as_str().unwrap_or("fact").to_string(),
                    v["text"].as_str().unwrap_or("").to_string(),
                ),
            ),
            Err(e) => self.toast(&format!("Can't forget it: {e}")),
        }
        self.refresh_views_of(&["settings"], None);
    }

    /// What she has learned (D73): the status row, what waits for the person's yes, what is in use.
    fn learned_rows(&self, text: &str) -> anyhow::Result<ViewOut> {
        let list = self.dcall("learn", json!({"action": "list", "state": "live"}))?;
        let status = self.dcall("learn", json!({"action": "status"}))?;
        let (rows, line) = crate::panel_learned::rows(&list, &status, text);
        Ok((rows, line, None))
    }

    /// A lesson's detail, its edit form or (after "Why this one") what she saw; the status row's is how she is doing.
    fn learned_preview(&self, id: &str, view: Option<u64>) -> Value {
        let say = |m: String| json!({"type": "markdown", "markdown": m});
        if id == "status" {
            return match self.dcall("learn", json!({"action": "status"})) {
                Ok(st) => crate::panel_learned::status_preview(&st, &self.today_key()),
                Err(e) => say(format!("Can't read how she is learning: {e}")),
            };
        }
        let Ok(n) = id.parse::<i64>() else {
            return say("This lesson is gone.".into());
        };
        let shown = view.and_then(|n| {
            self.views
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&n)
                .and_then(|v| v.setting.clone())
        });
        let editing = shown.as_deref() == Some(&format!("kl|{n}"));
        let why = shown.as_deref() == Some(&format!("kw|{n}"));
        match self.dcall("learn", json!({"action": "show", "lesson": n})) {
            Ok(v) if editing => crate::panel_learned::form(&v["lesson"]),
            Ok(v) => {
                let events: Vec<Value> = v["events"].as_array().cloned().unwrap_or_default();
                crate::panel_learned::preview(
                    &v["lesson"],
                    &events,
                    why,
                    &crate::panel_routines::when,
                )
            }
            Err(e) => say(format!("Can't read this lesson: {e}")),
        }
    }

    /// Every action of the lessons page is the daemon's `learn` op (D40); a forget, an edit and a pause have an Undo.
    fn learned_action(self: &Arc<Self>, id: &str, action: &str, view: Option<u64>, form: &Value) {
        let lesson = id.parse::<i64>().ok();
        let done = |me: &Arc<Self>, r: anyhow::Result<Value>, undo: Option<Undo>| {
            match r {
                Ok(v) => {
                    let said =
                        crate::panel_learned::toast_for(action, v["said"].as_str().unwrap_or(""));
                    match undo {
                        Some(u) => me.toast_undo(&said, u),
                        None => me.toast(&said),
                    }
                }
                Err(e) => me.toast(&format!("Can't do that: {e}")),
            }
            me.refresh_settings_views(Some((None, None)));
        };
        match (action, lesson) {
            ("pause" | "resume", _) if id == "status" => {
                let r = self.dcall("learn", json!({"action": action, "scope": "all"}));
                done(self, r, Some(Undo::LearningPaused(action == "pause")));
            }
            ("keep", Some(n)) => {
                let r = self.dcall("learn", json!({"action": "keep", "lesson": n}));
                done(self, r, None);
            }
            ("forget", Some(n)) => {
                let r = self.dcall("learn", json!({"action": "forget", "lesson": n}));
                done(self, r, Some(Undo::LessonForgotten(n)));
            }
            ("edit", Some(_)) => {
                self.refresh_settings_views(Some((view, Some(format!("kl|{id}")))));
            }
            ("why", Some(_)) => {
                self.refresh_settings_views(Some((view, Some(format!("kw|{id}")))));
            }
            ("learn-save", Some(n)) => {
                let Some(text) = Self::form_value(form, "text").filter(|t| !t.is_empty()) else {
                    self.toast("Say it in a few words");
                    return;
                };
                let old = self
                    .dcall("learn", json!({"action": "show", "lesson": n}))
                    .ok()
                    .and_then(|v| v["lesson"]["text"].as_str().map(str::to_string));
                let r = self.dcall(
                    "learn",
                    json!({"action": "edit", "lesson": n, "text": text}),
                );
                let undo = old.map(|o| Undo::LessonEdited(n, o));
                done(self, r, undo);
            }
            _ => {}
        }
    }

    fn settings_preview(&self, key: &str, view: Option<u64>) -> Value {
        let editing = view.is_some_and(|n| {
            self.views
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&n)
                .is_some_and(|v| v.setting.as_deref() == Some(key))
        });
        match self.dcall("settings_list", json!({})) {
            Ok(l) if editing => crate::panel_settings::form(&l, key),
            Ok(l) => crate::panel_settings::preview(&l, key),
            Err(e) => {
                json!({"type": "markdown", "markdown": format!("Can't read the settings: {e}")})
            }
        }
    }

    /// Re-sends every open Settings view (and so asks again for the selected row's preview).
    fn refresh_settings_views(self: &Arc<Self>, editing: Option<(Option<u64>, Option<String>)>) {
        let sessions: Vec<(u64, u64)> = {
            let mut g = self.views.lock().unwrap_or_else(|e| e.into_inner());
            g.iter_mut()
                .filter(|(_, v)| v.view == crate::panel_settings::VIEW)
                .map(|(n, v)| {
                    let gen = self.gen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    v.gen = gen;
                    match &editing {
                        Some((Some(only), e)) if only == n => v.setting = e.clone(),
                        Some((None, e)) => v.setting = e.clone(),
                        _ => {}
                    }
                    (*n, gen)
                })
                .collect()
        };
        for (n, gen) in sessions {
            let me = self.clone();
            std::thread::spawn(move || me.push_view(n, gen, false));
        }
    }

    fn settings_action(self: &Arc<Self>, key: &str, action: &str, view: Option<u64>, form: &Value) {
        match action {
            "edit" => self.refresh_settings_views(Some((view, Some(key.to_string())))),
            "reset" => match self.dcall("settings_set", json!({"changes": {key: Value::Null}})) {
                Ok(_) => {
                    self.toast("Back to config.toml");
                    self.refresh_settings_views(Some((None, None)));
                }
                Err(e) => self.toast(&format!("Can't reset: {e}")),
            },
            "set-save" => {
                let Some(value) = Self::form_value(form, "value").filter(|v| !v.is_empty()) else {
                    self.toast("Enter a value");
                    return;
                };
                let mut changes = json!({key: value});
                // Choosing the other agent's place swaps the two: each step alone would be refused.
                if let Ok(l) = self.dcall("settings_list", json!({})) {
                    let get = |k: &str| {
                        l["items"]
                            .as_array()
                            .and_then(|a| a.iter().find(|i| i["key"] == k))
                            .and_then(|i| i["value"].as_str().map(str::to_string))
                    };
                    let (other, mine) = match key {
                        "llm.primary" => ("llm.backup", "llm.primary"),
                        "llm.backup" => ("llm.primary", "llm.backup"),
                        _ => ("", ""),
                    };
                    if !other.is_empty() && get(other).as_deref() == Some(value.as_str()) {
                        if let Some(old) = get(mine) {
                            changes[other] = json!(old);
                        }
                    }
                }
                let swapped = changes.as_object().is_some_and(|c| c.len() > 1);
                match self.dcall("settings_set", json!({"changes": changes})) {
                    Ok(v) => {
                        let restart = v["restart_needed"]
                            .as_array()
                            .is_some_and(|a| !a.is_empty());
                        self.toast(&match (swapped, restart) {
                            _ if key == "assistant.voice" => {
                                "Saved. Katniss speaks in this voice now; Ctrl T plays it"
                                    .to_string()
                            }
                            (true, _) => "Saved. The two agents traded places".to_string(),
                            (_, true) => "Saved. It applies after katnissd restarts".to_string(),
                            _ => "Saved. It applies from the next job".to_string(),
                        });
                        self.refresh_settings_views(Some((None, None)));
                    }
                    // A refused value keeps the form open with the reason.
                    Err(e) => self.toast(&format!("Not saved: {e}")),
                }
            }
            "test" if key == "assistant.voice" => {
                // Its own connection: rendering takes a moment and the views keep the shared one.
                let r = Client::connect(&self.socket).and_then(|mut c| {
                    c.call_slow("voice_preview", json!({}), Duration::from_secs(30))
                });
                match r {
                    Ok(v) => self.toast(&format!(
                        "Playing {}",
                        v["label"].as_str().unwrap_or("her voice")
                    )),
                    Err(e) => self.toast(&format!("Can't play it: {e}")),
                }
            }
            "test" => {
                let which = if key == "llm.backup" {
                    "backup"
                } else {
                    "primary"
                };
                self.toast("Testing: one real model call…");
                // Its own connection: the call takes seconds and the views keep using the shared one.
                let r = Client::connect(&self.socket).and_then(|mut c| {
                    c.call_slow(
                        "agent_test",
                        json!({"agent": which}),
                        Duration::from_secs(90),
                    )
                });
                match r {
                    Ok(v) if v["passed"] == json!(true) => self.toast(&format!(
                        "{} answered in {:.1} s ({})",
                        v["agent"].as_str().unwrap_or("The agent"),
                        v["ms"].as_f64().unwrap_or(0.0) / 1000.0,
                        v["model"].as_str().unwrap_or("?")
                    )),
                    Ok(v) => self.toast(&format!(
                        "{} didn't answer: {}",
                        v["agent"].as_str().unwrap_or("The agent"),
                        v["error"].as_str().unwrap_or("unknown error")
                    )),
                    Err(e) => self.toast(&format!("Can't test: {e}")),
                }
                self.refresh_settings_views(Some((None, None)));
            }
            _ => {}
        }
    }

    /// Routines (A26.8): every routine, needs-you first.
    fn routines_rows(&self, text: &str, chip: &str) -> anyhow::Result<ViewOut> {
        let v = self.dcall("routine", json!({"action": "list", "text": text.trim()}))?;
        let list: Vec<Value> = v["routines"].as_array().cloned().unwrap_or_default();
        let (rows, status, counts) = crate::panel_routines::rows(&list, chip);
        Ok((rows, status, Some(counts)))
    }

    /// A routine's log (pushed with `{routine}`): its lines, newest first.
    fn routine_log_rows(&self, params: &Value, text: &str, chip: &str) -> anyhow::Result<ViewOut> {
        let id = params["routine"].as_i64().unwrap_or(0);
        let kind = if chip == "all" {
            Value::Null
        } else {
            json!(chip)
        };
        let v = self.dcall(
            "routine",
            json!({"action": "log", "routine": id, "kind": kind, "limit": 200}),
        )?;
        let words = text.trim().to_lowercase();
        let rows: Vec<Value> = v["events"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|e| words.is_empty() || e.to_string().to_lowercase().contains(&words))
            .map(|e| {
                let mut r = crate::panel_routines::log_row(e, &crate::panel_routines::when);
                r["id"] = json!(format!("rl|{id}|{}", e["event"]));
                r
            })
            .collect();
        let n = rows.len();
        Ok((
            rows,
            format!("{} · {n} lines", v["name"].as_str().unwrap_or("Routine")),
            None,
        ))
    }

    fn routine_log_preview(&self, rest: &str) -> Value {
        let (routine, event) = rest.split_once('|').unwrap_or(("0", rest));
        let want = event.parse::<i64>().unwrap_or(-1);
        match self.dcall(
            "routine",
            json!({"action": "log", "routine": routine.parse::<i64>().unwrap_or(0), "limit": 200}),
        ) {
            Ok(v) => v["events"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|e| e["event"] == want)
                .map_or_else(
                    || json!({"type": "markdown", "markdown": "This line is gone."}),
                    |e| crate::panel_routines::log_preview(e, &crate::panel_routines::when),
                ),
            Err(e) => json!({"type": "markdown", "markdown": format!("Can't read the log: {e}")}),
        }
    }

    /// A routine's rules or its history (3C), pushed with `{routine}`.
    fn routine_rules_rows(
        &self,
        params: &Value,
        text: &str,
        chip: &str,
    ) -> anyhow::Result<ViewOut> {
        let id = params["routine"].as_i64().unwrap_or(0);
        let v = self.dcall("routine", json!({"action": "versions", "routine": id}))?;
        let words = text.trim().to_lowercase();
        let rows: Vec<Value> = if chip == "history" {
            crate::panel_routines::version_rows(&v, &crate::panel_routines::when)
        } else {
            crate::panel_routines::rule_rows(&v)
        }
        .into_iter()
        .filter(|r| words.is_empty() || r.to_string().to_lowercase().contains(&words))
        .collect();
        let rules = v["rules"].as_array().map_or(0, Vec::len);
        let versions = v["versions"].as_array().map_or(0, Vec::len);
        Ok((
            rows,
            format!(
                "{} · {rules} rules · {versions} versions",
                v["name"].as_str().unwrap_or("Routine")
            ),
            Some(json!({"rules": rules, "history": versions})),
        ))
    }

    fn routine_rules_preview(&self, kind: &str, rest: &str) -> Value {
        let (routine, n) = rest.split_once('|').unwrap_or(("0", rest));
        match self.dcall(
            "routine",
            json!({"action": "versions", "routine": routine.parse::<i64>().unwrap_or(0)}),
        ) {
            Ok(v) if kind == "rr|" => crate::panel_routines::rule_preview(
                &v,
                n.parse().unwrap_or(1),
                &crate::panel_routines::when,
            ),
            Ok(v) => crate::panel_routines::version_preview(
                &v,
                n.parse().unwrap_or(0),
                &crate::panel_routines::when,
            ),
            Err(e) => json!({"type": "markdown", "markdown": format!("Can't read its rules: {e}")}),
        }
    }

    /// ↵ on a rule: her console, on that rule ("About my routine X, rule 3: ").
    fn routine_rule_action(self: &Arc<Self>, rest: &str, action: &str) {
        if action != "change" {
            return;
        }
        let (routine, n) = rest.split_once('|').unwrap_or(("0", rest));
        let r = self
            .dcall(
                "routine",
                json!({"action": "get", "routine": routine.parse::<i64>().unwrap_or(0)}),
            )
            .unwrap_or_default();
        let words = format!(
            "I want to change rule {n} of my routine {}.",
            r["name"].as_str().unwrap_or("")
        );
        self.routine_console(words);
    }

    /// Opens her console and types `words` to her, as the person would.
    fn routine_console(self: &Arc<Self>, words: String) {
        let _ = self.dcall("console_open", json!({}));
        let me = self.clone();
        std::thread::spawn(move || {
            if let Ok(mut c) = crate::client::Client::connect(&me.socket) {
                let _ = c.stream(
                    "assistant_turn",
                    json!({"text": words, "source": "typed", "mode": "text", "speak": false}),
                    Duration::from_secs(120),
                    &mut |ev| {
                        let s = ev["state"]["state"].as_str().unwrap_or("");
                        !(matches!(s, "done" | "asking" | "confirm" | "error")
                            && (ev["kind"] != "state" || ev.get("say").is_some()))
                    },
                );
            }
        });
        self.toast("In her console now");
    }

    /// A routine's action (A26.8): each is the daemon's `routine` op; pause and remove can be undone from the toast.
    fn routine_action(self: &Arc<Self>, id: &str, action: &str) {
        let Ok(id) = id.parse::<i64>() else {
            return;
        };
        match action {
            "answer" | "change" | "again" => {
                let r = self
                    .dcall("routine", json!({"action": "get", "routine": id}))
                    .unwrap_or_default();
                self.routine_console(crate::panel_routines::console_words(&r, action));
            }
            a @ ("pause" | "resume" | "run" | "check" | "rehearse" | "start" | "remove") => {
                match self.dcall("routine", json!({"action": a, "routine": id})) {
                    Ok(v) => {
                        let said = v["said"].as_str().unwrap_or("Done").to_string();
                        match a {
                            "pause" => self.toast_undo(&said, Undo::Routine(id, "resume")),
                            "remove" => self.toast_undo(&said, Undo::Routine(id, "restore")),
                            _ => self.toast(&said),
                        }
                    }
                    Err(e) => self.toast(&format!("Can't: {e}")),
                }
                self.refresh_views_of(&["routines", "routine_log"], None);
            }
            _ => {}
        }
    }

    /// The Work log: entries by day, newest first, with the day's total in the heading.
    fn worklog_view_rows(
        &self,
        text: &str,
        chip: &str,
        picked: Option<&str>,
    ) -> anyhow::Result<ViewOut> {
        let today = self.today();
        let key = |d: chrono::NaiveDate| d.format("%Y-%m-%d").to_string();
        // A day picked with the date accessory wins over the chip.
        let picked = picked.and_then(|d| chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").ok());
        let (from, to) = match (picked, chip) {
            (Some(d), _) => (d, d),
            (None, "yesterday") => (
                today - chrono::Duration::days(1),
                today - chrono::Duration::days(1),
            ),
            (None, "week") => (today - chrono::Duration::days(6), today),
            _ => (today, today),
        };
        let v = self.dcall(
            "time_day",
            json!({"day": key(from), "to": key(to), "text": text.trim()}),
        )?;
        let entries: Vec<Value> = v["entries"].as_array().cloned().unwrap_or_default();
        let total: i64 = entries
            .iter()
            .map(|e| e["seconds"].as_i64().unwrap_or(0))
            .sum();
        let rows = crate::panel_worklog::log_rows(&entries, &key(today));
        let n = entries.len();
        let mut status = format!("{n} entr{}", if n == 1 { "y" } else { "ies" });
        // Nothing logged isn't "0 s in all".
        if total > 0 {
            status = format!("{status} · {} in all", katniss_core::worklog::short(total));
        }
        if let Some(d) = picked {
            status = format!("{} · {status}", day_label(&key(d), &key(today)));
        }
        Ok((rows, status, None))
    }

    fn entry_preview(&self, id: &str, view: Option<u64>) -> Value {
        let want = id.parse::<i64>().unwrap_or(-1);
        let editing = view.is_some_and(|n| {
            self.views
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&n)
                .is_some_and(|v| v.timeform == Some(TimeForm::Entry(want)))
        });
        let today = self.today().format("%Y-%m-%d").to_string();
        match self.dcall("time_day", json!({"day": "2000-01-01", "to": today})) {
            Ok(v) => match v["entries"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|e| e["entry"] == want)
            {
                Some(e) if editing && e["running"] != true => crate::panel_worklog::entry_form(e),
                Some(e) => crate::panel_worklog::entry_preview(e, &today),
                None => json!({"type": "markdown", "markdown": "This entry is gone."}),
            },
            Err(e) => {
                json!({"type": "markdown", "markdown": format!("Can't read this entry: {e}")})
            }
        }
    }

    fn entry_action(self: &Arc<Self>, id: &str, action: &str, view: Option<u64>, form: &Value) {
        let Ok(entry) = id.parse::<i64>() else {
            return;
        };
        match action {
            "stop" => {
                match self.dcall("time_stop", json!({})) {
                    Ok(v) if v["entry"].is_object() => self.toast(&format!(
                        "{} logged. Press ↵ on it to say what you did",
                        katniss_core::worklog::short(v["entry"]["seconds"].as_i64().unwrap_or(0))
                    )),
                    Ok(_) => self.toast("Under 30 seconds: not kept"),
                    Err(e) => self.toast(&format!("Can't stop: {e}")),
                }
                self.refresh_todo_views(Some((None, None)));
            }
            "edit" => self.show_timeform(view, TimeForm::Entry(entry)),
            "entry-save" => {
                let mut p = json!({"entry": entry});
                for k in ["duration", "day", "note"] {
                    if let Some(v) = Self::form_value(form, k) {
                        if k != "duration" || !v.is_empty() {
                            p[k] = json!(v);
                        }
                    }
                }
                match self.dcall("time_update", p) {
                    Ok(_) => self.toast("Saved"),
                    Err(e) => {
                        self.toast(&format!("Can't save: {e}"));
                        return;
                    }
                }
                self.refresh_todo_views(Some((None, None)));
            }
            "delete" => {
                let was = self
                    .dcall("time_day", json!({"day": "2000-01-01", "to": self.today().format("%Y-%m-%d").to_string()}))
                    .ok()
                    .and_then(|v| {
                        v["entries"]
                            .as_array()
                            .and_then(|a| a.iter().find(|e| e["entry"] == entry).cloned())
                    });
                match self.dcall("time_delete", json!({"entry": entry})) {
                    Ok(_) => match was {
                        Some(e) => self.toast_undo(
                            "Entry deleted",
                            Undo::Time(
                                e["todo"].as_i64().unwrap_or(0),
                                e["seconds"].as_i64().unwrap_or(0),
                                e["day"].as_str().unwrap_or("").to_string(),
                                e["note"].as_str().unwrap_or("").to_string(),
                            ),
                        ),
                        None => self.toast("Entry deleted"),
                    },
                    Err(e) => self.toast(&format!("Can't delete: {e}")),
                }
                self.refresh_todo_views(Some((None, None)));
            }
            _ => {}
        }
    }

    fn todo_source_note(&self, t: &Value) -> Option<String> {
        if t["source_kind"].as_str()? == "meeting" {
            let mid = t["source_id"].as_str()?.split(':').next()?.to_string();
            return self
                .dcall("meeting_get", json!({"meeting": mid}))
                .ok()
                .and_then(|v| v["meeting"]["note"].as_str().map(str::to_string));
        }
        if t["source_kind"].as_str()? != "session" {
            return None;
        }
        let sid = t["source_id"].as_str()?.split('#').next()?.to_string();
        self.dcall("entity_get", json!({"kind": "session", "entity": sid}))
            .ok()
            .and_then(|v| v["note"].as_str().map(str::to_string))
    }

    fn form_value(form: &Value, k: &str) -> Option<String> {
        form[k].as_str().map(|s| s.trim().to_string())
    }

    /// The toast's Undo button (or Ctrl+Z): takes back the last change.
    fn toast_action(self: &Arc<Self>, action: &str, view: Option<u64>) {
        if action != "undo" {
            self.toast_open(action, view);
            return;
        }
        let Some(u) = self.undo.lock().unwrap_or_else(|e| e.into_inner()).take() else {
            return;
        };
        let r = match u {
            Undo::Status(id, was) => self.dcall("todo_status", json!({"todo": id, "status": was})),
            Undo::Due(id, was) => self.dcall("todo_update", json!({"todo": id, "due": was})),
            Undo::Added(id) => self.dcall("todo_status", json!({"todo": id, "status": "dropped"})),
            Undo::Time(todo, secs, day, note) => self.dcall(
                "time_add",
                json!({"todo": todo, "duration": secs, "day": day, "note": note}),
            ),
            Undo::Public(project, was) => {
                let r = self.dcall(
                    "social_project_public",
                    json!({"project": project, "on": was}),
                );
                self.refresh_views_of(&["settings"], None);
                r
            }
            Undo::Routine(id, inverse) => {
                let r = self.dcall("routine", json!({"action": inverse, "routine": id}));
                self.refresh_views_of(&["routines", "routine_log"], None);
                r
            }
            Undo::Post(post, previous) => {
                let r = self.dcall(
                    "post_edit",
                    json!({"post": post, "text": previous["text"], "visibility": previous["visibility"],
                           "media": previous["media"]}),
                );
                self.refresh_views_of(&["posts", "inbox"], None);
                r
            }
            Undo::Remembered(kind, text) => {
                let r = self.dcall("remember", json!({"kind": kind, "text": text}));
                self.refresh_views_of(&["settings"], None);
                r
            }
            Undo::LessonForgotten(id) => {
                let r = self.dcall("learn", json!({"action": "restore", "lesson": id}));
                self.refresh_views_of(&["settings"], None);
                r
            }
            Undo::LessonEdited(id, text) => {
                let r = self.dcall(
                    "learn",
                    json!({"action": "edit", "lesson": id, "text": text}),
                );
                self.refresh_views_of(&["settings"], None);
                r
            }
            Undo::LearningPaused(was_paused) => {
                let a = if was_paused { "resume" } else { "pause" };
                let r = self.dcall("learn", json!({"action": a, "scope": "all"}));
                self.refresh_views_of(&["settings"], None);
                r
            }
        };
        match r {
            Ok(_) => self.toast("Undone"),
            Err(e) => self.toast(&format!("Can't undo: {e}")),
        }
        self.refresh_todo_views(Some((None, None)));
    }

    fn todo_action(self: &Arc<Self>, row_id: &str, action: &str, view: Option<u64>, form: &Value) {
        if action.starts_with("jira-") && self.jira_action(row_id, action, view, form) {
            return;
        }
        let fail = |me: &Self, e: anyhow::Error| me.toast(&format!("Can't do that: {e}"));
        // The New row and `+ text` rows create todos.
        if row_id == "new" || row_id.starts_with("add|") {
            let params = if let Some(text) = row_id.strip_prefix("add|") {
                if action != "add" {
                    return;
                }
                json!({"text": text, "quick": true})
            } else if action == "save" {
                let Some(text) = Self::form_value(form, "text").filter(|t| !t.is_empty()) else {
                    self.toast("A todo needs some text");
                    return;
                };
                let mut p = json!({"text": text});
                for k in ["due", "owner", "project", "jira", "notes"] {
                    if let Some(v) = Self::form_value(form, k).filter(|v| !v.is_empty()) {
                        p[k] = json!(v);
                    }
                }
                p
            } else {
                self.toast("Fill the form on the right, then Ctrl+↵");
                return;
            };
            let typed = row_id.starts_with("add|");
            match self.dcall("todo_add", params) {
                Ok(v) if v["created"] == true => {
                    let id = v["todo"]["todo"].as_i64().unwrap_or(0);
                    self.toast_undo("Added to your todos", Undo::Added(id));
                    // The field is ready for the next one.
                    if typed {
                        self.clear_next
                            .store(true, std::sync::atomic::Ordering::SeqCst);
                    }
                }
                Ok(_) => self.toast("Already on your list"),
                Err(e) => fail(self, e),
            }
            self.refresh_todo_views(None);
            return;
        }
        let Some(id) = row_id
            .strip_prefix("t|")
            .and_then(|i| i.parse::<i64>().ok())
        else {
            return;
        };
        let prev = self
            .dcall("todo_get", json!({"todo": id}))
            .ok()
            .map(|v| v["todo"].clone());
        let status = |me: &Arc<Self>, status: &str, msg: &str| {
            match me.dcall("todo_status", json!({"todo": id, "status": status})) {
                Ok(_) => {
                    let was = prev
                        .as_ref()
                        .and_then(|t| t["status"].as_str())
                        .unwrap_or("open")
                        .to_string();
                    me.toast_undo(msg, Undo::Status(id, was));
                }
                Err(e) => fail(me, e),
            }
            me.refresh_todo_views(Some((None, None)));
        };
        let snooze = |me: &Arc<Self>, until: &str, msg: &str| {
            match me.dcall("todo_snooze", json!({"todo": id, "until": until})) {
                Ok(_) => {
                    let was = prev
                        .as_ref()
                        .and_then(|t| t["due"].as_str())
                        .unwrap_or("")
                        .to_string();
                    me.toast_undo(msg, Undo::Due(id, was));
                }
                Err(e) => fail(me, e),
            }
            me.refresh_todo_views(Some((None, None)));
        };
        match action {
            "done" => status(self, "done", "Marked done"),
            "reopen" => status(self, "open", "Back on your list"),
            "accept" => status(self, "open", "Added to your todos"),
            "waiting" => status(
                self,
                "waiting",
                "Marked as waiting. Edit it (Ctrl+E) to say on whom",
            ),
            "drop" => status(self, "dropped", "Dropped"),
            "snooze-tomorrow" => snooze(self, "tomorrow", "Snoozed to tomorrow"),
            "snooze-week" => snooze(self, "next week", "Snoozed to next week"),
            "edit" => self.refresh_todo_views(Some((view, Some(id)))),
            "timer" => {
                let timing = prev
                    .as_ref()
                    .is_some_and(|t| t["time"]["running_since"].is_i64());
                if timing {
                    // One step before it stops: what was done (the form can be sent empty).
                    self.show_timeform(view, TimeForm::Stop(id));
                } else {
                    match self.dcall("time_start", json!({"todo": id})) {
                        Ok(v) => {
                            let was = v["stopped"]["todo_text"].as_str();
                            self.toast(&match was {
                                Some(t) => {
                                    format!("Timer started. Stopped the one on “{}”", short(t))
                                }
                                None => "Timer started".to_string(),
                            });
                        }
                        Err(e) => fail(self, e),
                    }
                    self.refresh_todo_views(Some((None, None)));
                }
            }
            "log-time" => self.show_timeform(view, TimeForm::Log(id)),
            "stop-save" => {
                let mut p = json!({});
                if let Some(n) = Self::form_value(form, "note").filter(|n| !n.is_empty()) {
                    p["note"] = json!(n);
                }
                match self.dcall("time_stop", p) {
                    Ok(v) if v["entry"].is_object() => self.toast(&format!(
                        "{} logged",
                        katniss_core::worklog::short(v["entry"]["seconds"].as_i64().unwrap_or(0))
                    )),
                    Ok(_) => self.toast("Under 30 seconds: not kept"),
                    Err(e) => fail(self, e),
                }
                self.refresh_todo_views(Some((None, None)));
            }
            "log-save" => {
                let mut p = json!({"todo": id});
                for k in ["duration", "day", "note"] {
                    if let Some(v) = Self::form_value(form, k).filter(|v| !v.is_empty()) {
                        p[k] = json!(v);
                    }
                }
                match self.dcall("time_add", p) {
                    Ok(v) => self.toast(&format!(
                        "{} logged",
                        katniss_core::worklog::short(v["entry"]["seconds"].as_i64().unwrap_or(0))
                    )),
                    Err(e) => {
                        // The form stays open so the length can be fixed.
                        fail(self, e);
                        return;
                    }
                }
                self.refresh_todo_views(Some((None, None)));
            }
            "save" => {
                let mut p = json!({"todo": id});
                for k in ["text", "due", "owner", "jira", "notes", "project"] {
                    if let Some(v) = Self::form_value(form, k) {
                        // An empty project or due clears it; an empty text is refused by the daemon.
                        p[k] = if k == "project" && v.is_empty() {
                            Value::Null
                        } else {
                            json!(v)
                        };
                    }
                }
                match self.dcall("todo_update", p) {
                    Ok(_) => self.toast("Saved"),
                    Err(e) => fail(self, e),
                }
                self.refresh_todo_views(Some((None, None)));
            }
            "copy" => {
                if let Ok(v) = self.dcall("todo_get", json!({"todo": id})) {
                    if !self.copy(v["todo"]["text"].as_str().unwrap_or("")) {
                        self.toast("Can't copy: wl-copy isn't available");
                    }
                }
            }
            "open-source" => {
                let note = self
                    .dcall("todo_get", json!({"todo": id}))
                    .ok()
                    .and_then(|v| self.todo_source_note(&v["todo"]));
                match note {
                    Some(n) => self.open_note(&n),
                    None => self.toast("This todo's source has no note to open"),
                }
            }
            _ => {}
        }
    }
}

/// The Island badge ("Katniss · 3") while the Inbox holds questions that need a decision. Warnings don't
/// count. It is re-posted every minute with a short life, so it disappears if this process does.
pub fn badge(inbox_items: &[Value]) -> Option<Value> {
    let n = inbox_items
        .iter()
        .filter(|i| matches!(i["kind"].as_str(), Some("feature_guess" | "vault_edit")))
        .count();
    (n > 0).then(|| {
        json!({
            "id": "katniss-inbox", "icon": "inbox", "title": format!("Katniss · {n}"),
            "subtitle": if n == 1 { "1 question needs you".to_string() } else { format!("{n} questions need you") },
            "ttl": 180,
            "actions": [{"id": "open", "label": "Open", "opens": {"ext": EXT_ID, "view_id": "inbox"}}]
        })
    })
}

impl Ext {
    /// A button on one of the Island notices this owns.
    fn on_island_action(self: &Arc<Self>, body: &Value) {
        let (activity, action) = (
            body["activity_id"].as_str().unwrap_or(""),
            body["action"].as_str().unwrap_or(""),
        );
        let dismiss = |id: &str| {
            let _ = self
                .panel
                .send("island_dismiss", json!({"activity_id": id}));
        };
        match (activity, action) {
            ("katniss-recording", "stop") => {
                if let Err(e) = self.dcall("meeting_stop", json!({})) {
                    self.toast(&format!("Can't stop: {e}"));
                }
            }
            ("katniss-recording", "mark") => match self.dcall("meeting_mark", json!({})) {
                Ok(_) => self.toast("Moment marked"),
                Err(e) => self.toast(&format!("Can't mark: {e}")),
            },
            // One question before anything is thrown away.
            ("katniss-recording", "discard") => {
                self.island_post(
                    json!({"id": "katniss-discard", "icon": "trash-2", "priority": 95, "alert": true,
                        "title": "Discard this recording?", "subtitle": "The audio is deleted and nothing is kept", "needs_you": true,
                        "actions": [{"id": "discard-yes", "label": "Discard", "danger": true}, {"id": "keep", "label": "Keep"}]}),
                );
            }
            ("katniss-discard", "discard-yes") => {
                dismiss("katniss-discard");
                if let Err(e) = self.dcall("meeting_stop", json!({"discard": true})) {
                    self.toast(&format!("Can't discard: {e}"));
                }
            }
            ("katniss-discard", "keep") => dismiss("katniss-discard"),
            // "Later" on the review notice: the Island drops it (the panel does, for any dismiss) and it isn't posted
            // again for this meeting.
            ("katniss-review", "dismiss") => {
                if let Some(id) = self
                    .review_shown
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .take()
                {
                    let mut later = self.review_later.lock().unwrap_or_else(|e| e.into_inner());
                    later.insert(id);
                    save_review_later(&self.review_later_file, &later);
                }
                dismiss("katniss-review");
            }
            ("katniss-timer", "stop") => {
                match self.dcall("time_stop", json!({})) {
                    Ok(v) if v["entry"].is_object() => {
                        self.island_post(crate::panel_worklog::logged_notice(&v["entry"], None));
                    }
                    Ok(_) => self.toast("Under 30 seconds: not kept"),
                    Err(e) => self.toast(&format!("Can't stop the timer: {e}")),
                }
                let _ = self
                    .panel
                    .send("island_dismiss", json!({"activity_id": "katniss-timer"}));
                self.refresh_todo_views(Some((None, None)));
            }
            (a, "open") if a.starts_with("katniss-post-") => {
                self.post_island_action(a);
            }
            ("katniss-undo", "undo") => {
                dismiss("katniss-undo");
                if let Err(e) = self.dcall("meeting_resume", json!({})) {
                    self.toast(&format!("Can't carry on: {e}"));
                }
            }
            _ => {}
        }
    }

    /// The Island's "Meeting notes ready to review" with a button that opens the review; it bounces once.
    fn review_notice(&self) {
        let items = self
            .dcall("meeting_list", json!({"limit": 20}))
            .ok()
            .and_then(|v| v["items"].as_array().cloned())
            .unwrap_or_default();
        let later = self
            .review_later
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        match crate::panel_meetings::review_notice_unless_later(&items, &later, now_secs()) {
            Some(mut a) => {
                let key = a["actions"][0]["opens"]["params"]["review"]
                    .as_str()
                    .unwrap_or("")
                    .to_string();
                *self.review_shown.lock().unwrap_or_else(|e| e.into_inner()) = Some(key.clone());
                if self
                    .alerted
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(key)
                {
                    a["alert"] = json!(true);
                }
                self.island_post(a);
            }
            None => {
                *self.review_shown.lock().unwrap_or_else(|e| e.into_inner()) = None;
                let _ = self
                    .panel
                    .send("island_dismiss", json!({"activity_id": "katniss-review"}));
            }
        }
    }

    fn island_tick(&self) {
        self.posts_island();
        let items = self
            .dcall("inbox_list", json!({"state": "open"}))
            .ok()
            .and_then(|v| v["items"].as_array().cloned())
            .unwrap_or_default();
        match badge(&items) {
            Some(a) => self.island_post(a),
            None => {
                let _ = self
                    .panel
                    .send("island_dismiss", json!({"activity_id": "katniss-inbox"}));
            }
        }
        // Once a day at 16:00 or later: what is due today and still open (PLAN A7.1).
        use chrono::Timelike;
        let local = chrono::Utc::now().with_timezone(&self.clock.tz);
        let day = self.clock.day_key(now_secs());
        let mut reminded = self.reminded.lock().unwrap_or_else(|e| e.into_inner());
        if local.hour() >= 16 && reminded.as_deref() != Some(day.as_str()) {
            let due: usize = self
                .dcall("todo_list", json!({"status": "open"}))
                .ok()
                .and_then(|v| v["todos"].as_array().cloned())
                .map_or(0, |t| {
                    t.iter()
                        .filter(|t| t["due"].as_str() == Some(day.as_str()))
                        .count()
                });
            if let Some(a) = todo_reminder(due) {
                self.island_post(a);
            }
            *reminded = Some(day);
        }
    }
}

/// The icon an Island activity had before Lucide names (protocol v4): the review notice's pencil, else the timer.
pub fn legacy_island_icon(lucide: &str) -> &'static str {
    if lucide == "file-check" {
        "\u{270e}"
    } else {
        "timer"
    }
}

/// The Island's side of recording (PLAN A6.2): while recording "● 12:41 Weekly sync" with Stop / Mark moment /
/// Discard; after a stop for silence an Undo; a notice for what happened ("Recording stopped when the laptop
/// slept"); and, when a call looks to be on and nothing records, a hint. Returns `(id, activity or None)` for
/// each of the ids this owns, so the ones that no longer apply are dismissed.
pub fn meeting_activities(live: &Value, now: i64) -> Vec<(&'static str, Option<Value>)> {
    let recording = live["recording"].as_object().map(|r| {
        let secs = (now - r["started_at"].as_i64().unwrap_or(now)).max(0);
        let clock = if secs >= 3600 {
            format!("{}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60)
        } else {
            format!("{:02}:{:02}", secs / 60, secs % 60)
        };
        let how = if r["paused"] == json!(true) {
            "paused while the laptop sleeps".to_string()
        } else if live["auto_started"] == json!(true) {
            "started because a call began".to_string()
        } else {
            "recording".to_string()
        };
        json!({
            "id": "katniss-recording", "icon": "circle-dot", "priority": 85,
            "title": format!("● {clock} {}", r["name"].as_str().unwrap_or("Call")),
            "subtitle": how,
            "actions": [{"id": "stop", "label": "Stop"}, {"id": "mark", "label": "Mark moment"},
                        {"id": "discard", "label": "Discard", "danger": true}],
            "ttl": 15
        })
    });
    let hint = (live["announced"] == json!(true) && recording.is_none()).then(|| {
        json!({"id": "katniss-recording", "icon": "mic", "title": "A call looks to be on",
               "subtitle": "Katniss isn't recording · start it from the bar", "ttl": 15, "actions": []})
    });
    let undo = (live["undo"].is_object() && recording.is_none()).then(|| {
        json!({"id": "katniss-undo", "icon": "undo-2", "priority": 84, "title": "Stopped: silence",
               "subtitle": "Carry on in the same meeting?", "ttl": 15,
               "actions": [{"id": "undo", "label": "Undo"}]})
    });
    let notice = live["notice"]["text"]
        .as_str()
        .filter(|_| recording.is_none() && live["undo"].is_null() && now - live["notice"]["at"].as_i64().unwrap_or(0) < 60)
        .map(|t| json!({"id": "katniss-notice", "icon": "info", "title": t, "ttl": 15, "actions": []}));
    vec![
        ("katniss-recording", recording.or(hint)),
        ("katniss-undo", undo),
        ("katniss-notice", notice),
    ]
}

/// The 16:00 Island reminder for todos due today that are still open; none when there are none.
pub fn todo_reminder(due_today: usize) -> Option<Value> {
    (due_today > 0).then(|| {
        json!({
            "id": "katniss-todos", "icon": "circle-check",
            "title": if due_today == 1 { "1 todo due today".to_string() } else { format!("{due_today} todos due today") },
            "subtitle": "Still open after 16:00", "ttl": 900,
            "actions": [{"id": "open", "label": "Open", "opens": {"ext": EXT_ID, "view_id": "todos"}}]
        })
    })
}

/// Connects to Katniss, registers, and serves events until Katniss goes away.
pub fn run(paths: &Paths) -> anyhow::Result<()> {
    let socket = paths.socket();
    let config = katniss_core::settings::load(paths)?;
    let vault = paths.expand(&config.vault.path).display().to_string();
    let path = katniss_panel_link::socket_path();
    let mut link = Link::connect(&path, Duration::from_secs(5)).map_err(|e| {
        anyhow::anyhow!(
            "{e}. the panel starts this on its own once it is set up (`katniss setup panel`)"
        )
    })?;
    // Protocol v5's views, pushes and stream parts only for a Katniss that says it draws them.
    let v5 = link.has_capability("ext-ui-3");
    // The Phase 17 completion shapes (timeline, metrics, view state, the date accessory, suggestions) likewise.
    let ui4 = v5 && link.has_capability("ext-ui-4");
    link.call("ext_register", registration_for(v5, ui4))
        .map_err(|e| anyhow::anyhow!("the panel refused the work views: {e}"))?;
    let (mut reader, writer): (Reader, Writer) = link.split();
    // Buttons pressed on the Island arrive as `island_action` events once subscribed.
    let _ = writer.send("subscribe", json!({"topics": ["island"]}));
    let review_later_file = paths.data_dir.join("review-later.json");
    let ext = Arc::new(Ext {
        panel: writer,
        v5,
        ui4,
        loading: Arc::new(Mutex::new(HashMap::new())),
        socket,
        daemon: Mutex::new(None),
        views: Mutex::new(HashMap::new()),
        asks: Mutex::new(HashMap::new()),
        chain: Mutex::new(Vec::new()),
        vault: Mutex::new(vault),
        gen: std::sync::atomic::AtomicU64::new(1),
        reminded: Mutex::new(None),
        alerted: Mutex::new(Default::default()),
        review_later: Mutex::new(load_review_later(&review_later_file)),
        review_later_file,
        review_shown: Mutex::new(None),
        undo: Mutex::new(None),
        clear_next: std::sync::atomic::AtomicBool::new(false),
        clock: katniss_core::day::DayClock::new(
            config.timezone().map_err(anyhow::Error::msg)?,
            config.day_starts_at(),
        ),
    });
    if v5 {
        // Her conversations redraw as she works (A17.5).
        assistant::follow(ext.clone());
    }
    {
        let ext = ext.clone();
        std::thread::spawn(move || loop {
            ext.island_tick();
            std::thread::sleep(Duration::from_secs(60));
        });
    }
    {
        let ext = ext.clone();
        std::thread::spawn(move || loop {
            ext.review_notice();
            let live = ext.dcall("meeting_live", json!({})).unwrap_or(Value::Null);
            for (id, a) in meeting_activities(&live, now_secs()) {
                match a {
                    Some(a) => ext.island_post(a),
                    None => {
                        let _ = ext.panel.send("island_dismiss", json!({"activity_id": id}));
                    }
                }
            }
            // The timer: counts up on the Island while it runs; a stop nobody clicked is told once.
            let t = ext.dcall("time_running", json!({})).unwrap_or(Value::Null);
            match crate::panel_worklog::timer_activity(&t["entry"], now_secs()) {
                Some(a) => ext.island_post(a),
                None => {
                    let _ = ext
                        .panel
                        .send("island_dismiss", json!({"activity_id": "katniss-timer"}));
                }
            }
            if t["notice"].is_object() {
                let n = &t["notice"];
                let entry = json!({"entry": n["entry"], "seconds": n["seconds"], "todo_text": n["todo_text"]});
                let a = crate::panel_worklog::logged_notice(&entry, n["text"].as_str());
                ext.island_post(a);
                ext.refresh_todo_views(Some((None, None)));
            }
            std::thread::sleep(Duration::from_secs(3));
        });
    }
    loop {
        match reader.recv() {
            Ok(Msg::Event { name, body }) => ext.handle(&name, &body),
            Ok(Msg::Reply { .. }) => {}
            // No event in a while is normal; the stream's read timeout only bounds each wait.
            Err(katniss_panel_link::Error::Timeout) => {}
            Err(e) => return Err(anyhow::anyhow!("lost Katniss: {e}")),
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_meeting_put_off_with_later_stays_put_off_after_a_restart() {
        let dir = std::env::temp_dir().join(format!("katniss-later-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("review-later.json");
        assert!(
            load_review_later(&file).is_empty(),
            "no file: nothing put off"
        );
        let mut later = std::collections::HashSet::new();
        later.insert("20261201-1010".to_string());
        save_review_later(&file, &later);
        let after_restart = load_review_later(&file);
        assert!(after_restart.contains("20261201-1010"));
        // What the Island would post next: nothing, because the meeting was put off.
        let items = [
            json!({"id": "20261201-1010", "state": "done", "reviewed": false, "started_at": 1000, "minutes": 5,
                            "title": "Standup", "pending_tasks": 1}),
        ];
        assert!(
            crate::panel_meetings::review_notice_unless_later(&items, &after_restart, 2000)
                .is_none()
        );
        // A damaged file doesn't stop the panel: it is an empty list.
        std::fs::write(&file, "{ not json").unwrap();
        assert!(load_review_later(&file).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    use super::*;

    #[test]
    fn days_read_like_a_person_says_them() {
        assert_eq!(day_label("2026-11-23", "2026-11-23"), "Today");
        assert_eq!(day_label("2026-11-22", "2026-11-23"), "Yesterday");
        assert_eq!(day_label("2026-11-17", "2026-11-23"), "Tue 17 Nov");
        assert_eq!(day_label("junk", "2026-11-23"), "junk");
    }

    #[test]
    fn a_day_on_a_row_follows_the_date_rules_and_is_never_iso() {
        let t = "2026-11-25";
        for (day, want) in [
            ("2026-11-25", "Today"),
            ("2026-11-24", "Yesterday"),
            ("2026-11-26", "Tomorrow"),
            ("2026-11-20", "Fri"),
            ("2026-11-30", "Mon"),
            ("2026-11-18", "18 Nov"),
            ("2026-12-02", "2 Dec"),
            ("2025-11-27", "27 Nov 2025"),
            ("2027-01-04", "4 Jan 2027"),
        ] {
            assert_eq!(short_day(day, t), want, "{day}");
        }
    }

    #[test]
    fn markdown_from_elsewhere_loses_its_indents_and_spacing_hacks_but_keeps_lists_and_code() {
        let md = "  Wed 25 Nov 12:12 · 8 min\n\n\u{a0}\n\n\n- a\n  - nested\n   continued\n\n```\n  kept as is\n```\n";
        assert_eq!(
            tidy_markdown(md),
            "Wed 25 Nov 12:12 · 8 min\n\n- a\n  - nested\ncontinued\n\n```\n  kept as is\n```"
        );
        assert!(is_list_item("12. x") && is_list_item("* x") && !is_list_item("12 x"));
    }

    #[test]
    fn obsidian_links_use_the_vault_folder_name_and_encode_the_path() {
        assert_eq!(
            obsidian_url("/home/u/Documents/Obsidian Vault", "Katniss/Sessions/2026/11/a b · c.md"),
            "obsidian://open?vault=Obsidian%20Vault&file=Katniss%2FSessions%2F2026%2F11%2Fa%20b%20%C2%B7%20c"
        );
    }

    #[test]
    fn an_entity_row_offers_only_what_it_can_do() {
        let session = json!({"kind": "session", "id": "claude:a", "title": "Fix retries", "project": "ledger",
                             "day": "2026-11-22", "note": "Katniss/Sessions/x.md", "status": "claude"});
        let r = entity_row("m", &session, "2026-11-23", true);
        assert_eq!(r["id"], "m|session|claude:a");
        assert_eq!(r["group"], "Yesterday");
        // Memory: the project inline; the kind and status find it but aren't drawn.
        assert_eq!(r["subtitle"], "ledger");
        assert_eq!(r["accessories"], json!([]));
        assert_eq!(r["keywords"], json!(["Session"]));
        // A search hit: "Session · ledger" inline and its day as the one tag, never ISO.
        let hit = entity_row(HIT, &session, "2026-11-25", false);
        assert_eq!(hit["subtitle"], "Session · ledger");
        assert_eq!(
            hit["accessories"],
            json!([{"text": "Sun", "tone": "muted"}])
        );
        assert!(hit.get("group").is_none());
        // A status tag only when it says something.
        let tag = |status: &str| {
            entity_row("m", &json!({"kind": "pr", "id": "1", "title": "t", "day": "2026-11-22", "status": status}), "2026-11-23", true)["accessories"].clone()
        };
        assert_eq!(tag("merged"), json!([{"text": "Merged", "tone": "ok"}]));
        assert_eq!(tag("open"), json!([{"text": "Open", "tone": "blue"}]));
        assert_eq!(tag("closed"), json!([]));
        assert_eq!(r["actions"][0]["id"], "open");
        assert_eq!(r["actions"][0]["keys"], "enter");
        // Every row has ↵: a commit opens on GitHub (or copies its hash), anything without a note copies its title.
        let commit = json!({"kind": "commit", "id": "abc", "title": "fix", "day": "2026-11-22"});
        let a = entity_row(HIT, &commit, "2026-11-23", false)["actions"].clone();
        assert_eq!(
            (a[0]["id"].clone(), a[0]["keys"].clone()),
            (json!("open-commit"), json!("enter"))
        );
        assert_eq!(a[1]["id"], "copy-hash");
        let todo = json!({"kind": "todo", "id": "4", "title": "Send it", "day": "2026-11-22"});
        let a = entity_row(HIT, &todo, "2026-11-23", false)["actions"].clone();
        assert_eq!(
            (a[0]["id"].clone(), a[0]["label"].clone()),
            (json!("copy-title"), json!("Copy the todo"))
        );
        let pr = json!({"kind": "pr", "id": "h/o/r#1", "title": "PR", "day": "2026-11-22"});
        let a = entity_row(HIT, &pr, "2026-11-23", false)["actions"].clone();
        assert_eq!(a[0]["id"], "open-pr");
        assert_eq!(a[0]["keys"], "enter");
        assert_eq!(parse_entity_row("m|pr|h/o/r#1"), Some(("pr", "h/o/r#1")));
    }

    #[test]
    fn with_protocol_v5_enter_reads_an_item_in_full_and_a_hit_of_code_opens_github() {
        let session = json!({"kind": "session", "id": "claude:a", "title": "Fix retries", "day": "2026-11-22",
                             "note": "Katniss/Sessions/x.md"});
        let r = entity_row_v5("m", &session, "2026-11-23", true);
        assert_eq!(
            r["actions"][0],
            json!({"id": "read", "label": "Read it", "keys": "enter",
                   "push": {"view_id": "item", "params": {"kind": "session", "id": "claude:a"}}})
        );
        let keys = |r: &Value| -> Vec<(String, String)> {
            r["actions"]
                .as_array()
                .unwrap()
                .iter()
                .map(|a| {
                    (
                        a["id"].as_str().unwrap().to_string(),
                        a["keys"].as_str().unwrap_or("").to_string(),
                    )
                })
                .collect()
        };
        assert_eq!(
            keys(&r),
            [
                ("read", "enter"),
                ("open", "ctrl+enter"),
                ("copy-link", "ctrl+shift+c")
            ]
            .map(|(a, k)| (a.to_string(), k.to_string()))
        );
        let meeting = json!({"kind": "meeting", "id": "m1", "title": "Sync", "day": "2026-11-22"});
        assert_eq!(
            entity_row_v5("m", &meeting, "2026-11-23", true)["actions"][0]["push"],
            json!({"view_id": "meeting", "params": {"id": "m1"}})
        );
        let commit = json!({"kind": "commit", "id": "abc", "title": "fix", "day": "2026-11-22"});
        assert_eq!(
            keys(&entity_row_v5(HIT, &commit, "2026-11-23", false)),
            [("open-commit", "enter"), ("copy-hash", "ctrl+shift+c")]
                .map(|(a, k)| (a.to_string(), k.to_string()))
        );
        let todo = json!({"kind": "todo", "id": "4", "title": "Send it", "day": "2026-11-22"});
        let t = entity_row_v5(HIT, &todo, "2026-11-23", false);
        assert_eq!(
            t["actions"][0]["push"],
            json!({"view_id": "item", "params": {"kind": "todo", "id": "4"}})
        );
        assert_eq!(t["actions"].as_array().unwrap().len(), 1);
        // The Ask row and earlier questions push the answer view.
        assert_eq!(
            ask_row_v5("why?")["actions"][0]["push"],
            json!({"view_id": "answer", "params": {"question": "why?"}})
        );
        let h = history_row_v5(
            &json!({"ask": 7, "question": "q", "day": "2026-11-22", "citations": []}),
            "2026-11-23",
        );
        assert_eq!(
            h["actions"][0]["push"],
            json!({"view_id": "answer", "params": {"history": 7}})
        );
    }

    #[test]
    fn an_entity_preview_has_its_facts_and_never_an_error_code() {
        let v = json!({"kind": "feature", "id": "592", "markdown": "# Mandates\n\nRetry flow.",
                       "title": "Mandates", "properties": [{"label": "Project", "value": "ledger"}]});
        let p = entity_preview_of(&v);
        assert_eq!(p["title"], "Mandates");
        assert_eq!(p["markdown"], "Retry flow.", "the heading isn't repeated");
        assert_eq!(p["properties"][0]["value"], "ledger");
        // An older daemon's answer (markdown only) still previews.
        assert_eq!(
            entity_preview_of(&json!({"markdown": "x"})),
            json!({"type": "markdown", "markdown": "x"})
        );
        let gone = entity_error_preview("feature", "nothing is stored for feature 592 (not_found)");
        let md = gone["markdown"].as_str().unwrap();
        assert!(!md.contains("not_found") && !md.contains("592"), "{md}");
        assert!(md.contains("this feature"), "{md}");
        let other = entity_error_preview("pr", "the database is locked (internal)");
        assert_eq!(
            other["markdown"],
            "Can't show this pull request: the database is locked."
        );
    }

    #[test]
    fn a_search_hit_is_an_entity_row_and_never_a_settings_row() {
        let f = json!({"kind": "feature", "id": "592", "title": "Mandates", "day": "2026-11-22"});
        let hit = entity_row(HIT, &f, "2026-11-23", false);
        let id = hit["id"].as_str().unwrap();
        assert_eq!(id, "hit|feature|592");
        assert!(
            !id.starts_with("s|"),
            "`s|` is a setting's row: a hit there previewed as \"This setting is gone\""
        );
        assert_eq!(parse_entity_row(id), Some(("feature", "592")));
        assert_eq!(
            parse_entity_row("src|session|claude:a"),
            Some(("session", "claude:a"))
        );
        // Rows of other views are not entities, even with two bars in them.
        for other in [
            "s|llm.primary",
            "ms|m1|0",
            "ip|slack|channel|C1",
            "mc|r|g1",
            "t|4",
            "w|3",
        ] {
            assert_eq!(parse_entity_row(other), None, "{other}");
        }
    }

    #[test]
    fn an_inbox_row_makes_its_first_action_the_enter_key_and_closed_items_have_none() {
        let it = json!({"id": 4, "kind": "feature_guess", "title": "Is this part of “X”?", "state": "open",
                        "actions": ["yes", "new_feature", "skip"]});
        let r = inbox_row(&it);
        assert_eq!(r["id"], "i|4");
        assert_eq!(
            r["actions"][0],
            json!({"id": "yes", "label": "Yes, file it there", "keys": "enter"})
        );
        assert_eq!(r["actions"][1]["keys"], "ctrl+2");
        assert_eq!(r["actions"][2]["keys"], "ctrl+3");
        assert_eq!(
            r["accessories"],
            json!([{"text": "Question", "tone": "blue"}])
        );
        let done = json!({"id": 4, "kind": "feature_guess", "title": "t", "state": "done", "actions": ["yes"]});
        assert_eq!(inbox_row(&done)["actions"], json!([]));
        assert_eq!(
            inbox_row(&done)["accessories"],
            json!([{"text": "Resolved", "tone": "muted"}])
        );
    }

    #[test]
    fn an_inbox_item_is_a_sentence_and_a_quote_never_a_raw_code_block() {
        let (props, md) = inbox_detail("job_dead", "  summarize claude:a: exit 1\n    at step 2");
        assert_eq!(props[0]["value"], "A background job keeps failing");
        assert!(!md.contains("```"), "{md}");
        assert!(
            md.ends_with("\n\n> summarize claude:a: exit 1\n> at step 2"),
            "{md}"
        );
        assert!(md.starts_with("Katniss tried this job"), "{md}");
        let (props, md) = inbox_detail("vault_conflict", "/v/Katniss/x (conflict).md");
        assert_eq!(props[1]["label"], "Copy");
        assert!(!md.contains('>'), "the path is a property: {md}");
        let (_, md) = inbox_detail("collector_format", "");
        assert!(!md.contains('\n'), "{md}");
    }

    #[test]
    fn answers_end_with_their_sources_and_say_when_it_was_keyword_only() {
        let c =
            vec![json!({"n": 1, "title": "Mandates", "project": "ledger", "day": "2026-11-12"})];
        let f = sources_footer(&c, "keyword");
        assert!(f.contains("[1] Mandates · ledger · 2026-11-12"));
        assert!(f.contains("keyword search only"));
        assert_eq!(sources_footer(&[], "hybrid"), "");
    }

    #[test]
    fn a_streaming_answer_stays_markdown_and_only_holds_back_a_half_mark() {
        // Katniss renders the text so far itself: the marks and the [n] citations stay.
        assert_eq!(
            clean_stream("**12 Nov** built it [1]\n- **13 Nov** fixed"),
            "**12 Nov** built it [1]\n- **13 Nov** fixed"
        );
        assert_eq!(clean_stream("Built it *"), "Built it ");
        assert_eq!(clean_stream("Built `x"), "Built `x");
        assert_eq!(superscript(407), "⁴⁰⁷");
    }

    #[test]
    fn the_answer_is_clean_markdown_with_its_citations_and_sources_and_no_filler_lines() {
        let cites = vec![
            json!({"n": 1, "kind": "session", "title": "Mandates", "project": "ledger", "day": "2026-11-24"}),
            json!({"n": 2, "kind": "pr", "title": "Fix retry", "day": "2025-10-02"}),
        ];
        let m = answer_markdown(
            "You built it on **12 Nov** [1].\n\n\u{a0}\n\n**13 Nov** Fixed it [2][1].\n",
            &cites,
            "2026-11-25",
        );
        assert_eq!(
            m,
            "You built it on **12 Nov** [1].\n\n**13 Nov** Fixed it [2][1].\n\n## Sources\n\n\
             - [1] Mandates · Session · ledger · Yesterday\n- [2] Fix retry · PR · 2 Oct 2025"
        );
        assert!(!m.contains('\u{a0}') && !m.contains('¹'), "{m}");
        // Stored citations that are only numbers (an older answer) add no Sources section.
        assert_eq!(
            answer_markdown("A [1].", &[json!(1)], "2026-11-25"),
            "A [1]."
        );
    }

    #[test]
    fn the_ask_row_changes_its_first_action_with_what_has_happened() {
        let fresh = ask_row("q", AskProgress::default(), "Ask");
        assert_eq!(fresh["actions"][0]["id"], "ask");
        assert_eq!(fresh["actions"][0]["keys"], "enter");
        let running = ask_row(
            "q",
            AskProgress {
                running: true,
                ..AskProgress::default()
            },
            "Answer",
        );
        assert_eq!(running["subtitle"], "Answering…");
        assert_eq!(running["actions"], json!([]));
        let done = ask_row(
            "q",
            AskProgress {
                answered: true,
                sources: 3,
                has_note: true,
                running: false,
            },
            "Answer",
        );
        assert_eq!(done["subtitle"], "Answered · 3 sources");
        assert_eq!(done["actions"][0]["id"], "open-source");
        assert_eq!(done["actions"][0]["keys"], "enter");
        let no_note = ask_row(
            "q",
            AskProgress {
                answered: true,
                sources: 1,
                has_note: false,
                running: false,
            },
            "Answer",
        );
        assert_eq!(no_note["actions"][0]["id"], "again");
    }

    #[test]
    fn sources_and_earlier_questions_are_rows_in_their_own_groups() {
        let c = json!({"n": 2, "kind": "session", "id": "claude:a", "title": "Mandates", "project": "ledger",
                       "day": "2026-11-12", "note": "Katniss/x.md"});
        let r = source_row(&c, "2026-11-25");
        assert_eq!(
            (r["title"].as_str().unwrap(), r["group"].as_str().unwrap()),
            ("² Mandates", "Sources")
        );
        assert_eq!(r["id"], "src|session|claude:a");
        assert_eq!(r["subtitle"], "Session · ledger");
        assert_eq!(
            r["accessories"],
            json!([{"text": "12 Nov", "tone": "muted"}])
        );
        let h = history_row(
            &json!({"ask": 7, "question": "when?", "day": "2026-11-22", "citations": [1, 2]}),
            "2026-11-23",
        );
        assert_eq!(h["id"], "h|7");
        assert_eq!(h["subtitle"], "2 sources");
        assert_eq!(
            history_row(
                &json!({"ask": 8, "question": "q", "day": "2026-11-23", "citations": [1]}),
                "2026-11-23"
            )["subtitle"],
            "1 source"
        );
        assert_eq!(h["accessories"][0]["text"], "Yesterday");
        assert_eq!(h["group"], "Earlier");
    }

    #[test]
    fn a_decision_preview_keeps_whole_paragraphs_and_cuts_a_long_one_at_a_word() {
        assert_eq!(
            first_paragraphs("one\n\ntwo\n\nthree", 100),
            "one\n\ntwo\n\nthree"
        );
        assert_eq!(first_paragraphs("aaa bbb\n\nccc ddd", 8), "aaa bbb\n\n…");
        let cut = first_paragraphs(&"word ".repeat(50), 20);
        assert!(cut.ends_with("word…") && cut.chars().count() < 25, "{cut}");
    }

    #[test]
    fn an_inbox_row_is_named_by_its_session_and_the_feature_without_its_slug() {
        let it = json!({"id": 1, "kind": "feature_guess", "state": "open", "actions": ["yes"],
                        "session_title": "Fix service fee on resubmit",
                        "title": "Is this part of “ad-1854 Publishing order fulfilment”?", "body": "claude:s1"});
        let r = inbox_row(&it);
        assert_eq!(r["title"], "Fix service fee on resubmit");
        assert_eq!(r["subtitle"], "Part of “Publishing order fulfilment”?");
    }

    #[test]
    fn the_badge_counts_questions_not_warnings_and_is_absent_when_there_are_none() {
        let items = vec![
            json!({"kind": "feature_guess"}),
            json!({"kind": "vault_edit"}),
            json!({"kind": "job_dead"}),
            json!({"kind": "collector_format"}),
        ];
        let b = badge(&items).unwrap();
        assert_eq!(b["title"], "Katniss · 2");
        assert_eq!(b["subtitle"], "2 questions need you");
        assert!(badge(&items[2..]).is_none());
        assert_eq!(
            badge(&items[..1]).unwrap()["subtitle"],
            "1 question needs you"
        );
        // Its button opens the Inbox view.
        assert_eq!(
            b["actions"],
            json!([{"id": "open", "label": "Open", "opens": {"ext": "katniss", "view_id": "inbox"}}])
        );
    }

    /// Every Island activity Katniss posts, as the pure functions make them.
    fn island_activities() -> Vec<Value> {
        let mut out = Vec::new();
        for live in [
            json!({"recording": {"name": "x", "started_at": 1, "paused": false}}),
            json!({"recording": null, "announced": true}),
            json!({"recording": null, "undo": {"meeting": "m"}}),
            json!({"recording": null, "undo": null, "notice": {"text": "Stopped", "at": 1000}}),
        ] {
            out.extend(
                meeting_activities(&live, 1000)
                    .into_iter()
                    .filter_map(|(_, a)| a),
            );
        }
        out.extend(badge(&[json!({"kind": "feature_guess"})]));
        out.extend(todo_reminder(2));
        let m = json!({"id": "m", "title": "Sync", "state": "done", "reviewed": false, "started_at": 990, "minutes": 1});
        out.extend(crate::panel_meetings::review_notice(&[m], 1000));
        out.extend(crate::panel_worklog::timer_activity(
            &json!({"started_at": 10, "todo_text": "t"}),
            100,
        ));
        out.push(crate::panel_worklog::logged_notice(
            &json!({"entry": 1, "seconds": 600, "todo_text": "t"}),
            None,
        ));
        out
    }

    #[test]
    fn every_island_activity_has_its_own_lucide_icon_and_an_older_panel_keeps_the_old_one() {
        let icons: Vec<(String, String)> = island_activities()
            .iter()
            .map(|a| {
                (
                    a["id"].as_str().unwrap().to_string(),
                    a["icon"].as_str().unwrap().to_string(),
                )
            })
            .collect();
        let want = [
            ("katniss-recording", "circle-dot"),
            ("katniss-recording", "mic"),
            ("katniss-undo", "undo-2"),
            ("katniss-notice", "info"),
            ("katniss-inbox", "inbox"),
            ("katniss-todos", "circle-check"),
            ("katniss-review", "file-check"),
            ("katniss-timer", "timer"),
            ("katniss-timer-logged", "check"),
        ]
        .map(|(a, b)| (a.to_string(), b.to_string()));
        assert_eq!(icons, want);
        for (_, icon) in &icons {
            assert!(
                icon.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'),
                "a Lucide name: {icon}"
            );
        }
        // What a v4 Island drew: the pencil for the review, the timer for everything else.
        assert_eq!(legacy_island_icon("file-check"), "\u{270e}");
        assert_eq!(legacy_island_icon("inbox"), "timer");
        // The reminder opens Todos.
        assert_eq!(
            todo_reminder(1).unwrap()["actions"][0]["opens"]["view_id"],
            "todos"
        );
    }

    #[test]
    fn the_island_says_when_a_call_is_recording_or_looks_to_be_on() {
        let live = |v: Value| {
            meeting_activities(&v, 1000 + 12 * 60 + 41)
                .into_iter()
                .collect::<Vec<_>>()
        };
        let rec = json!({"recording": {"name": "Call 10:58", "started_at": 1000, "paused": false}, "auto_started": true, "undo": null, "notice": null});
        let a = live(rec)[0].1.clone().unwrap();
        assert_eq!(a["title"], "● 12:41 Call 10:58");
        assert_eq!(a["subtitle"], "started because a call began");
        let buttons: Vec<&str> = a["actions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|b| b["id"].as_str().unwrap())
            .collect();
        assert_eq!(buttons, ["stop", "mark", "discard"]);
        assert_eq!(a["actions"][2]["danger"], true);
        let paused = live(json!({"recording": {"name": "x", "started_at": 1000, "paused": true}}));
        assert_eq!(
            paused[0].1.as_ref().unwrap()["subtitle"],
            "paused while the laptop sleeps"
        );
        let hint = live(json!({"recording": null, "announced": true}));
        assert_eq!(
            hint[0].1.as_ref().unwrap()["title"],
            "A call looks to be on"
        );
        let undo = live(
            json!({"recording": null, "undo": {"id": "m", "until": 5}, "notice": {"at": 1000 + 12 * 60 + 40, "text": "Stopped: silence since 10:00"}}),
        );
        assert_eq!(undo[1].1.as_ref().unwrap()["actions"][0]["id"], "undo");
        assert!(undo[2].1.is_none(), "the undo notice carries the message");
        let notice = live(
            json!({"recording": null, "undo": null, "notice": {"at": 1000 + 12 * 60 + 30, "text": "Recording stopped when the laptop slept"}}),
        );
        assert_eq!(
            notice[2].1.as_ref().unwrap()["title"],
            "Recording stopped when the laptop slept"
        );
        let old =
            live(json!({"recording": null, "undo": null, "notice": {"at": 1, "text": "old"}}));
        assert!(
            old.iter().all(|(_, a)| a.is_none()),
            "an old notice is gone"
        );
        assert!(live(Value::Null).iter().all(|(_, a)| a.is_none()));
    }

    #[test]
    fn the_reminder_exists_only_when_something_is_due_today() {
        assert!(todo_reminder(0).is_none());
        assert_eq!(todo_reminder(1).unwrap()["title"], "1 todo due today");
        assert_eq!(todo_reminder(3).unwrap()["title"], "3 todos due today");
    }

    #[test]
    fn the_registration_uses_only_what_exists_and_unique_ids() {
        let r = registration(false);
        assert_eq!(r["ext"], "katniss");
        let ids: Vec<&str> = r["commands"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["id"].as_str().unwrap())
            .collect();
        assert_eq!(
            ids,
            vec![
                "ask",
                "todos",
                "jira",
                "memory",
                "worklog",
                "meetings",
                "settings",
                "mail",
                "posts",
                "inbox",
                "close-day",
                "copy-standup"
            ]
        );
        // Katniss closes its panel after a main-list action, so Ask lives in a view; the one source is global.
        assert_eq!(r["sources"].as_array().unwrap().len(), 1);
        assert_eq!(r["sources"][0]["global"], true);
        // Commands that open a view name a view that is declared.
        for c in r["commands"].as_array().unwrap() {
            if let Some(v) = c["opens_view"].as_str() {
                assert!(r["views"].as_array().unwrap().iter().any(|x| x["id"] == v));
            }
        }
    }

    /// The action keys Katniss accepts: exactly the Phase 17 completion contract §3 (global numbered keys, the View keys
    /// pool, primary/secondary/tertiary, and the keys with a global meaning). From `ext-ui-4` Katniss refuses a
    /// view-level action with any other key (`bad_key`) and drops it from a row action, so nothing else is ever sent.
    /// (`ctrl+c` and `ctrl+z` are allowed by the contract; Katniss uses `ctrl+z` only on its Undo toast.)
    const PANEL_KEYS: &[&str] = &[
        "enter",
        "ctrl+enter",
        "shift+enter",
        "ctrl+delete",
        "ctrl+e",
        "ctrl+c",
        "ctrl+z",
        "ctrl+d",
        "ctrl+t",
        "ctrl+l",
        "ctrl+r",
        "ctrl+s",
        "ctrl+g",
        "ctrl+up",
        "ctrl+down",
        "ctrl+shift+n",
        "ctrl+shift+c",
        "ctrl+shift+p",
        "ctrl+1",
        "ctrl+2",
        "ctrl+3",
        "ctrl+4",
        "ctrl+5",
        "ctrl+6",
        "ctrl+7",
        "ctrl+8",
        "ctrl+9",
    ];

    /// Every action object (an entry of `actions`, a form's `submit`) anywhere in `v`, with where it was found.
    fn actions_in(v: &Value, at: &str, out: &mut Vec<(String, Value)>) {
        match v {
            Value::Object(o) => {
                if let Some(a) = o.get("actions").and_then(Value::as_array) {
                    out.extend(a.iter().map(|x| (at.to_string(), x.clone())));
                }
                if let Some(s) = o.get("submit") {
                    out.push((format!("{at} submit"), s.clone()));
                }
                for (k, x) in o {
                    if k != "actions" {
                        actions_in(x, &format!("{at}.{k}"), out);
                    }
                }
            }
            Value::Array(a) => a.iter().for_each(|x| actions_in(x, at, out)),
            _ => {}
        }
    }

    /// A sample of everything the extension sends (rows, forms, previews), for the walks below.
    fn everything_sent() -> Vec<(&'static str, Value)> {
        use crate::{panel_connect as c, panel_jira as j, panel_meetings as mt};
        use crate::{panel_settings as st, panel_todos as td, panel_worklog as wl};
        let today = "2026-11-24";
        let mut sent: Vec<(&str, Value)> = vec![
            ("registration", registration(false)),
            ("registration v5", registration(true)),
        ];
        // Memory, search hits, Ask.
        for kind in ["feature", "session", "pr", "commit", "meeting"] {
            let it = json!({"kind": kind, "id": "x", "title": "t", "day": today, "note": "Katniss/x.md"});
            sent.push(("memory", entity_row("m", &it, today, true)));
            sent.push(("hit", entity_row(HIT, &it, today, false)));
        }
        for p in [
            AskProgress::default(),
            AskProgress {
                running: true,
                ..AskProgress::default()
            },
            AskProgress {
                answered: true,
                sources: 3,
                has_note: true,
                running: false,
            },
            AskProgress {
                answered: true,
                sources: 9,
                has_note: false,
                running: false,
            },
        ] {
            sent.push(("ask", ask_row("q", p, "Ask")));
        }
        sent.push((
            "ask",
            source_row(
                &json!({"n": 1, "kind": "session", "id": "a", "title": "t", "note": "n"}),
                today,
            ),
        ));
        sent.push((
            "ask",
            history_row(
                &json!({"ask": 1, "question": "q", "day": today, "citations": []}),
                today,
            ),
        ));
        // Inbox: more answers than number keys.
        let many: Vec<String> = (0..11).map(|i| format!("a{i}")).collect();
        for (kind, acts) in [
            ("feature_guess", json!(["yes", "new_feature", "skip"])),
            ("pending_action", json!(["send", "discard"])),
            ("vault_edit", json!(["keep", "regenerate"])),
            ("job_dead", json!(many)),
        ] {
            let it = json!({"id": 1, "kind": kind, "title": "t", "state": "open", "actions": acts});
            sent.push(("inbox", inbox_row(&it)));
        }
        // Todos (and the Jira view, whose rows are todo rows).
        let jira =
            json!({"key": "AD-5", "status": "In Progress", "status_category": "indeterminate"});
        for (status, timing, issue) in [
            ("open", false, Value::Null),
            ("open", true, Value::Null),
            ("waiting", false, Value::Null),
            ("done", false, Value::Null),
            ("suggested", false, Value::Null),
            ("open", true, jira.clone()),
            ("done", false, jira.clone()),
        ] {
            let t = json!({"todo": 1, "text": "t", "status": status, "source_kind": "meeting", "jira_issue": issue,
                           "time": {"total": 600, "today": 60, "running_since": if timing { json!(5) } else { Value::Null }}});
            sent.push(("todos", td::todo_row(&t, today, "Today")));
            sent.push(("todo preview", td::todo_preview(&t, today, None)));
        }
        sent.push((
            "todos",
            td::add_row("x fri", &json!({"text": "x", "due": today}), today),
        ));
        sent.push(("todos", td::new_row()));
        sent.push(("todo form", td::todo_form(None, &[(1, "ledger".into())])));
        // Work log.
        for running in [true, false] {
            let e = json!({"entry": 1, "todo_text": "t", "seconds": 60, "day": today, "running": running});
            sent.push(("worklog", wl::entry_row(&e, "Today")));
            sent.push(("entry form", wl::entry_form(&e)));
        }
        sent.push(("log form", wl::log_form("t", today, false)));
        sent.push(("stop form", wl::log_form("t", today, true)));
        // Jira forms.
        let issue = json!({"issue": {"key": "AD-5", "status": "To Do"}});
        let opts = json!({"transitions": [{"name": "Done"}], "priorities": ["High"]});
        sent.push(("jira edit", j::edit_form(&issue, &opts)));
        sent.push(("jira move", j::move_form(&issue, &opts)));
        sent.push(("jira comment", j::comment_form("AD-5")));
        // Settings: every key, usage, the cards, what to follow.
        let items: Vec<Value> = katniss_core::settings::KEYS
            .iter()
            .map(|k| json!({"key": k.path, "section": k.section, "label": k.label, "ty": "text", "value": "v", "source": "settings.toml"}))
            .collect();
        let list = json!({"items": items, "agents": {"primary": {"ready": true}, "backup": {"ready": false}},
                          "usage": {"days": [{"day": today, "provider": "claude", "calls": 1}], "utilization": {"value": 0.5}}});
        for chip in ["agents", "integrations", "meetings", "usage"] {
            sent.push(("settings", json!(st::rows(&list, chip, "", today))));
        }
        sent.push(("settings form", st::form(&list, "llm.primary")));
        for which in ["jira", "slack", "gmail"] {
            let card = json!({"integration": which, "enabled": true, "selected": [], "pending": 1, "setup": {"signed_in": false}});
            sent.push(("settings", c::card_row(&card, 0)));
            sent.push((
                "follow",
                c::pick_row(
                    which,
                    &json!({"kind": "channel", "ref": "C1", "label": "#x"}),
                    &[],
                ),
            ));
        }
        // Mail and what waits to be sent.
        sent.push(("mail", c::compose_row(true)));
        sent.push((
            "mail",
            c::mail_row(
                &json!({"id": "g1", "subject": "s", "from": "a@b.c", "ts": 0}),
                0,
            ),
        ));
        sent.push(("mail form", c::compose_form(None, &[])));
        sent.push((
            "reply form",
            c::compose_form(
                Some(&json!({"id": "g1", "from": "a@b.c", "from_name": "Jazer", "subject": "s"})),
                &[json!({"address": "a@b.c"})],
            ),
        ));
        sent.push((
            "waiting",
            c::pending_row(&json!({"action": 1, "integration": "jira", "title": "t"})),
        ));
        // Meetings and their review.
        for m in [
            json!({"id": "m", "state": "done", "reviewed": false, "note": "n"}),
            json!({"id": "m", "state": "done", "reviewed": true, "note": "n"}),
            json!({"id": "m", "state": "failed", "failed_step": "transcribing"}),
            json!({"id": "m", "state": "queued"}),
            json!({"id": "m", "state": "transcribing"}),
        ] {
            sent.push(("meetings", mt::meeting_row(&m, today)));
        }
        let m = json!({"id": "m", "title": "Sync", "note": "n"});
        let task = td::todo_row(
            &json!({"todo": 2, "text": "t", "status": "suggested"}),
            today,
            "Tasks",
        );
        let voice = json!({"idx": 0, "label": "Speaker 1", "seconds": 90.0});
        sent.push((
            "review",
            json!(mt::review_rows(
                &m,
                std::slice::from_ref(&voice),
                vec![task]
            )),
        ));
        sent.push(("review", json!(mt::review_rows(&m, &[], vec![]))));
        sent.push(("names form", mt::details_form(&m, "", &[])));
        sent.push(("voice form", mt::speaker_form(&voice, &[])));
        // Dates other than today, so a row that printed an ISO day would show it.
        for day in ["2026-11-20", "2026-11-02", "2025-10-01", "2026-12-24"] {
            // Daybooks: in their own scope, in All and as a search hit, with and without a summary, closed or a draft.
            for (summary, state) in [
                (json!("Shipped the retry flow."), "closed"),
                (Value::Null, "open"),
            ] {
                let it = json!({"kind": "day", "id": day, "title": "Daybook", "day": day, "status": state,
                                "summary": summary, "note": "Daybook/x.md"});
                sent.push(("memory", daybook_row(&it, today, false)));
                sent.push(("memory v5", daybook_row(&it, today, true)));
                sent.push(("memory", entity_row("m", &it, today, true)));
                sent.push(("hit", entity_row(HIT, &it, today, false)));
            }
            let note = format!("# {day}\n\n_Updated 15:23_\n\n## Summary\n- Shipped it.");
            sent.push((
                "daybook preview",
                tidy_entity_preview(
                    "day",
                    day,
                    entity_preview_of(&json!({"title": "Daybook", "markdown": note,
                        "properties": [{"label": "Kind", "value": "Daybook", "tone": "muted"},
                                       {"label": "State", "value": "Closed"}]})),
                    today,
                ),
            ));
            sent.push((
                "session preview",
                tidy_entity_preview(
                    "session",
                    "claude:x",
                    entity_preview_of(&json!({"title": "Retry flow",
                        "markdown": "# Retry flow\n> partial · 19 prompts · claude · 16:42 to 22:37\n\n## Goal\nRetry.",
                        "properties": [{"label": "Kind", "value": "Session", "tone": "muted"},
                                       {"label": "Agent", "value": "claude"},
                                       {"label": "When", "value": format!("{day} 16:42 \u{2013} {today} 22:37")},
                                       {"label": "Turns", "value": "23"}]})),
                    today,
                ),
            ));
            for kind in ["feature", "pr", "session"] {
                let it = json!({"kind": kind, "id": "x", "title": "t", "day": day, "project": "ledger", "status": "merged"});
                sent.push(("memory", entity_row("m", &it, today, true)));
                sent.push(("hit", entity_row(HIT, &it, today, false)));
                sent.push((
                    "ask",
                    source_row(
                        &json!({"n": 2, "kind": kind, "id": "x", "title": "t", "day": day}),
                        today,
                    ),
                ));
            }
            sent.push((
                "ask",
                history_row(
                    &json!({"ask": 2, "question": "q", "day": day, "citations": [1]}),
                    today,
                ),
            ));
            let t = json!({"todo": 3, "text": "AD-2335 Metrix API", "status": "open", "due": day, "project": "ledger",
                "jira": "AD-2335", "owner": "me", "source_label": "from Weekly sync", "also_in": ["x"],
                "time": {"total": 18000, "today": 3600, "running_since": null},
                "jira_issue": {"key": "AD-2335", "status": "In Progress", "status_category": "indeterminate",
                    "story_points": 4.0, "estimate_secs": 3600, "remaining_secs": 600, "spent_secs": 3000,
                    "labels": ["a", "b"], "priority": "High", "sprint": "AD Sprint 9", "waiting_to_send": 2, "due": day}});
            sent.push(("todos", td::todo_row(&t, today, "Overdue")));
            let issue = json!({"key": "AD-2335", "summary": "Metrix API", "status_category": "indeterminate", "due": day});
            sent.push(("jira", j::issue_row(&issue, &t, today, "AD Sprint 9", 0)));
            let mut plain = t.clone();
            plain["jira_issue"] = Value::Null;
            sent.push(("todos", td::todo_row(&plain, today, "Overdue")));
            sent.push(("todos", td::add_row("x", &json!({"text": "x", "due": day, "project": "p", "owner": "Ronan", "jira": "AD-1"}), today)));
            let full = json!({"issue": {"key": "AD-2335", "summary": "Metrix API", "type": "Story",
                "description": "Steps:\n  one\n\u{a0}\n    two", "parent": {"key": "AD-1", "summary": "Uploads"}},
                "waiting_to_send": [{"title": "AD-2335: status → Done"}]});
            sent.push(("todo preview", td::todo_preview(&t, today, Some(&full))));
            let mut synced = t.clone();
            synced["source_kind"] = json!("jira");
            synced["source_label"] = json!("Jira · In Progress");
            sent.push((
                "todo preview",
                td::todo_preview(&synced, today, Some(&full)),
            ));
            sent.push(("todo preview", td::todo_preview(&plain, today, None)));
            let mt_ = json!({"id": "m", "title": "Sync", "state": "done", "day": day, "started_at": 1_795_600_000,
                "minutes": 8, "attendees": ["Jazer"], "reviewed": true, "todos": 2, "pending_tasks": 1});
            sent.push(("meetings", mt::meeting_row(&mt_, today)));
            sent.push(("meeting preview", mt::meeting_preview(&mt_, "## Summary\n\n- a\n  Wed 25 Nov 12:12 · 8 min\n\n## Transcript\n\n**Jazer** · 03:12 — hi")));
            let e = json!({"entry": 1, "todo_text": "t", "seconds": 600, "day": day, "running": false, "note": "n\n  m"});
            sent.push(("worklog", wl::entry_row(&e, &day_label(day, today))));
            sent.push(("worklog preview", wl::entry_preview(&e, today)));
        }
        // Previews of the other views.
        sent.push((
            "entity preview",
            entity_preview_of(
                &json!({"title": "T", "markdown": "# T\n\n  Label:\n  - item\n\u{a0}\n"}),
            ),
        ));
        for kind in [
            "job_dead",
            "collector_format",
            "vault_conflict",
            "integration",
            "other",
        ] {
            let (props, md) = inbox_detail(kind, "  error: boom\n    at line 2");
            sent.push((
                "inbox preview",
                json!({"type": "markdown", "properties": props, "markdown": md}),
            ));
        }
        sent.push((
            "answer",
            json!({"type": "markdown", "markdown": answer_markdown(
            "A [1].\n\n\u{a0}\n\nB [2].",
            &[json!({"n": 1, "kind": "pr", "title": "t", "day": "2025-01-02"})], today)}),
        ));
        let help_items: Vec<Value> = katniss_core::settings::KEYS
            .iter()
            .map(|k| json!({"key": k.path, "section": k.section, "label": k.label, "help": k.help, "ty": "text", "value": "v", "source": "config.toml"}))
            .collect();
        let help_list =
            json!({"items": help_items, "agents": {"primary": {"ready": true, "detail": "d"}}});
        for k in katniss_core::settings::KEYS {
            sent.push(("settings preview", st::preview(&help_list, k.path)));
        }
        let card = json!({"integration": "slack", "enabled": true, "selected": [{"label": "#dev"}], "error": "boom"});
        sent.push(("card preview", c::card_preview(&card, 0)));
        sent.push((
            "pending preview",
            c::pending_preview(
                &json!({"integration": "jira", "title": "t", "preview": "  **To:** x\n\n  body"}),
            ),
        ));
        // Posts (A15): every row state, the composer and edit forms, the previews, the LinkedIn card, a project.
        {
            use crate::panel_posts as po;
            let local = |ts: i64| chrono::DateTime::from_timestamp(ts, 0).unwrap().naive_utc();
            let now = 1_795_514_400; // 2026-11-24 10:00 UTC
            let summary = |state: &str, target: &str| {
                json!({"post": 4, "state": state, "first_line": "Shipped the recorder (finally)", "media": 1,
                       "media_words": "1 image", "created_by": "human", "created_at": now - 86_400, "updated_at": now,
                       "blocked": state == "failed", "action": 9,
                       "targets": [{"platform": "linkedin", "state": target, "error": "LinkedIn refused it",
                                    "url": "https://www.linkedin.com/feed/update/urn:li:share:1/",
                                    "visibility": "PUBLIC", "posted_at": now}]})
            };
            sent.push(("posts", po::new_row()));
            for st in ["needs_app", "expired", "not_connected"] {
                sent.push(("posts", po::signin_row(st)));
            }
            for (state, target) in [
                ("waiting", "draft"),
                ("sending", "uploading"),
                ("posted", "posted"),
                ("deleted", "deleted"),
                ("failed", "failed"),
                ("unknown", "unknown"),
            ] {
                let sm = summary(state, target);
                sent.push(("posts", po::post_row(&sm, today, &local)));
                let post = json!({"post": 4, "state": state, "summary": sm, "blocked": [], "frames": [],
                    "full": {"post": {"created_by": "agent:claude", "updated_at": now},
                             "texts": [{"text": "Shipped *it*\n\nSecond", "checks": [{"level": "warn", "code": "email", "message": "Has an email address"}]}],
                             "media": [{"ord": 0, "path": "/p/a.png", "kind": "image", "alt": "The window", "bytes": 2048}],
                             "targets": sm["targets"]}});
                sent.push((
                    "post preview",
                    po::post_preview(&post, Some("Sam"), false, today, &local),
                ));
                if state == "waiting" {
                    sent.push(("post form", po::edit_form(&post, &[])));
                }
            }
            sent.push((
                "post form",
                po::compose_form(
                    None,
                    None,
                    &[json!({"id": "/p/a.png", "label": "a.png"})],
                    "PUBLIC",
                ),
            ));
            for (state, days) in [
                ("connected", 52),
                ("connected", 3),
                ("needs_app", 0),
                ("expired", 0),
                ("problem", 9),
            ] {
                let st = json!({"accounts": [{"state": state, "account": "Sam", "days_left": days, "expires_at": now + days * 86_400, "error": "refused"}],
                                "posted": 3, "waiting": 1, "public_projects": 2});
                sent.push(("settings", po::card_row(&st)));
                sent.push(("card preview", po::card_preview(&st, today, &local)));
            }
            for public in [true, false] {
                let p = json!({"id": 3, "key": "katniss", "name": "Katniss", "public": public, "last_ts": now});
                sent.push(("settings", po::project_row(&p)));
                sent.push(("project preview", po::project_preview(&p, today, &local)));
            }
        }
        // Protocol v5: rows that push views, the reading views' actions, previews made of blocks.
        for kind in [
            "feature", "session", "pr", "commit", "meeting", "todo", "day",
        ] {
            let it = json!({"kind": kind, "id": "x", "title": "t", "day": today, "note": "Katniss/x.md"});
            sent.push(("memory v5", entity_row_v5("m", &it, today, true)));
            sent.push(("hit v5", entity_row_v5(HIT, &it, today, false)));
        }
        sent.push(("ask v5", ask_row_v5("q")));
        sent.push((
            "ask v5",
            history_row_v5(
                &json!({"ask": 1, "question": "q", "day": "2026-11-20", "citations": []}),
                today,
            ),
        ));
        for m in [
            json!({"id": "m", "state": "done", "reviewed": false, "note": "n"}),
            json!({"id": "m", "state": "done", "reviewed": true, "note": "n", "day": "2026-11-02"}),
            json!({"id": "m", "state": "failed", "failed_step": "transcribing"}),
        ] {
            sent.push(("meetings v5", mt::meeting_row_v5(&m, today)));
            sent.push(("meeting view", json!({"actions": mt::detail_actions(&m)})));
        }
        sent.push(("answer view", json!({"actions": v5::answer_actions()})));
        sent.push((
            "meeting view preview",
            mt::meeting_detail(
                &json!({"meeting": {"id": "m", "title": "Sync", "state": "done", "day": "2026-11-02"},
                        "notes": {"summary": ["a"]}, "markdown": "## Summary\n\n- a",
                        "transcript": [{"t_ms": 0, "speaker": "Me", "text": "hi"}]}),
                "hi",
            )
            .0,
        ));
        let thread = [
            json!({"id": "g1", "from": "a@b.c", "to": "me@x.com", "subject": "s", "time": "2026-11-20 10:00",
                             "body": "Hello"}),
        ];
        sent.push(("mail preview", c::mail_preview(&thread, "g1", today, true)));
        sent.push((
            "mail preview v4",
            c::mail_preview(&thread, "g1", today, false),
        ));
        let mut pending = c::pending_preview(
            &json!({"integration": "jira", "title": "t", "preview": "**Change AD-1**"}),
        );
        pending["blocks"] = json!(c::pending_blocks(
            &json!({"kind": "transition", "payload": {"to_name": "Done"}})
        ));
        sent.push(("pending preview v5", pending));
        sent
    }

    /// Every block type the contract names (Katniss ignores anything else).
    /// A sample of what Katniss sends only to a Katniss whose `hello` lists `ext-ui-4`.
    fn everything_sent_ui4() -> Vec<(&'static str, Value)> {
        use crate::panel_settings as st;
        let today = "2026-11-25";
        let list = json!({"usage": {"days": [{"day": today, "provider": "claude", "calls": 3, "failed": 1,
                                              "input": 10, "output": 2}],
                                    "utilization": {"value": 0.4, "at": 1}}});
        let timeline = ui4::timeline_block(&json!({"items": [
            {"kind": "session", "time": "09:00", "title": "Retry flow", "tool": "claude", "project": "ledger"},
            {"kind": "meeting", "time": "11:00", "title": "Sync", "minutes": 30},
            {"kind": "commit", "time": "12:00", "title": "Fix", "project": "ledger"},
            {"kind": "pr", "time": "13:00", "title": "Retries", "number": 7, "event": "merged", "project": "ledger"}]}))
        .unwrap();
        let mut daybook = v5::detail_of(
            &json!({"type": "markdown", "title": "Daybook · Today", "markdown": "## Summary\n\nShipped it."}),
        );
        daybook["blocks"]
            .as_array_mut()
            .unwrap()
            .insert(0, timeline);
        // Posts with ext-ui-4: the Recent media grid, its preview, a post's pictures as image blocks.
        let local = |ts: i64| chrono::DateTime::from_timestamp(ts, 0).unwrap().naive_utc();
        let now = 1_795_600_800;
        let media = json!({"path": "/p/a.png", "name": "a.png", "folder": "/p", "kind": "image", "bytes": 2048, "modified": now});
        let video = json!({"path": "/v/d.mp4", "name": "d.mp4", "folder": "/v", "kind": "video", "bytes": 9_000_000,
                           "modified": now, "frame": "/c/tile.png"});
        let post = json!({"post": 4, "state": "waiting", "blocked": [], "frames": [{"ord": 1, "file": "/c/f.png"}],
            "summary": {"media_words": "Video"},
            "full": {"post": {"created_by": "human", "updated_at": now},
                     "texts": [{"text": "Hi", "checks": []}],
                     "media": [{"ord": 0, "path": "/p/a.png", "kind": "image", "alt": "The window", "bytes": 2048},
                               {"ord": 1, "path": "/v/d.mp4", "kind": "video", "duration_ms": 4000, "bytes": 9_000_000}],
                     "targets": [{"visibility": "PUBLIC", "state": "draft"}]}});
        vec![
            (
                "media",
                crate::panel_posts::media_tile(&media, today, &local),
            ),
            (
                "media",
                crate::panel_posts::media_tile(&video, today, &local),
            ),
            ("media", crate::panel_posts::typed_tile("/p/b.png")),
            (
                "media preview",
                crate::panel_posts::media_preview(&video, today, &local),
            ),
            (
                "post preview ui4",
                crate::panel_posts::post_preview(&post, None, true, today, &local),
            ),
            ("registration ui4", registration_for(true, true)),
            (
                "usage ui4",
                json!({"rows": st::usage_rows_ui4(&list, today)}),
            ),
            ("usage summary", st::usage_summary_preview(&list, today)),
            ("daybook ui4", daybook),
            (
                "worklog accessory",
                json!({"search_accessory": ui4::worklog_accessory(Some(today))}),
            ),
            (
                "worklog picked day",
                ui4::worklog_day_state(Some("2026-11-20"), "today", today),
            ),
            (
                "worklog back on a tab",
                ui4::worklog_day_state(None, "yesterday", today),
            ),
        ]
    }

    #[test]
    fn ext_ui_4_shapes_go_only_to_a_panel_that_lists_it_and_are_the_contracts() {
        // Registration: the date accessory only with ext-ui-4 (and v5), only on the Work log.
        for r in [
            registration(false),
            registration(true),
            registration_for(false, true),
        ] {
            assert!(!r.to_string().contains("search_accessory"), "{r}");
        }
        let r = registration_for(true, true);
        let with: Vec<&Value> = r["views"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|v| v.get("search_accessory").is_some())
            .collect();
        assert_eq!(with.len(), 1);
        assert_eq!(with[0]["id"], "worklog");
        assert_eq!(
            with[0]["search_accessory"],
            json!({"kind": "date", "id": "day", "label": "Pick a day", "value": null, "placeholder": "Pick a day…"})
        );
        // Apart from it and the views only ext-ui-4 can draw (a grid), the ext-ui-4 registration is the v5 one.
        let mut same = r.clone();
        let views = same["views"].as_array_mut().unwrap();
        assert!(views
            .iter()
            .any(|v| v["id"] == "media" && v["layout"] == "grid"));
        views.retain(|v| v["layout"] != "grid");
        for v in views {
            v.as_object_mut().unwrap().remove("search_accessory");
        }
        assert_eq!(same, registration(true));
        // Nothing an ext-ui-3 Katniss is sent has a timeline, metrics, a view state or suggestions.
        let mut old = Vec::new();
        let sent = everything_sent();
        for (_, v) in &sent {
            blocks_in(v, &mut old);
        }
        assert!(!old
            .iter()
            .any(|b| matches!(b["type"].as_str(), Some("timeline" | "metrics" | "image"))));
        for (what, v) in &sent {
            let s = v.to_string();
            assert!(
                !s.contains("search_accessory") && !s.contains("\"suggestions\""),
                "{what}: {s}"
            );
        }
        // What ext-ui-4 adds is only the contract's shapes.
        let ui4 = everything_sent_ui4();
        // A view state carries only the contract's fields; `empty` is `{title, subtitle?, icon?}` or null, `scope` a
        // declared scope of the Work log or null.
        let wl_chips: Vec<Value> = r["views"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["id"] == "worklog")
            .unwrap()["chips"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["id"].clone())
            .collect();
        for (what, v) in ui4.iter().filter(|(w, _)| w.starts_with("worklog")) {
            for (k, x) in v.as_object().unwrap() {
                assert!(
                    ["loading", "status", "search_accessory", "empty", "scope"]
                        .contains(&k.as_str()),
                    "{what}: {k}"
                );
                if k == "empty" && !x.is_null() {
                    assert!(
                        x["title"].as_str().is_some_and(|t| !t.is_empty()),
                        "{what}: {x}"
                    );
                    for f in x.as_object().unwrap().keys() {
                        assert!(
                            ["title", "subtitle", "icon"].contains(&f.as_str()),
                            "{what}: {x}"
                        );
                    }
                }
                if k == "scope" {
                    assert!(x.is_null() || wl_chips.contains(x), "{what}: {x}");
                }
            }
        }
        let mut blocks = Vec::new();
        for (_, v) in &ui4 {
            blocks_in(v, &mut blocks);
        }
        let kinds: Vec<&str> = blocks.iter().filter_map(|b| b["type"].as_str()).collect();
        assert!(
            kinds.contains(&"timeline") && kinds.contains(&"metrics") && kinds.contains(&"image"),
            "{kinds:?}"
        );
        for b in blocks.iter().filter(|b| b["type"] == "image") {
            // An absolute path to a picture Katniss can stat, a caption, a height in Katniss's range.
            let path = b["path"].as_str().unwrap();
            assert!(path.starts_with('/') && !path.contains(".."), "{b}");
            assert!(b["alt"].is_string(), "{b}");
            assert!(
                (48..=1200).contains(&b["max_height"].as_i64().unwrap()),
                "{b}"
            );
        }
        for b in blocks {
            let t = b["type"].as_str().unwrap_or("?");
            assert!(
                BLOCKS.contains(&t) || t == "timeline" || t == "metrics" || t == "image",
                "{b}"
            );
            if t == "timeline" {
                let items = b["items"].as_array().unwrap();
                assert!(!items.is_empty() && items.len() <= 500);
                for it in items {
                    for k in it.as_object().unwrap().keys() {
                        assert!(
                            ["time", "title", "meta", "icon", "tone"].contains(&k.as_str()),
                            "{it}"
                        );
                    }
                    assert!(it["time"].is_string() && it["title"].is_string(), "{it}");
                }
            }
            if t == "metrics" {
                let items = b["items"].as_array().unwrap();
                assert!((1..=4).contains(&items.len()));
                for it in items {
                    for k in it.as_object().unwrap().keys() {
                        assert!(
                            ["label", "value", "tone", "hint", "sparkline"].contains(&k.as_str()),
                            "{it}"
                        );
                    }
                    assert!(it["label"].is_string() && it["value"].is_string(), "{it}");
                    if let Some(s) = it.get("sparkline") {
                        let s = s.as_array().unwrap();
                        assert!(s.len() <= 120 && s.iter().all(Value::is_number));
                    }
                    if let Some(tone) = it["tone"].as_str() {
                        assert!(["success", "warning", "danger", "info", "accent"].contains(&tone));
                    }
                }
            }
        }
    }

    const BLOCKS: &[&str] = &[
        "heading",
        "paragraph",
        "list",
        "code",
        "quote",
        "table",
        "divider",
        "callout",
        "sources",
        "transcript",
        "diff",
        "mail",
        "turn",
        "properties",
    ];

    fn blocks_in<'a>(v: &'a Value, out: &mut Vec<&'a Value>) {
        match v {
            Value::Object(o) => {
                for k in ["blocks", "blocks_before"] {
                    for b in o.get(k).and_then(Value::as_array).into_iter().flatten() {
                        out.push(b);
                    }
                }
                for x in o.values() {
                    blocks_in(x, out);
                }
            }
            Value::Array(a) => a.iter().for_each(|x| blocks_in(x, out)),
            _ => {}
        }
    }

    #[test]
    fn v5_rows_push_only_registered_views_and_send_only_the_contracts_blocks() {
        let sent = everything_sent();
        let reg = registration(true);
        let views: Vec<&str> = reg["views"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v["id"].as_str().unwrap())
            .collect();
        let mut all = Vec::new();
        for (what, v) in &sent {
            actions_in(v, what, &mut all);
        }
        let pushes: Vec<&(String, Value)> = all
            .iter()
            .filter(|(_, a)| a.get("push").is_some())
            .collect();
        assert!(pushes.len() >= 15, "{}", pushes.len());
        for (at, a) in pushes {
            let v = a["push"]["view_id"].as_str().unwrap_or("");
            assert!(views.contains(&v), "{at}: pushes {v}, not registered: {a}");
            assert!(a["push"]["params"].is_object(), "{at}: {a}");
            assert!(
                !at.contains("v4") && !matches!(at.as_str(), "memory" | "hit" | "ask" | "meetings"),
                "{at}: a v4 row pushes: {a}"
            );
        }
        // The reading views exist only for a Katniss that speaks v5, with a layout and an icon.
        let v4 = registration(false);
        for id in v5::DETAIL_VIEWS {
            assert!(
                !v4["views"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|v| v["id"] == id),
                "{id} in v4"
            );
            let v = reg["views"]
                .as_array()
                .unwrap()
                .iter()
                .find(|v| v["id"] == id)
                .unwrap();
            assert_eq!(v["layout"], "detail");
        }
        let mut blocks = Vec::new();
        for (_, v) in &sent {
            blocks_in(v, &mut blocks);
        }
        assert!(blocks.len() > 5, "{}", blocks.len());
        for b in blocks {
            assert!(BLOCKS.contains(&b["type"].as_str().unwrap_or("?")), "{b}");
        }
    }

    #[test]
    fn every_command_and_view_has_its_own_icon_with_protocol_v5() {
        let r = registration(true);
        let icons: Vec<&str> = r["commands"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["icon"].as_str().unwrap())
            .collect();
        let mut unique = icons.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), icons.len(), "{icons:?}");
        let icon = |id: &str| {
            r["commands"]
                .as_array()
                .unwrap()
                .iter()
                .find(|c| c["id"] == id)
                .unwrap()["icon"]
                .clone()
        };
        assert_ne!(icon("todos"), icon("jira"));
        assert_ne!(icon("close-day"), icon("mail"));
        for v in r["views"].as_array().unwrap() {
            assert!(v["icon"].as_str().is_some_and(|i| !i.is_empty()), "{v}");
            assert_ne!(v["layout"], "list-preview", "v5 names it list-detail: {v}");
        }
        // An older Katniss keeps its glyph names and layouts.
        let old = registration(false);
        assert_eq!(old["commands"][1]["icon"], "clipboard");
        assert_eq!(old["views"][1]["layout"], "list-preview");
    }

    #[test]
    fn every_action_katniss_sends_uses_a_key_panel_accepts() {
        let mut sent = everything_sent();
        sent.extend(everything_sent_ui4());
        let mut all = Vec::new();
        for (what, v) in &sent {
            actions_in(v, what, &mut all);
        }
        assert!(
            all.len() > 120,
            "the walk reached every view: {}",
            all.len()
        );
        for (at, a) in &all {
            if let Some(k) = a.get("keys") {
                let k = k.as_str().unwrap_or("");
                assert!(
                    PANEL_KEYS.contains(&k),
                    "{at}: {k:?} would be dropped by Katniss: {a}"
                );
            }
            // The additive fields, when present, are only what Katniss knows.
            if let Some(s) = a.get("style") {
                assert_eq!(s, "destructive", "{at}: {a}");
            }
            if let Some(o) = a.get("opens") {
                assert!(o == "form" || o.is_object(), "{at}: {a}");
            }
            if let Some(c) = a.get("confirm") {
                for f in ["title", "message", "confirm_label"] {
                    assert!(
                        c[f].as_str().is_some_and(|s| !s.is_empty()),
                        "{at}: {f} in {a}"
                    );
                }
                assert_eq!(
                    a["style"], "destructive",
                    "{at}: a question comes with red: {a}"
                );
            }
        }
        // Ctrl+T and Ctrl+L, once dropped, are what the timer and Log time use.
        let keys: Vec<&str> = all.iter().filter_map(|(_, a)| a["keys"].as_str()).collect();
        assert!(keys.contains(&"ctrl+t") && keys.contains(&"ctrl+l"));
        // The Island's own buttons have no keys; the toast's Ctrl+Z is a toast's only key, not a row's.
        assert!(!keys.contains(&"ctrl+z"));
    }

    /// Every row in `v` (a row is an object with an `id` and a `title`), with where it was found.
    fn rows_in<'a>(v: &'a Value, at: &str, out: &mut Vec<(String, &'a Value)>) {
        match v {
            Value::Object(o) => {
                if o.contains_key("id") && o.contains_key("title") && !o.contains_key("fields") {
                    out.push((at.to_string(), v));
                }
                for (k, x) in o {
                    rows_in(x, &format!("{at}.{k}"), out);
                }
            }
            Value::Array(a) => a.iter().for_each(|x| rows_in(x, at, out)),
            _ => {}
        }
    }

    /// `2026-11-25` anywhere in a text.
    #[test]
    fn a_daybook_row_is_its_day_with_its_first_sentence_under_its_week() {
        let today = "2026-11-26"; // a Thursday
        let row = |day: &str, summary: Value| {
            let it = json!({"kind": "day", "id": day, "title": "Daybook", "day": day, "status": "closed",
                            "summary": summary, "note": "Daybook/x.md"});
            daybook_row(&it, today, true)
        };
        let r = row("2026-11-25", json!("Katniss had the heaviest day."));
        assert_eq!(r["id"], "m|day|2026-11-25", "the id stays");
        assert_eq!(r["title"], "Yesterday");
        assert_eq!(r["subtitle"], "Katniss had the heaviest day.");
        assert_eq!(r["group"], "This week");
        assert_eq!(
            r["actions"][0]["push"],
            json!({"view_id": "item", "params": {"kind": "day", "id": "2026-11-25"}}),
            "↵ still reads it"
        );
        for (day, title, group) in [
            ("2026-11-26", "Today", "This week"),
            ("2026-11-23", "Mon 23 Nov", "This week"),
            ("2026-11-22", "Sun 22 Nov", "Last week"),
            ("2026-11-16", "Mon 16 Nov", "Last week"),
            ("2026-11-15", "Sun 15 Nov", "Earlier"),
            ("2026-11-02", "Mon 2 Nov", "Earlier"),
            ("2025-11-25", "Tue 25 Nov 2025", "Earlier"),
        ] {
            let r = row(day, Value::Null);
            assert_eq!(
                (r["title"].as_str(), r["group"].as_str()),
                (Some(title), Some(group)),
                "{day}"
            );
            assert_eq!(r["subtitle"], "", "no summary, no subtitle: {r}");
        }
        // v4: the same title, subtitle and week, with v4's actions.
        let it = json!({"kind": "day", "id": "2026-11-24", "title": "Daybook", "day": "2026-11-24",
                        "summary": "Shipped A6.", "note": "Daybook/x.md"});
        let v4 = daybook_row(&it, today, false);
        assert_eq!(
            (
                v4["title"].as_str(),
                v4["subtitle"].as_str(),
                v4["group"].as_str()
            ),
            (Some("Tue 24 Nov"), Some("Shipped A6."), Some("This week"))
        );
        assert!(v4.to_string().find("\"push\"").is_none());
        // In All, a Daybook stays "Daybook" under its day, its first sentence below; a draft says so.
        let mut draft = it.clone();
        draft["status"] = json!("open");
        let all = entity_row("m", &draft, today, true);
        assert_eq!(
            (
                all["title"].as_str(),
                all["subtitle"].as_str(),
                all["group"].as_str()
            ),
            (Some("Daybook"), Some("Shipped A6."), Some("Tue 24 Nov"))
        );
        assert_eq!(
            all["accessories"],
            json!([{"text": "Draft", "tone": "muted"}])
        );
        // A search hit doesn't say "Daybook" twice.
        let hit = entity_row(HIT, &it, today, false);
        assert_eq!(
            (hit["title"].as_str(), hit["subtitle"].as_str()),
            (Some("Daybook"), Some("Shipped A6."))
        );
        assert_eq!(hit["accessories"][0]["text"], "Tue");
    }

    #[test]
    fn a_preview_says_days_in_words_and_each_thing_once() {
        let today = "2026-11-26";
        // A Daybook: no ISO heading repeating its title; "Updated" is a property after the Kind; the sections stay.
        let p = tidy_entity_preview(
            "day",
            "2026-11-25",
            entity_preview_of(&json!({"title": "Daybook",
                "markdown": "# 2026-11-25\n\n_Updated 12:00_\n\n## Summary\n- Katniss had the heaviest day.\n\n## What moved\n### katniss",
                "properties": [{"label": "Kind", "value": "Daybook", "tone": "muted"}, {"label": "State", "value": "Closed"}]})),
            today,
        );
        assert_eq!(
            p["properties"],
            json!([{"label": "Kind", "value": "Daybook", "tone": "muted"}, {"label": "Updated", "value": "12:00"},
                   {"label": "State", "value": "Closed"}])
        );
        let md = p["markdown"].as_str().unwrap();
        assert!(
            md.starts_with("## Summary\n- Katniss had the heaviest day."),
            "{md}"
        );
        assert!(
            md.contains("## What moved") && !md.contains("2026-11-25") && !md.contains("Updated"),
            "{md}"
        );
        // A draft: the State says it, once.
        let p = tidy_entity_preview(
            "day",
            "2026-11-26",
            entity_preview_of(
                &json!({"title": "Daybook", "markdown": "# 2026-11-26\n\n_Draft_\n\n## Summary\n- So far.",
                "properties": [{"label": "Kind", "value": "Daybook"}, {"label": "State", "value": "open"}]}),
            ),
            today,
        );
        assert_eq!(
            p["properties"][1],
            json!({"label": "State", "value": "Draft"})
        );
        assert!(
            p["markdown"].as_str().unwrap().starts_with("## Summary"),
            "{p}"
        );
        // A session: its first line (outcome, prompts, agent, times) is its Outcome; the agent by name; days in words.
        let p = tidy_entity_preview(
            "session",
            "claude:x",
            entity_preview_of(&json!({"title": "Katniss UI audit",
                "markdown": "# Katniss UI audit\n> partial · 19 prompts · claude · 16:42 to 22:37\n\n## Goal\nAudit it.",
                "properties": [{"label": "Kind", "value": "Session", "tone": "muted"}, {"label": "Project", "value": "katniss"},
                               {"label": "Agent", "value": "claude"}, {"label": "Branch", "value": "main"},
                               {"label": "When", "value": "2026-11-25 16:42 \u{2013} 2026-11-26 22:37"},
                               {"label": "Turns", "value": "23"}]})),
            today,
        );
        let props: Vec<(String, String)> = p["properties"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| {
                (
                    x["label"].as_str().unwrap().into(),
                    x["value"].as_str().unwrap().into(),
                )
            })
            .collect();
        let want: Vec<(String, String)> = [
            ("Kind", "Session"),
            ("Outcome", "Partial"),
            ("Project", "katniss"),
            ("Agent", "Claude Code"),
            ("Branch", "main"),
            ("When", "Yesterday 16:42 \u{2013} Today 22:37"),
            ("Prompts", "23"),
        ]
        .iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect();
        assert_eq!(props, want);
        assert_eq!(p["markdown"], "## Goal\nAudit it.");
        // A note line that isn't the header stays.
        let q = tidy_entity_preview(
            "session",
            "x",
            json!({"markdown": "> a quote · not a header"}),
            today,
        );
        assert_eq!(q["markdown"], "> a quote · not a header");
        // A PR's and a feature's state is a word; a feature's span is in days.
        let p = tidy_entity_preview(
            "pr",
            "o/r#1",
            json!({"markdown": "x",
            "properties": [{"label": "State", "value": "merged", "tone": "ok"}]}),
            today,
        );
        assert_eq!(
            p["properties"][0],
            json!({"label": "State", "value": "Merged", "tone": "ok"})
        );
        let p = tidy_entity_preview(
            "feature",
            "1",
            json!({"markdown": "x",
            "properties": [{"label": "Status", "value": "in_progress"}, {"label": "Worked on", "value": "2026-11-02 \u{2013} 2026-11-24"}]}),
            today,
        );
        assert_eq!(p["properties"][0]["value"], "In progress");
        assert_eq!(p["properties"][1]["value"], "Mon 2 Nov \u{2013} Tue 24 Nov");
    }

    #[test]
    fn usage_says_calls_over_days_and_its_tiles_fit() {
        let list = json!({"usage": {"days": [
            {"day": "2026-11-26", "provider": "claude", "calls": 14},
            {"day": "2026-11-25", "provider": "claude", "calls": 40, "failed": 2},
            {"day": "2026-11-25", "provider": "litellm", "calls": 3}], "utilization": {"value": 0.13}}});
        assert_eq!(
            usage_status(&list),
            "57 model calls over 2 days · every one is counted here"
        );
        assert_eq!(usage_status(&json!({})), "every model call is counted here");
        let m = crate::panel_settings::usage_metrics(&list, "2026-11-26");
        for it in m["items"].as_array().unwrap() {
            let hint = it["hint"].as_str().unwrap_or("");
            assert!(hint.chars().count() <= 22, "a hint fits its tile: {hint:?}");
        }
        let rows = crate::panel_settings::usage_rows_ui4(&list, "2026-11-26");
        assert!(
            rows[0]["subtitle"].as_str().unwrap().chars().count() <= 20,
            "{}",
            rows[0]
        );
    }

    fn has_iso_day(s: &str) -> bool {
        let b = s.as_bytes();
        (0..b.len().saturating_sub(9)).any(|i| {
            let w = &b[i..i + 10];
            w[4] == b'-'
                && w[7] == b'-'
                && w.iter()
                    .enumerate()
                    .all(|(j, c)| j == 4 || j == 7 || c.is_ascii_digit())
        })
    }

    #[test]
    fn every_row_katniss_sends_follows_the_row_anatomy() {
        let sent = everything_sent();
        let mut rows = Vec::new();
        for (what, v) in &sent {
            if !what.contains("preview") && *what != "answer" {
                rows_in(v, what, &mut rows);
            }
        }
        assert!(rows.len() > 100, "{}", rows.len());
        let tones = ["ok", "warn", "muted", "accent", "blue", "danger", ""];
        let glyphs = [
            "ring", "half", "dashed", "tick", "spinner", "progress", "dot",
        ];
        let glyph_tones = ["warning", "info", "success", "danger", "accent", ""];
        let mut todo_rows = 0;
        for (at, r) in &rows {
            let acc = r["accessories"].as_array().cloned().unwrap_or_default();
            assert!(
                acc.len() <= 2,
                "{at}: at most two tags, the most important first: {r}"
            );
            for a in &acc {
                assert!(
                    tones.contains(&a["tone"].as_str().unwrap_or("")),
                    "{at}: tone of {a}"
                );
                assert!(
                    a["text"].as_str().is_some_and(|t| !t.is_empty()),
                    "{at}: {a}"
                );
            }
            let texts = [&r["title"], &r["subtitle"]]
                .into_iter()
                .chain(acc.iter().map(|a| &a["text"]))
                .filter_map(Value::as_str)
                .collect::<Vec<_>>();
            for t in texts {
                assert!(!has_iso_day(t), "{at}: an ISO date on a row: {t:?} in {r}");
            }
            if let Some(g) = r.get("glyph") {
                assert!(
                    glyphs.contains(&g["kind"].as_str().unwrap_or("?")),
                    "{at}: {g}"
                );
                assert!(
                    glyph_tones.contains(&g["tone"].as_str().unwrap_or("?")),
                    "{at}: {g}"
                );
            }
            if let Some(k) = r.get("keywords") {
                assert!(
                    k.as_array().is_some_and(|k| k.iter().all(Value::is_string)),
                    "{at}: {k}"
                );
            }
            if r["id"].as_str().is_some_and(|i| i.starts_with("t|")) {
                todo_rows += 1;
                assert!(
                    r["glyph"].is_object(),
                    "{at}: a todo row has a status glyph: {r}"
                );
                let title = r["title"].as_str().unwrap();
                assert!(
                    !title.starts_with("AD-"),
                    "{at}: the Jira key is a keyword, not the title: {r}"
                );
                for gone in [" SP", "logged", "In Progress"] {
                    assert!(
                        !acc.iter()
                            .any(|a| a["text"].as_str().unwrap_or("").contains(gone)),
                        "{at}: {gone} on {r}"
                    );
                    assert!(
                        !r["subtitle"].as_str().unwrap_or("").contains(gone),
                        "{at}: {gone} in {r}"
                    );
                }
            }
        }
        assert!(todo_rows >= 15, "{todo_rows}");
    }

    #[test]
    fn every_form_has_a_title_and_a_line_saying_what_happens() {
        let sent = everything_sent();
        let mut n = 0;
        for (what, f) in &sent {
            if f["type"] != "form" {
                continue;
            }
            n += 1;
            for k in ["title", "description"] {
                assert!(
                    f[k].as_str().is_some_and(|t| !t.trim().is_empty()),
                    "{what}: no {k}: {f}"
                );
            }
            for field in f["fields"].as_array().unwrap() {
                assert_ne!(field["id"], "reply_to", "{what}: a raw mail id field");
                let label = field["label"].as_str().unwrap_or("");
                assert!(
                    label.chars().count() <= 60,
                    "{what}: a label that lists things: {label}"
                );
            }
        }
        assert!(n >= 12, "{n}");
    }

    #[test]
    fn a_preview_says_each_thing_once() {
        let sent = everything_sent();
        let mut n = 0;
        for (what, p) in &sent {
            if p["type"] != "markdown" {
                continue;
            }
            let tags: Vec<&str> = p["tags"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|t| t["text"].as_str())
                .collect();
            let subtitle: Vec<&str> = p["subtitle"]
                .as_str()
                .map(|s| s.split(" · ").collect())
                .unwrap_or_default();
            let values: Vec<String> = p["properties"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|x| x["value"].as_str().map(str::to_string))
                .collect();
            n += usize::from(!tags.is_empty() || !subtitle.is_empty());
            for t in &tags {
                assert!(
                    !subtitle.contains(t),
                    "{what}: {t:?} is a tag and in the subtitle: {p}"
                );
                assert!(
                    !values.iter().any(|v| v == t),
                    "{what}: {t:?} is a tag and a property: {p}"
                );
            }
            for s in &subtitle {
                assert!(
                    !values.iter().any(|v| v == s),
                    "{what}: {s:?} is in the subtitle and a property: {p}"
                );
            }
        }
        assert!(n >= 8, "{n}");
    }

    #[test]
    fn every_preview_katniss_sends_is_clean_markdown() {
        let sent = everything_sent();
        let mut n = 0;
        for (what, p) in &sent {
            let Some(md) = p["markdown"].as_str() else {
                continue;
            };
            n += 1;
            assert!(!md.contains("```"), "{what}: a raw code block: {md}");
            assert!(
                !md.contains('\u{a0}'),
                "{what}: a no-break-space spacing hack: {md:?}"
            );
            for line in md.lines() {
                if line.starts_with(' ') {
                    let t = line.trim_start();
                    assert!(
                        is_list_item(t),
                        "{what}: an indented line that isn't a nested list item: {line:?} in\n{md}"
                    );
                }
            }
            // Help never shows a raw `snake_case.key` as a word of a sentence.
            if *what == "settings preview" {
                assert!(!md.contains(" meetings.delete_old_audio"), "{md}");
            }
            if let Some(t) = p["title"].as_str() {
                assert!(!has_iso_day(t), "{what}: {t}");
            }
            for prop in p["properties"].as_array().into_iter().flatten() {
                let v = prop["value"].as_str().unwrap_or("");
                assert!(!has_iso_day(v), "{what}: an ISO date in {prop}");
            }
        }
        assert!(n > 40, "{n}");
        assert!(has_iso_day("due 2026-11-25.") && !has_iso_day("25 Nov 2026"));
    }

    fn action<'a>(row: &'a Value, id: &str) -> &'a Value {
        row["actions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["id"] == id)
            .unwrap_or_else(|| panic!("no {id} in {row}"))
    }

    #[test]
    fn deletes_are_red_and_only_the_ones_without_undo_ask_first() {
        // Asked first: forgetting a meeting, deleting its recording, forgetting what a service read.
        let m = json!({"id": "m1", "title": "Weekly sync", "state": "done", "reviewed": true, "day": "2026-11-24"});
        let row = crate::panel_meetings::meeting_row(&m, "2026-11-24");
        for (id, label) in [("forget", "Forget"), ("delete-audio", "Delete")] {
            let a = action(&row, id);
            assert_eq!(a["style"], "destructive", "{a}");
            assert_eq!(a["confirm"]["confirm_label"], label, "{a}");
            assert!(a["confirm"]["title"]
                .as_str()
                .unwrap()
                .contains("“Weekly sync”"));
            assert!(a["confirm"]["message"].as_str().unwrap().ends_with('.'));
        }
        for which in ["jira", "slack", "gmail"] {
            let card = json!({"integration": which, "enabled": true, "selected": [], "setup": {}});
            let a = action(&crate::panel_connect::card_row(&card, 0), "purge").clone();
            assert_eq!(a["style"], "destructive");
            assert_eq!(a["confirm"]["confirm_label"], "Forget");
            let name = crate::panel_connect::name_of(which);
            assert!(
                a["confirm"]["title"].as_str().unwrap().contains(name),
                "{a}"
            );
            assert!(
                a["confirm"]["message"].as_str().unwrap().contains(name),
                "{a}"
            );
        }
        // Red without a question: what the toast's Undo takes back, or what was never sent.
        let todo = |status: &str| json!({"todo": 1, "text": "x", "status": status});
        let entry = json!({"entry": 3, "todo_text": "x", "seconds": 600, "day": "2026-11-24"});
        let pending = json!({"action": 7, "integration": "jira", "title": "t"});
        let inbox = json!({"id": 2, "kind": "pending_action", "state": "open", "title": "t", "actions": ["send", "discard"]});
        for (row, id) in [
            (
                crate::panel_todos::todo_row(&todo("open"), "2026-11-24", "Today"),
                "drop",
            ),
            (
                crate::panel_todos::todo_row(&todo("suggested"), "2026-11-24", "Suggested"),
                "drop",
            ),
            (crate::panel_worklog::entry_row(&entry, "Today"), "delete"),
            (crate::panel_connect::pending_row(&pending), "discard"),
            (inbox_row(&inbox), "discard"),
        ] {
            let a = action(&row, id);
            assert_eq!(a["style"], "destructive", "{a}");
            assert!(
                a["confirm"].is_null(),
                "an undoable delete asks nothing: {a}"
            );
        }
    }

    #[test]
    fn every_chip_of_every_view_says_why_it_is_empty() {
        let r = registration(false);
        let mut chips_seen = 0;
        for v in r["views"].as_array().unwrap() {
            let id = v["id"].as_str().unwrap();
            let chips = v["chips"].as_array().cloned().unwrap_or_default();
            let by_chip = v["empty"]["by_chip"]
                .as_object()
                .cloned()
                .unwrap_or_default();
            for c in &chips {
                chips_seen += 1;
                let chip = c["id"].as_str().unwrap();
                let e = by_chip
                    .get(chip)
                    .unwrap_or_else(|| panic!("{id}/{chip} has no empty text"));
                let (t, s) = (
                    e["title"].as_str().unwrap(),
                    e["subtitle"].as_str().unwrap(),
                );
                for text in [t, s] {
                    let first = text.chars().next().unwrap();
                    assert!(first.is_uppercase(), "{id}/{chip}: sentence case: {text:?}");
                }
                assert!(s.ends_with('.'), "{id}/{chip}: a sentence: {s:?}");
                assert!(t.len() < s.len(), "{id}/{chip}: a short title");
            }
            // No text for a chip that doesn't exist.
            for k in by_chip.keys() {
                assert!(
                    chips.iter().any(|c| c["id"] == k.as_str()),
                    "{id}/{k} is not a chip"
                );
            }
            // The view's own empty text stays for an older Katniss.
            assert!(v["empty"]["title"].is_string(), "{id}");
        }
        assert!(chips_seen >= 29, "{chips_seen}");
        // The examples: Jira's Waiting chip no longer says to turn Jira on.
        let jira = r["views"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["id"] == "jira")
            .unwrap();
        assert_eq!(
            jira["empty"]["by_chip"]["waiting"]["title"],
            "Nothing waiting"
        );
        let inbox = r["views"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["id"] == "inbox")
            .unwrap();
        assert_eq!(
            inbox["empty"]["by_chip"]["done"],
            json!({"title": "Nothing resolved yet", "subtitle": "Questions you answer move here."})
        );
    }
}
