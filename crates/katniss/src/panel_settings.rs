//! What Katniss draws for Katniss's Settings (A12.1): the agents, the meeting and time options, and the model
//! usage. Pure functions over the JSON the daemon's `settings_list` returns; the actions that change things are
//! in `panel_ext`. Row ids: `s|<key>` for a setting, `su|<n>` for a usage line.

use serde_json::{json, Value};

pub const VIEW: &str = "settings";

fn str_of<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}

/// A value as a person reads it: `on`/`off`, `60 %` for the two usage fractions, text as it is.
pub fn show(item: &Value) -> String {
    match &item["value"] {
        Value::Bool(b) => if *b { "on" } else { "off" }.into(),
        Value::Number(n) => {
            let f = n.as_f64().unwrap_or(0.0);
            if str_of(item, "ty") == "float" {
                format!("{:.0} %", f * 100.0)
            } else {
                n.to_string()
            }
        }
        Value::String(s) => choice_label(item, s),
        other => other.to_string(),
    }
}

/// A choice as a person reads it: its label when the setting has labels (Katniss's voices), else the choice itself.
fn choice_label(item: &Value, choice: &str) -> String {
    let (Some(choices), Some(labels)) =
        (item["choices"].as_array(), item["choice_labels"].as_array())
    else {
        return choice.to_string();
    };
    choices
        .iter()
        .position(|c| c == choice)
        .and_then(|i| labels.get(i))
        .and_then(Value::as_str)
        .unwrap_or(choice)
        .to_string()
}

fn group_of(key: &str) -> &'static str {
    match key {
        "llm.primary" | "llm.backup" | "llm.enabled" => "Agents",
        k if k.starts_with("assistant.") => "Voice",
        k if k.starts_with("mcp.") => "What agents may do",
        k if k.starts_with("llm.fallback.") => "opencode",
        k if k.starts_with("llm.") => "Claude",
        k if k.starts_with("jira.") => "Jira",
        k if k.starts_with("slack.") => "Slack",
        k if k.starts_with("gmail.") => "Gmail",
        "meetings.auto_detect" | "meetings.record_mic" | "meetings.keep_audio_days" => "Calls",
        _ => "Time",
    }
}

fn restart_needed(item: &Value) -> bool {
    str_of(item, "applies") == "restart"
}

/// The agent a key stands for, when the key names one.
fn agent_of<'a>(list: &'a Value, key: &str) -> Option<&'a Value> {
    match key {
        "llm.primary" => Some(&list["agents"]["primary"]),
        "llm.backup" => list["agents"]["backup"]
            .as_object()
            .map(|_| &list["agents"]["backup"]),
        _ => None,
    }
}

/// The value as a row's capsule: short enough to leave the title its room. A long path is its last folder
/// (`…/personal-team-2`), other long text is cut; the preview has the whole value.
pub fn chip_value(item: &Value) -> String {
    const MAX: usize = 24;
    let full = show(item);
    if full.chars().count() <= MAX {
        return full;
    }
    if full.contains('/') {
        let last = full.trim_end_matches('/').rsplit('/').next().unwrap_or("");
        if !last.is_empty() && last.chars().count() < MAX - 1 {
            return format!("…/{last}");
        }
    }
    let cut: String = full.chars().take(MAX - 1).collect();
    format!("{}…", cut.trim_end())
}

/// A setting's name on its row: its label, or (for a key without one) the key in words, never empty.
pub fn title_of(item: &Value) -> String {
    let label = str_of(item, "label").trim();
    if !label.is_empty() {
        return label.to_string();
    }
    let key = str_of(item, "key");
    let words = key.rsplit('.').next().unwrap_or(key).replace('_', " ");
    let mut c = words.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => "Setting".into(),
    }
}

/// A setting's row: its label, what it is inline, and at most two tags, the most important first: the value ("On" in
/// accent, other values neutral), then the one thing to know about it: the agent isn't ready, it applies after a
/// restart, or it comes from config.toml. Where else it is set is in the preview; the key finds the row (`keywords`).
pub fn setting_row(item: &Value, list: &Value) -> Value {
    let key = str_of(item, "key");
    let value = match &item["value"] {
        Value::Bool(true) => json!({"text": "On", "tone": "accent"}),
        Value::Bool(false) => json!({"text": "Off", "tone": "muted"}),
        _ => json!({"text": chip_value(item), "tone": "muted"}),
    };
    let mut chips = vec![value];
    let agent = agent_of(list, key);
    let subtitle = match agent {
        Some(a) if a["ready"] == json!(true) => str_of(a, "detail").to_string(),
        Some(a) => format!("not ready: {}", str_of(a, "detail")),
        None if key == "llm.backup" => "no backup: when the primary fails, the work waits".into(),
        None => plain_help(str_of(item, "help")),
    };
    if agent.is_some_and(|a| a["ready"] != json!(true)) {
        chips.push(json!({"text": "Not ready", "tone": "warn"}));
    } else if restart_needed(item) {
        chips.push(json!({"text": "After restart", "tone": "warn"}));
    } else if str_of(item, "source") == "config.toml" {
        chips.push(json!({"text": "config.toml", "tone": "muted"}));
    }
    let mut actions =
        vec![json!({"id": "edit", "label": "Change", "keys": "enter", "opens": "form"})];
    if key == "assistant.voice" {
        actions.push(json!({"id": "test", "label": "Hear this voice", "keys": "ctrl+t"}));
    }
    if key == "llm.primary" || (key == "llm.backup" && agent.is_some()) {
        actions.push(
            json!({"id": "test", "label": "Test this agent (one model call)", "keys": "ctrl+t"}),
        );
    }
    if str_of(item, "source") == "settings.toml" {
        actions.push(json!({"id": "reset", "label": "Back to config.toml", "keys": "ctrl+delete"}));
    }
    json!({"id": format!("s|{key}"), "title": title_of(item), "subtitle": subtitle,
           "icon": "settings", "group": group_of(key), "accessories": chips, "keywords": [key],
           "actions": actions})
}

fn k(n: i64) -> String {
    if n >= 1_000_000 {
        format!("{:.1} M", n as f64 / 1e6)
    } else if n >= 1000 {
        format!("{:.0} k", n as f64 / 1e3)
    } else {
        n.to_string()
    }
}

/// Usage lines, newest day first, then the Claude subscription reading.
pub fn usage_rows(list: &Value, today: &str) -> Vec<Value> {
    let mut rows = Vec::new();
    if let Some(u) = list["usage"]["utilization"].as_object() {
        let v = u["value"].as_f64().unwrap_or(0.0);
        rows.push(json!({"id": "su|util", "title": "Claude subscription",
            "subtitle": "at the last call", "icon": "settings",
            "group": "Now", "accessories": [{"text": format!("{:.0} %", v * 100.0),
                "tone": if v >= 0.9 { "warn" } else if v >= 0.6 { "accent" } else { "ok" }}]}));
    }
    let days = list["usage"]["days"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    for (i, d) in days.iter().enumerate() {
        let (calls, failed) = (
            d["calls"].as_i64().unwrap_or(0),
            d["failed"].as_i64().unwrap_or(0),
        );
        // Failures first; the tokens are one tag.
        let mut chips = Vec::new();
        if failed > 0 {
            chips.push(json!({"text": format!("{failed} failed"), "tone": "warn"}));
        }
        chips.push(json!({"text": format!("{} in \u{b7} {} out", k(d["input"].as_i64().unwrap_or(0)), k(d["output"].as_i64().unwrap_or(0))), "tone": "muted"}));
        rows.push(json!({"id": format!("su|{i}"), "title": provider_name(str_of(d, "provider")),
            "subtitle": format!("{calls} call{}", if calls == 1 { "" } else { "s" }), "icon": "settings",
            "group": crate::panel_ext::day_label(str_of(d, "day"), today), "accessories": chips}));
    }
    rows
}

/// Usage for a Katniss with `ext-ui-4`: it always opens on the summary row ("Now"), whose preview is the metrics.
pub fn usage_rows_ui4(list: &Value, today: &str) -> Vec<Value> {
    let mut rows = usage_rows(list, today);
    if !rows.first().is_some_and(|r| r["id"] == "su|util") {
        rows.insert(
            0,
            json!({"id": "su|util", "title": "Claude subscription",
            "subtitle": "read with the next call", "icon": "settings",
            "group": "Now", "accessories": []}),
        );
    }
    rows
}

/// The tiles on top of Usage (`ext-ui-4` `metrics` block): the Claude subscription reading, today's calls (with a
/// line of the last seven days) and today's failures, all from what `settings_list` already holds.
pub fn usage_metrics(list: &Value, today: &str) -> Value {
    let days = list["usage"]["days"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let on = |day: &str, k: &str| -> i64 {
        days.iter()
            .filter(|d| d["day"] == day)
            .map(|d| d[k].as_i64().unwrap_or(0))
            .sum()
    };
    let mut tiles = Vec::new();
    match list["usage"]["utilization"]["value"].as_f64() {
        Some(v) => tiles.push(
            json!({"label": "Claude subscription", "value": format!("{:.0} %", v * 100.0),
            "tone": if v >= 0.9 { "danger" } else if v >= 0.6 { "warning" } else { "success" },
            "hint": "the busier window"}),
        ),
        None => tiles.push(json!({"label": "Claude subscription", "value": "–",
            "hint": "no reading yet"})),
    }
    let calls = on(today, "calls");
    let mut c = json!({"label": "Calls today", "value": calls.to_string(), "hint": "all agents"});
    if let Ok(t) = chrono::NaiveDate::parse_from_str(today, "%Y-%m-%d") {
        let line: Vec<i64> = (0..7)
            .rev()
            .map(|back| {
                on(
                    &(t - chrono::Duration::days(back))
                        .format("%Y-%m-%d")
                        .to_string(),
                    "calls",
                )
            })
            .collect();
        if line.iter().any(|n| *n > 0) {
            c["sparkline"] = json!(line);
            c["hint"] = json!("last 7 days");
        }
    }
    tiles.push(c);
    let failed = on(today, "failed");
    tiles.push(
        json!({"label": "Failures today", "value": failed.to_string(),
        "tone": if failed > 0 { "danger" } else { "success" },
        "hint": if failed > 0 { "their jobs retry" } else { "every call answered" }}),
    );
    crate::panel_blocks::metrics(tiles)
}

/// The summary row's preview with `ext-ui-4`: the metrics on top, then what the reading means.
pub fn usage_summary_preview(list: &Value, today: &str) -> Value {
    use crate::panel_blocks as b;
    let blocks = vec![
        usage_metrics(list, today),
        b::paragraph("The subscription is the busier of Claude's 5-hour and 7-day windows, read at Katniss's last call. Bulk work (summaries, grouping) waits above the first threshold and everything moves to the backup agent above the second; both are under Agents. Each day's calls by agent are the rows below, the Test button's too."),
    ];
    json!({"type": "markdown", "title": "Usage", "markdown": b::plain(&blocks), "blocks": blocks})
}

/// The `llm_usage.provider` values in words.
fn provider_name(p: &str) -> String {
    match p {
        "claude" => "Claude Code".into(),
        "litellm" => "opencode (its endpoint)".into(),
        "opencode" => "opencode run".into(),
        other => other.into(),
    }
}

pub fn usage_preview(list: &Value, id: &str, today: &str) -> Value {
    if id == "util" {
        let v = list["usage"]["utilization"]["value"]
            .as_f64()
            .unwrap_or(0.0);
        return json!({"type": "markdown", "title": "Claude subscription", "markdown": format!(
            "**{:.0} %** of the busier window was used when Katniss last asked.\n\nBulk work (summaries, grouping) waits above the first threshold and everything moves to the backup agent above the second; both are under Agents.",
            v * 100.0)});
    }
    let d = id
        .parse::<usize>()
        .ok()
        .and_then(|i| list["usage"]["days"].as_array().and_then(|a| a.get(i)));
    match d {
        Some(d) => json!({"type": "markdown", "title": provider_name(str_of(d, "provider")),
            "properties": [
                {"label": "Day", "value": crate::panel_ext::day_label(str_of(d, "day"), today)},
                {"label": "Calls", "value": d["calls"].to_string()},
                {"label": "Failed", "value": d["failed"].to_string(), "tone": if d["failed"].as_i64().unwrap_or(0) > 0 { "warn" } else { "muted" }},
                {"label": "Tokens in", "value": k(d["input"].as_i64().unwrap_or(0))},
                {"label": "Tokens out", "value": k(d["output"].as_i64().unwrap_or(0))}],
            "markdown": "Every model call Katniss made that day through this agent, including the Test button."}),
        None => json!({"type": "markdown", "markdown": "Nothing here."}),
    }
}

/// The rows of one chip, filtered by the typed text.
pub fn rows(list: &Value, chip: &str, text: &str, today: &str) -> Vec<Value> {
    let needle = text.trim().to_lowercase();
    if chip == "usage" {
        return usage_rows(list, today);
    }
    let section = match chip {
        "meetings" => "meetings",
        "integrations" => "integrations",
        _ => "agents",
    };
    list["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|i| str_of(i, "section") == section)
        .filter(|i| {
            needle.is_empty()
                || str_of(i, "label").to_lowercase().contains(&needle)
                || str_of(i, "key").contains(&needle)
        })
        .map(|i| setting_row(i, list))
        .collect()
}

/// A config key (`meetings.delete_old_audio`), a file (`config.toml`) or a path (`~/.config/…`).
fn is_key(w: &str) -> bool {
    if w.starts_with("~/") || w.starts_with('/') && w.len() > 1 && w[1..].contains('/') {
        return true;
    }
    let parts: Vec<&str> = w.split('.').collect();
    parts.len() >= 2
        && w.starts_with(|c: char| c.is_ascii_lowercase())
        && parts.iter().all(|p| {
            p.len() >= 2
                && p.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
        })
}

/// Help on a row (plain text, no Markdown): a config key in it reads as its words ("delete old audio"), other code
/// loses its backticks.
pub fn plain_help(text: &str) -> String {
    text.split('`')
        .enumerate()
        .map(|(i, part)| {
            if i % 2 == 1 && is_key(part) && part.contains('_') && !part.starts_with(['~', '/']) {
                part.rsplit('.').next().unwrap_or(part).replace('_', " ")
            } else {
                part.to_string()
            }
        })
        .collect()
}

/// Help text with every config key, file and path in it as `code` (`meetings.delete_old_audio`, `config.toml`,
/// `~/.config/opencode/opencode.json`), so no raw `snake_case` name reads as a word in a sentence. Text already in
/// backticks stays as it is.
pub fn code_keys(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    let mut in_code = false;
    for (i, word) in text.split(' ').enumerate() {
        if i > 0 {
            out.push(' ');
        }
        let ticks = word.matches('`').count();
        if in_code || ticks > 0 {
            out.push_str(word);
            in_code ^= ticks % 2 == 1;
            continue;
        }
        let lead = word.len() - word.trim_start_matches(['(', '"', '“']).len();
        let core = word[lead..].trim_end_matches(['.', ',', ';', ':', ')', '"', '”', '?', '!']);
        let tail = &word[lead + core.len()..];
        if is_key(core) {
            out.push_str(&format!("{}`{core}`{tail}", &word[..lead]));
        } else {
            out.push_str(word);
        }
    }
    out
}

/// A setting's preview: its value, where it comes from, when it applies.
pub fn preview(list: &Value, key: &str) -> Value {
    let Some(item) = list["items"]
        .as_array()
        .and_then(|a| a.iter().find(|i| i["key"] == key))
    else {
        return json!({"type": "markdown", "markdown": "This setting is gone."});
    };
    let mut props = vec![json!({"label": "Value", "value": show(item), "tone": "accent"})];
    props.push(match str_of(item, "source") {
        "settings.toml" => {
            json!({"label": "From", "value": "Settings (settings.toml)", "tone": "blue",
            "note": format!("without it: {}", match &item["base"] {
                Value::String(s) => choice_label(item, s), other => other.to_string() })})
        }
        "config.toml" => json!({"label": "From", "value": "config.toml"}),
        _ => json!({"label": "From", "value": "The default"}),
    });
    props.push(if restart_needed(item) {
        json!({"label": "Applies", "value": "after katnissd restarts", "tone": "warn"})
    } else if key.starts_with("assistant.") {
        json!({"label": "Applies", "value": "at once"})
    } else {
        json!({"label": "Applies", "value": "from the next job"})
    });
    let mut body = format!("{}\n", code_keys(str_of(item, "help")));
    if key == "assistant.voice" {
        body.push_str("\n**The voices** (deeper first in each kind; clarity is how much a listener caught):\n\n");
        for v in katniss_core::voices::VOICES {
            body.push_str(&format!(
                "- {}: {} Hz, {} % clear, starts in {:.1} s\n",
                v.label,
                v.pitch_hz,
                v.clarity,
                f64::from(v.first_sound_ms) / 1000.0
            ));
        }
    }
    if let Some(a) = agent_of(list, key) {
        body.push_str(&format!(
            "\n**{}** — {}\n",
            if a["ready"] == json!(true) {
                "Ready"
            } else {
                "Not ready"
            },
            str_of(a, "detail")
        ));
        body.push_str("\nPress **Ctrl+T** to test it: one tiny real model call, which is counted under Usage.\n");
    }
    if str_of(item, "key") == "llm.backup" && list["agents"]["backup"].is_null() {
        body.push_str("\nNo backup is set: when the primary fails or is out of budget, background work waits and Ask says why.\n");
    }
    body.push_str("\nSettings never edits `config.toml`. It writes `~/.config/katniss/settings.toml`, which wins key by key.");
    json!({"type": "markdown", "title": title_of(item), "properties": props, "markdown": body})
}

/// The form that changes one setting.
pub fn form(list: &Value, key: &str) -> Value {
    let Some(item) = list["items"]
        .as_array()
        .and_then(|a| a.iter().find(|i| i["key"] == key))
    else {
        return json!({"type": "markdown", "markdown": "This setting is gone."});
    };
    let ty = str_of(item, "ty");
    let current = match &item["value"] {
        Value::Bool(b) => if *b { "on" } else { "off" }.to_string(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    };
    let hint = match ty {
        "float" => "a fraction between 0 and 1, e.g. 0.6 for 60 %",
        "int" => "a whole number",
        _ => "",
    };
    let label = if hint.is_empty() {
        title_of(item)
    } else {
        format!("{} ({hint})", title_of(item))
    };
    let mut field = json!({"id": "value", "label": label, "required": true, "value": current});
    match ty {
        "choice" => {
            field["kind"] = json!("choice");
            field["options"] = item["choices"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|c| json!({"id": c, "label": choice_label(item, c.as_str().unwrap_or(""))}))
                .collect::<Vec<_>>()
                .into();
        }
        "bool" => {
            field["kind"] = json!("choice");
            field["options"] = json!([{"id": "on", "label": "on"}, {"id": "off", "label": "off"}]);
        }
        _ => field["kind"] = json!("text"),
    }
    let help = plain_help(str_of(item, "help"));
    let description = if help.trim().is_empty() {
        "Saved to settings.toml when you press ↵; config.toml is never edited.".to_string()
    } else {
        help
    };
    json!({"type": "form", "title": title_of(item), "description": description, "fields": [field],
           "submit": {"id": "set-save", "label": "Save", "keys": "ctrl+enter"}})
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list() -> Value {
        json!({
            "items": [
                {"key": "llm.primary", "section": "agents", "label": "Primary agent", "help": "h", "ty": "choice",
                 "choices": ["claude-code", "opencode"], "applies": "live", "value": "claude-code",
                 "source": "default", "base": "claude-code"},
                {"key": "llm.backup", "section": "agents", "label": "Backup agent", "help": "h", "ty": "choice",
                 "choices": ["opencode", "claude-code", "none"], "applies": "live", "value": "opencode",
                 "source": "settings.toml", "base": "opencode"},
                {"key": "llm.bulk_max_utilization", "section": "agents", "label": "Bulk waits above", "help": "h",
                 "ty": "float", "choices": [], "applies": "live", "value": 0.6, "source": "config.toml", "base": 0.6},
                {"key": "worklog.idle_stop_minutes", "section": "meetings", "label": "Idle stop", "help": "h", "ty": "int",
                 "choices": [], "applies": "restart", "value": 15, "source": "default", "base": 15},
                {"key": "llm.enabled", "section": "agents", "label": "Background understanding", "help": "h", "ty": "bool",
                 "choices": [], "applies": "live", "value": true, "source": "default", "base": true}],
            "agents": {"primary": {"kind": "claude-code", "ready": true, "detail": "claude -p"},
                       "backup": {"kind": "opencode", "ready": false, "detail": "no provider"}},
            "usage": {"days": [{"day": "2026-11-25", "provider": "claude", "calls": 12, "failed": 1, "input": 120000, "output": 4000}],
                      "utilization": {"value": 0.17, "at": 1}}
        })
    }

    #[test]
    fn katnisss_voice_is_shown_by_its_name_and_can_be_heard() {
        let list = json!({"items": [
            {"key": "assistant.voice", "section": "agents", "label": "Katniss's voice", "help": "h", "ty": "choice",
             "choices": ["supertonic-4", "pocket-vera"], "choice_labels": ["Supertonic, low and even", "Pocket, Vera"],
             "applies": "live", "value": "pocket-vera", "source": "settings.toml", "base": "supertonic-4"}],
            "agents": {"primary": {}, "backup": null}});
        let row = setting_row(&list["items"][0], &list);
        assert_eq!(row["group"], "Voice");
        assert_eq!(row["accessories"][0]["text"], "Pocket, Vera");
        assert!(row["actions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["id"] == "test" && a["keys"] == "ctrl+t"));
        let f = form(&list, "assistant.voice");
        assert_eq!(
            f["fields"][0]["value"], "pocket-vera",
            "the form keeps the id"
        );
        assert_eq!(
            f["fields"][0]["options"][0]["label"],
            "Supertonic, low and even"
        );
        let p = preview(&list, "assistant.voice");
        let props = p["properties"].as_array().unwrap();
        assert_eq!(props[0]["value"], "Pocket, Vera");
        assert!(props[1]["note"]
            .as_str()
            .unwrap()
            .contains("Supertonic, low and even"));
        assert_eq!(props[2]["value"], "at once");
        assert!(p["markdown"]
            .as_str()
            .unwrap()
            .contains("Supertonic (backup, works without the GPU)"));
    }

    #[test]
    fn rows_show_the_value_the_source_and_whether_the_agent_is_ready() {
        let l = list();
        let r = rows(&l, "agents", "", "2026-11-25");
        assert_eq!(r.len(), 4, "meeting keys belong to the other chip");
        assert_eq!(r[0]["id"], "s|llm.primary");
        assert_eq!(r[0]["accessories"][0]["text"], "claude-code");
        assert!(r[0]["actions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["id"] == "test"));
        // The backup is changed here (the preview says so), not ready (its second tag), and can be reset.
        let texts: Vec<&str> = r[1]["accessories"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a["text"].as_str().unwrap())
            .collect();
        assert_eq!(texts, ["opencode", "Not ready"]);
        assert_eq!(r[1]["accessories"][1]["tone"], "warn");
        assert_eq!(r[1]["keywords"], json!(["llm.backup"]));
        let ids: Vec<&str> = r[1]["actions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, ["edit", "test", "reset"]);
        // A fraction reads as a percent; a bool as On (accent) or Off.
        assert_eq!(r[2]["accessories"][0]["text"], "60 %");
        assert_eq!(
            r[3]["accessories"][0],
            json!({"text": "On", "tone": "accent"})
        );
        let m = rows(&l, "meetings", "", "2026-11-25");
        assert_eq!(m.len(), 1);
        assert!(m[0]["accessories"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["text"] == "After restart" && a["tone"] == "warn"));
        assert_eq!(rows(&l, "agents", "backup", "x").len(), 1, "typing filters");
    }

    #[test]
    fn every_setting_row_has_a_title_and_a_capsule_that_leaves_it_room() {
        // Every key Settings can change, as `settings_list` sends it, with the long path the Claude account really has.
        let items: Vec<Value> = katniss_core::settings::KEYS
            .iter()
            .map(|k| {
                let value = match k.path {
                    "llm.claude_config_dir" => {
                        json!("~/.local/state/omarchy/agents/accounts/claude/personal-team-2")
                    }
                    "jira.jql" => json!("assignee = currentUser() AND sprint in openSprints() ORDER BY rank"),
                    _ => json!("x"),
                };
                json!({"key": k.path, "section": k.section, "label": k.label, "help": k.help, "ty": "text",
                       "choices": [], "applies": "live", "value": value, "source": "default", "base": value})
            })
            .collect();
        let list = json!({"items": items, "agents": {"primary": {"ready": true, "detail": "d"}}});
        let mut seen = 0;
        for chip in ["agents", "integrations", "meetings"] {
            for r in rows(&list, chip, "", "2026-11-25") {
                seen += 1;
                let title = r["title"].as_str().unwrap_or("");
                assert!(!title.trim().is_empty(), "a row without a title: {r}");
                let cap = r["accessories"][0]["text"].as_str().unwrap();
                assert!(cap.chars().count() <= 24, "{cap:?} crowds out {title:?}");
                assert!(r["accessories"].as_array().unwrap().len() <= 2, "{r}");
                // Help in a sentence never shows a raw config key.
                let help = preview(&list, r["id"].as_str().unwrap().trim_start_matches("s|"))
                    ["markdown"]
                    .clone();
                for word in help.as_str().unwrap().split_whitespace() {
                    let bare = word.trim_matches(|c: char| !c.is_alphanumeric() && c != '`');
                    assert!(
                        bare.starts_with('`') || !(bare.contains('_') && bare.contains('.')),
                        "{bare:?} in {help}"
                    );
                }
            }
        }
        assert_eq!(
            seen,
            katniss_core::settings::KEYS.len(),
            "every key is on a chip"
        );
        let claude = rows(&list, "agents", "", "x")
            .into_iter()
            .find(|r| r["id"] == "s|llm.claude_config_dir")
            .unwrap();
        assert_eq!(claude["title"], "Claude account directory");
        assert_eq!(claude["accessories"][0]["text"], "…/personal-team-2");
        // The preview keeps the whole value.
        assert_eq!(
            preview(&list, "llm.claude_config_dir")["properties"][0]["value"],
            "~/.local/state/omarchy/agents/accounts/claude/personal-team-2"
        );
        // A key without a label still gets a name.
        let bare = json!({"key": "worklog.idle_stop_minutes", "label": "", "value": 1});
        assert_eq!(title_of(&bare), "Idle stop minutes");
    }

    #[test]
    fn keys_files_and_paths_in_help_are_code() {
        assert_eq!(
            plain_help("Deleted only if `meetings.delete_old_audio` is on in config.toml. Run `katniss gmail connect`."),
            "Deleted only if delete old audio is on in config.toml. Run katniss gmail connect."
        );
        assert_eq!(
            code_keys("Deleted only if meetings.delete_old_audio is on."),
            "Deleted only if `meetings.delete_old_audio` is on."
        );
        assert_eq!(
            code_keys("A provider from ~/.config/opencode/opencode.json, e.g. acme-litellm."),
            "A provider from `~/.config/opencode/opencode.json`, e.g. acme-litellm."
        );
        assert_eq!(code_keys("Edit (config.toml)"), "Edit (`config.toml`)");
        // Already code, numbers and ordinary words stay.
        for same in [
            "Sign in: `katniss gmail connect`.",
            "e.g. 0.6 for 60 %",
            "Answers first. claude-code is fine.",
            "`a.b c.d` stays",
        ] {
            assert_eq!(code_keys(same), same);
        }
    }

    #[test]
    fn the_form_offers_the_choices_and_a_bool_as_on_off() {
        let l = list();
        let f = form(&l, "llm.backup");
        assert_eq!(f["fields"][0]["kind"], "choice");
        assert_eq!(f["fields"][0]["options"].as_array().unwrap().len(), 3);
        assert_eq!(f["fields"][0]["value"], "opencode");
        let b = form(&l, "llm.enabled");
        assert_eq!(b["fields"][0]["value"], "on");
        assert_eq!(b["fields"][0]["options"][1]["id"], "off");
        assert_eq!(
            form(&l, "llm.bulk_max_utilization")["fields"][0]["kind"],
            "text"
        );
        assert_eq!(f["submit"]["id"], "set-save");
    }

    #[test]
    fn the_preview_says_where_a_value_comes_from_and_when_it_applies() {
        let l = list();
        let p = preview(&l, "llm.backup");
        assert_eq!(p["properties"][1]["value"], "Settings (settings.toml)");
        assert_eq!(p["properties"][2]["value"], "from the next job");
        assert!(p["markdown"].as_str().unwrap().contains("Not ready"));
        let r = preview(&l, "worklog.idle_stop_minutes");
        assert_eq!(r["properties"][2]["tone"], "warn");
    }

    #[test]
    fn usage_metrics_are_the_subscription_todays_calls_and_failures() {
        let list = json!({"usage": {"days": [
            {"day": "2026-11-25", "provider": "claude", "calls": 12, "failed": 1},
            {"day": "2026-11-25", "provider": "litellm", "calls": 3, "failed": 0},
            {"day": "2026-11-23", "provider": "claude", "calls": 5, "failed": 0}],
            "utilization": {"value": 0.62, "at": 1}}});
        let m = usage_metrics(&list, "2026-11-25");
        assert_eq!(m["type"], "metrics");
        let items = m["items"].as_array().unwrap();
        assert_eq!(items.len(), 3);
        assert_eq!(
            (items[0]["value"].clone(), items[0]["tone"].clone()),
            (json!("62 %"), json!("warning"))
        );
        assert_eq!(items[1]["value"], "15");
        assert_eq!(items[1]["sparkline"], json!([0, 0, 0, 0, 5, 0, 15]));
        assert_eq!(
            (items[2]["value"].clone(), items[2]["tone"].clone()),
            (json!("1"), json!("danger"))
        );
        // Nothing recorded: no reading, zero calls, no line.
        let m = usage_metrics(&json!({"usage": {"days": []}}), "2026-11-25");
        assert_eq!(m["items"][0]["value"], "–");
        assert_eq!(m["items"][1]["value"], "0");
        assert!(m["items"][1]["sparkline"].is_null());
        assert_eq!(m["items"][2]["tone"], "success");
        // The summary preview puts them on top.
        let p = usage_summary_preview(&list, "2026-11-25");
        assert_eq!(p["blocks"][0]["type"], "metrics");
        assert_eq!(p["blocks"][1]["type"], "paragraph");
    }

    #[test]
    fn with_ext_ui_4_usage_always_opens_on_its_summary_and_without_it_nothing_changes() {
        let l = list();
        assert_eq!(
            usage_rows_ui4(&l, "2026-11-25"),
            usage_rows(&l, "2026-11-25")
        );
        let none = json!({"usage": {"days": [{"day": "2026-11-25", "provider": "claude", "calls": 1, "failed": 0}]}});
        assert_eq!(usage_rows(&none, "2026-11-25")[0]["id"], "su|0");
        let r = usage_rows_ui4(&none, "2026-11-25");
        assert_eq!(
            (r[0]["id"].clone(), r[0]["group"].clone()),
            (json!("su|util"), json!("Now"))
        );
        assert_eq!(r.len(), 2);
        // The plain preview of the reading is what an older Katniss still gets.
        assert!(usage_preview(&l, "util", "2026-11-25")["blocks"].is_null());
    }

    #[test]
    fn usage_lists_the_subscription_reading_and_the_days() {
        let l = list();
        let u = usage_rows(&l, "2026-11-25");
        assert_eq!(u[0]["accessories"][0]["text"], "17 %");
        assert_eq!(u[1]["title"], "Claude Code");
        assert_eq!(u[1]["group"], "Today");
        let chips: Vec<&str> = u[1]["accessories"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a["text"].as_str().unwrap())
            .collect();
        assert_eq!(chips, ["1 failed", "120 k in \u{b7} 4 k out"]);
        assert_eq!(
            usage_preview(&l, "0", "2026-11-25")["properties"][1]["value"],
            "12"
        );
    }
}
