//! Cards: what she shows, drawn from the data (PLAN A21.3, D55 (2)). Her reply's screen part (after `---`) is kept as
//! written: Markdown, plus fenced blocks the host resolves itself:
//!
//! ````text
//! ```results
//! from: jira_search            (a tool call of this turn; the latest of that name)
//! title: 7 open in this sprint
//! columns: key, summary, status, due
//! where: status != Done
//! sort: due
//! limit: 20
//! ```
//! ```suggestions
//! Only the overdue ones
//! Sort them by priority
//! ```
//! ````
//!
//! The rows come from that tool's result, never retyped by the model: real, current, cheap in output tokens. `where`,
//! `sort` and `limit` are a small closed grammar evaluated here. A block naming a call that didn't happen, or no rows,
//! falls back to the Markdown around it (never an error on screen). Pure: the screen text and the turn's tool results in,
//! blocks out (`results`, `markdown`, `suggestions`). Filter and sort later (`card_filter`, `card_sort`) re-run the same
//! grammar on the rows kept, with no model.

use serde_json::{json, Map, Value};

/// At most this many rows are shown ("Showing 50 of 212").
pub const MAX_ROWS: usize = 50;

/// One tool call of the turn and what it answered (its name without the MCP prefix).
#[derive(Debug, Clone)]
pub struct ToolOut {
    pub name: String,
    pub value: Value,
}

/// A tool's answer as JSON: the structured result, or the JSON in its text.
pub fn parse_result(text: &str) -> Value {
    let t = text.trim();
    serde_json::from_str::<Value>(t).unwrap_or_else(|_| json!({"text": t}))
}

/// The rows of a tool's answer: itself when it is a list of objects, else its largest list of objects (two levels deep).
pub fn rows_of(v: &Value) -> Vec<Value> {
    fn objs(a: &[Value]) -> bool {
        !a.is_empty() && a.iter().all(Value::is_object)
    }
    if let Some(a) = v.as_array().filter(|a| objs(a)) {
        return a.clone();
    }
    let mut best: Vec<Value> = Vec::new();
    let mut look = |x: &Value| {
        if let Some(a) = x.as_array().filter(|a| objs(a)) {
            if a.len() > best.len() {
                best = a.clone();
            }
        }
    };
    if let Some(o) = v.as_object() {
        for x in o.values() {
            look(x);
            if let Some(inner) = x.as_object() {
                for y in inner.values() {
                    look(y);
                }
            }
        }
    }
    best
}

/// A field of a row as text: strings as they are, numbers, `{name}` / `{display_name}` objects by their name.
pub fn cell(row: &Value, field: &str) -> String {
    // The usual other names of a field ("id" of a todo is "todo"; "title" is "text" or "summary").
    let alias: &[&str] = match field {
        "id" => &["todo", "key", "number"],
        "title" => &["text", "summary", "name"],
        "text" => &["summary", "title"],
        "summary" => &["title", "text"],
        "status" => &["state"],
        "state" => &["status"],
        _ => &[],
    };
    let v = row
        .get(field)
        .or_else(|| alias.iter().find_map(|a| row.get(*a)))
        .or_else(|| {
            // "status" may be "status_name", "due" may be "due_date": the first field that starts with it.
            row.as_object()
                .and_then(|o| o.iter().find(|(k, _)| k.starts_with(field)).map(|(_, v)| v))
        });
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => {
            if *b {
                "yes".into()
            } else {
                "no".into()
            }
        }
        Some(Value::Object(o)) => ["name", "display_name", "displayName", "title", "value"]
            .iter()
            .find_map(|k| o.get(*k).and_then(Value::as_str))
            .unwrap_or("")
            .to_string(),
        Some(Value::Array(a)) => a
            .iter()
            .map(|x| {
                x.as_str()
                    .map(str::to_string)
                    .unwrap_or_else(|| cell(&json!({"v": x}), "v"))
            })
            .collect::<Vec<_>>()
            .join(", "),
        _ => String::new(),
    }
}

/// The columns to show when none were named: the fields people read first, at most four.
fn default_columns(row: &Value) -> Vec<String> {
    let prefer = [
        "key",
        "number",
        "title",
        "summary",
        "text",
        "name",
        "status",
        "state",
        "due",
        "user_name",
        "channel_name",
        "updated",
        "when",
    ];
    let mut out: Vec<String> = prefer
        .iter()
        .filter(|k| row.get(**k).is_some_and(|v| !v.is_null()))
        .map(|k| k.to_string())
        .take(4)
        .collect();
    if out.is_empty() {
        if let Some(o) = row.as_object() {
            out = o.keys().take(4).cloned().collect();
        }
    }
    out
}

/// What a row is, when the daemon knows that kind of thing (for its glyph, its actions and "the third one").
pub fn entity_of(row: &Value) -> Option<Value> {
    if let Some(k) = row.get("key").and_then(Value::as_str) {
        if katniss_core::resolve::jira_key_in(k).as_deref() == Some(k) {
            return Some(json!({"kind": "jira", "id": k}));
        }
    }
    if let (Some(c), Some(ts)) = (
        row.get("channel_id")
            .or_else(|| row.get("channel"))
            .and_then(Value::as_str),
        row.get("ts").and_then(Value::as_str),
    ) {
        return Some(json!({"kind": "slack", "id": format!("{c}:{ts}")}));
    }
    if let Some(t) = row
        .get("threadId")
        .or_else(|| row.get("thread"))
        .and_then(Value::as_str)
    {
        return Some(json!({"kind": "t3_thread", "id": t}));
    }
    if let Some(n) = row.get("number").and_then(Value::as_i64) {
        if row
            .get("url")
            .and_then(Value::as_str)
            .is_some_and(|u| u.contains("/pull/"))
        {
            return Some(json!({"kind": "pr", "id": n.to_string()}));
        }
    }
    if let Some(id) = row
        .get("todo")
        .or_else(|| row.get("id"))
        .and_then(Value::as_i64)
    {
        if row.get("text").is_some() && row.get("status").is_some() {
            return Some(json!({"kind": "todo", "id": id.to_string()}));
        }
    }
    None
}

/// A condition of `where`: `field op value`, op one of `=`, `!=`, `<`, `>`, `~` (contains), `!~`.
#[derive(Debug, Clone, PartialEq)]
pub struct Cond {
    pub field: String,
    pub op: String,
    pub value: String,
}

pub fn parse_where(text: &str) -> Vec<Cond> {
    text.split(" and ")
        .filter_map(|part| {
            let p = part.trim();
            for op in ["!=", "!~", "<=", ">=", "=", "~", "<", ">"] {
                if let Some(i) = p.find(op) {
                    let field = p[..i].trim().to_lowercase();
                    let value = p[i + op.len()..]
                        .trim()
                        .trim_matches(['"', '\''])
                        .to_string();
                    if !field.is_empty() && !value.is_empty() {
                        return Some(Cond {
                            field,
                            op: op.into(),
                            value,
                        });
                    }
                }
            }
            None
        })
        .collect()
}

fn num(s: &str) -> Option<f64> {
    s.trim().parse::<f64>().ok()
}

fn holds(row: &Value, c: &Cond) -> bool {
    // Jira's statuses are many ("Done in Prod", "QA"): "status != Done" also reads the status's category when the row has
    // one (real use, 2026-11-29: finished issues stayed in a table filtered that way).
    if c.field == "status"
        && ["done", "to do", "in progress", "new", "indeterminate"]
            .contains(&c.value.to_lowercase().as_str())
    {
        let cat = ["status_category", "statusCategory", "status_cat"]
            .iter()
            .map(|k| cell(row, k).to_lowercase())
            .find(|x| !x.is_empty());
        if let Some(cat) = cat {
            let want = match c.value.to_lowercase().as_str() {
                "done" => "done",
                "to do" | "new" => "new",
                _ => "indeterminate",
            };
            let is = cat == want
                || cat.replace(' ', "") == want
                || (want == "new" && cat == "to do")
                || (want == "indeterminate" && cat == "in progress");
            return match c.op.as_str() {
                "=" | "~" => is,
                "!=" | "!~" => !is,
                _ => is,
            };
        }
    }
    let v = cell(row, &c.field);
    let (a, b) = (v.to_lowercase(), c.value.to_lowercase());
    match c.op.as_str() {
        "=" => a == b,
        "!=" => a != b,
        "~" => a.contains(&b),
        "!~" => !a.contains(&b),
        op => match (num(&v), num(&c.value)) {
            (Some(x), Some(y)) => match op {
                "<" => x < y,
                ">" => x > y,
                "<=" => x <= y,
                _ => x >= y,
            },
            // Dates and keys compare as text (ISO dates sort that way).
            _ => match op {
                "<" => a < b,
                ">" => a > b,
                "<=" => a <= b,
                _ => a >= b,
            },
        },
    }
}

/// `sort: due` or `sort: priority desc`.
pub fn parse_sort(text: &str) -> Option<(String, bool)> {
    let mut w = text.split_whitespace();
    let f = w.next()?.trim_end_matches(',').to_lowercase();
    let desc = matches!(w.next(), Some("desc" | "descending" | "down"));
    Some((f, desc))
}

fn priority_rank(s: &str) -> Option<i64> {
    Some(match s.to_lowercase().as_str() {
        "highest" | "blocker" | "critical" => 0,
        "high" => 1,
        "medium" => 2,
        "low" => 3,
        "lowest" => 4,
        _ => return None,
    })
}

/// Where a status stands in the work: in progress first, then to do, done last (real use, 2026-11-29: `sort: status`
/// put "Done" first, alphabetically, and ten finished issues hid the three she spoke of).
fn status_rank(row: &Value) -> i64 {
    let cat = ["status_category", "statusCategory", "status_cat"]
        .iter()
        .map(|k| cell(row, k).to_lowercase())
        .find(|x| !x.is_empty())
        .unwrap_or_else(|| cell(row, "status").to_lowercase());
    match cat.as_str() {
        "indeterminate" | "in progress" | "in review" | "review" | "qa" | "doing" | "active" => 0,
        "new" | "to do" | "todo" | "open" | "backlog" | "pending" | "snoozed" => 1,
        "done" | "closed" | "resolved" | "finished" | "cancelled" | "canceled" => 2,
        s if s.starts_with("done") || s.starts_with("closed") => 2,
        _ => 0,
    }
}

/// Rows filtered by `conds` and sorted by `sort` (empty values last), the grammar of a `results` block.
pub fn apply(rows: &[Value], conds: &[Cond], sort: Option<&(String, bool)>) -> Vec<Value> {
    let mut out: Vec<Value> = rows
        .iter()
        .filter(|r| conds.iter().all(|c| holds(r, c)))
        .cloned()
        .collect();
    if let Some((f, desc)) = sort {
        out.sort_by(|x, y| {
            if f == "status" {
                let o = status_rank(x).cmp(&status_rank(y));
                if o != std::cmp::Ordering::Equal {
                    return if *desc { o.reverse() } else { o };
                }
            }
            let (a, b) = (cell(x, f), cell(y, f));
            let ord = match (a.is_empty(), b.is_empty()) {
                (true, false) => return std::cmp::Ordering::Greater,
                (false, true) => return std::cmp::Ordering::Less,
                _ => match (num(&a), num(&b), priority_rank(&a), priority_rank(&b)) {
                    (Some(p), Some(q), _, _) => {
                        p.partial_cmp(&q).unwrap_or(std::cmp::Ordering::Equal)
                    }
                    (_, _, Some(p), Some(q)) => p.cmp(&q),
                    _ => a.to_lowercase().cmp(&b.to_lowercase()),
                },
            };
            if *desc {
                ord.reverse()
            } else {
                ord
            }
        });
    }
    out
}

/// A row read aloud: its cells in column order, joined ("AD-2320, Fix login redirect, In review, due 2026-12-01").
pub fn said_of(row: &Value, columns: &[String]) -> String {
    columns
        .iter()
        .map(|c| {
            let v = cell(row, c);
            if c.starts_with("due") && !v.is_empty() {
                format!("due {v}")
            } else {
                v
            }
        })
        .filter(|v| !v.is_empty())
        .collect::<Vec<_>>()
        .join(", ")
}

/// The block for some rows: cells, entity refs, spoken lines, counts.
pub fn results_block(
    from: &str,
    title: &str,
    columns: &[String],
    all: &[Value],
    shown: &[Value],
    meta: Value,
) -> Value {
    let rows: Vec<Value> = shown
        .iter()
        .take(MAX_ROWS)
        .map(|r| {
            json!({"cells": columns.iter().map(|c| cell(r, c)).collect::<Vec<_>>(), "entity": entity_of(r),
                   "said": said_of(r, columns)})
        })
        .collect();
    let mut b = json!({"type": "results", "from": from, "title": title, "columns": columns, "rows": rows,
                       "total": all.len(), "matched": shown.len()});
    if let Value::Object(m) = meta {
        for (k, v) in m {
            b[k] = v;
        }
    }
    b
}

fn fields(body: &str) -> Map<String, Value> {
    let mut m = Map::new();
    for line in body.lines() {
        if let Some((k, v)) = line.split_once(':') {
            m.insert(k.trim().to_lowercase(), json!(v.trim()));
        }
    }
    m
}

/// A `results` fence resolved against the turn's tool results; `None` falls back to its Markdown. A read tool the turn
/// didn't call (she answered from what she knew up front) is fetched by the host with `fetch`: still the data, not her
/// words (spike C1, 2026-11-29: 2 of 6 blocks named such a tool).
fn resolve(body: &str, outs: &[ToolOut], fetch: &dyn Fn(&str) -> Option<Value>) -> Option<Value> {
    let f = fields(body);
    let from = f.get("from")?.as_str()?.trim();
    let from = from.trim_start_matches("mcp__katniss__");
    let value = match outs
        .iter()
        .rev()
        .find(|o| o.name == from || o.name.ends_with(&format!("__{from}")))
    {
        Some(out) => out.value.clone(),
        None => fetch(from)?,
    };
    let all = rows_of(&value);
    if all.is_empty() {
        return None;
    }
    let columns: Vec<String> = match f.get("columns").and_then(Value::as_str) {
        Some(c) => c
            .split(',')
            .map(|x| x.trim().to_string())
            .filter(|x| !x.is_empty())
            .collect(),
        None => default_columns(&all[0]),
    };
    // A column no row has is a mistyped name: the block falls back rather than show an empty column. A field the rows
    // have but leave empty (no todo has a due date) is only left out (real use, 2026-11-29: "show me my todos" lost
    // its card to an empty "due").
    let has_key = |c: &str| {
        all.iter()
            .any(|r| r.as_object().is_some_and(|o| o.contains_key(c)))
    };
    let mut columns = columns;
    if columns
        .iter()
        .any(|c| all.iter().all(|r| cell(r, c).is_empty()) && !has_key(c))
    {
        return None;
    }
    columns.retain(|c| all.iter().any(|r| !cell(r, c).is_empty()));
    if columns.is_empty() {
        return None;
    }
    // No `where` over work that is partly finished: the open part, the finished hidden and counted ("4 of 35 ·
    // filtered"). Real use, 2026-11-29: "what's assigned to me" drew 31 finished issues while she said "four".
    let mut where_ = f.get("where").and_then(Value::as_str).map(str::to_string);
    if where_.is_none() {
        let done = all
            .iter()
            .filter(|r| status_rank(r) == 2 && !cell(r, "status").is_empty())
            .count();
        if done > 0 && done < all.len() {
            where_ = Some("status != Done".into());
        }
    }
    let conds = where_.as_deref().map(parse_where).unwrap_or_default();
    let sort = f.get("sort").and_then(Value::as_str).and_then(parse_sort);
    let mut shown = apply(&all, &conds, sort.as_ref());
    if let Some(n) = f
        .get("limit")
        .and_then(Value::as_str)
        .and_then(|l| l.trim().parse::<usize>().ok())
    {
        shown.truncate(n.clamp(1, MAX_ROWS));
    }
    let title = f
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    Some(results_block(
        from,
        &title,
        &columns,
        &all,
        &shown,
        json!({"where": where_, "sort": f.get("sort"), "base": all}),
    ))
}

/// Her screen part as blocks: Markdown chunks, `results` resolved from this turn's tools, `suggestions`.
#[cfg(test)]
pub fn build(screen: &str, outs: &[ToolOut]) -> Vec<Value> {
    build_with(screen, outs, &|_| None)
}

/// As [`build`], with a way to fetch a read tool the turn didn't call.
pub fn build_with(
    screen: &str,
    outs: &[ToolOut],
    fetch: &dyn Fn(&str) -> Option<Value>,
) -> Vec<Value> {
    let mut blocks: Vec<Value> = Vec::new();
    let mut md: Vec<String> = Vec::new();
    let mut fence: Option<(String, Vec<&str>)> = None;
    let flush = |md: &mut Vec<String>, blocks: &mut Vec<Value>| {
        let t = md.join("\n").trim().to_string();
        if !t.is_empty() {
            blocks.push(json!({"type": "markdown", "text": t}));
        }
        md.clear();
    };
    for line in screen.lines() {
        if let Some((kind, body)) = fence.as_mut() {
            if line.trim_start().starts_with("```") {
                let text = body.join("\n");
                match kind.as_str() {
                    "results" => match resolve(&text, outs, fetch) {
                        Some(b) => {
                            flush(&mut md, &mut blocks);
                            blocks.push(b);
                        }
                        None => {
                            // Falls back to what she wrote: the title as a line, if any.
                            if let Some(t) = fields(&text).get("title").and_then(Value::as_str) {
                                md.push(t.to_string());
                            }
                        }
                    },
                    _ => {
                        let items: Vec<String> = body
                            .iter()
                            .map(|l| l.trim().trim_start_matches(['-', '*']).trim().to_string())
                            .filter(|l| !l.is_empty())
                            .take(3)
                            .collect();
                        if !items.is_empty() {
                            flush(&mut md, &mut blocks);
                            blocks.push(json!({"type": "suggestions", "items": items}));
                        }
                    }
                }
                fence = None;
            } else {
                body.push(line);
            }
            continue;
        }
        let t = line.trim_start();
        if let Some(kind) = t.strip_prefix("```") {
            let kind = kind.trim();
            if kind == "results" || kind == "suggestions" {
                fence = Some((kind.to_string(), Vec::new()));
                continue;
            }
        }
        md.push(line.to_string());
    }
    if let Some((_, body)) = fence {
        md.extend(body.into_iter().map(str::to_string));
    }
    flush(&mut md, &mut blocks);
    if let Some(card) = routine_card(outs).or_else(|| routines_card(outs)) {
        // Before her suggestions, after her words.
        let at = blocks
            .iter()
            .position(|b| b["type"] == "suggestions")
            .unwrap_or(blocks.len());
        blocks.insert(at, card);
    }
    blocks
}

/// Every routine in a line (the canvas's 2D, "what did my routines do?"): drawn from the turn's last `routine list`.
pub fn routines_card(outs: &[ToolOut]) -> Option<Value> {
    let v = outs
        .iter()
        .rev()
        .find(|o| o.name == "routine" && o.value["routines"].is_array())
        .map(|o| &o.value)?;
    let rows: Vec<Value> = v["routines"]
        .as_array()?
        .iter()
        .map(|r| {
            let ev = &r["today"]["events"];
            let n = |k: &str| ev[k].as_i64().unwrap_or(0);
            let mut did: Vec<String> = Vec::new();
            for (k, word) in [("acted", "done"), ("drafted", "drafted"), ("asked", "asked"), ("handed", "handed on"), ("passed", "let pass")] {
                if n(k) > 0 {
                    did.push(format!("{} {word}", n(k)));
                }
            }
            let waiting = r["waiting"].as_array().map_or(0, Vec::len);
            json!({"name": r["name"], "state": r["state"], "trigger": r["trigger"],
                   "today": if did.is_empty() { "Nothing yet today".to_string() } else { did.join(" · ") },
                   "waiting": waiting})
        })
        .collect();
    if rows.is_empty() {
        return None;
    }
    Some(
        json!({"type": "routines", "rows": rows, "requests": v["requests_today"],
                "buttons": [{"label": "Open Routines", "say": "Show my routines in the panel"}]}),
    )
}

/// A routine's card (A26, the canvas's 1A–1D), drawn from the turn's last `routine` call that returned one: what it
/// watches or when it runs, its rules, what it does alone, asks first and never, its hours and cost, what waits, a
/// failed check; and the next step as buttons (each a request to her, said in words).
pub fn routine_card(outs: &[ToolOut]) -> Option<Value> {
    let r = outs
        .iter()
        .rev()
        .find(|o| o.name == "routine" && o.value["card"].is_object())
        .map(|o| &o.value)?;
    // Its state as the turn left it: a later call (start, pause) may have changed it.
    let state_now = outs
        .iter()
        .rev()
        .filter(|o| o.name == "routine" && o.value["routine"] == r["routine"])
        .find_map(|o| o.value["state"].as_str())
        .unwrap_or_else(|| r["state"].as_str().unwrap_or("draft"));
    let c = &r["card"];
    let words = |k: &str| -> Vec<String> {
        c[k].as_array()
            .into_iter()
            .flatten()
            .filter_map(|x| {
                x.as_str().map(str::to_string).or_else(|| {
                    let t = x["tool"].as_str()?.replace('_', " ");
                    Some(
                        match x["when"].as_str().map(str::trim).filter(|w| !w.is_empty()) {
                            Some(w) => format!("{t}: {w}"),
                            None => t,
                        },
                    )
                })
            })
            .collect()
    };
    let name = r["name"].as_str().unwrap_or("Routine").to_string();
    let state = state_now;
    let mut rows: Vec<Value> = vec![json!([
        if c["trigger"]["kind"] == "source" {
            "Watches"
        } else {
            "When"
        },
        match c["trigger"]["where"].as_str().filter(|w| !w.is_empty()) {
            Some(w) => format!("{} · {w}", r["trigger"].as_str().unwrap_or("")),
            None => r["trigger"].as_str().unwrap_or("").to_string(),
        }
    ])];
    for (label, key) in [
        ("On its own", "on_its_own"),
        ("Asks first", "asks_first"),
        ("Never", "never"),
    ] {
        let w = words(key);
        rows.push(json!([
            label,
            if w.is_empty() {
                "Nothing".to_string()
            } else {
                w.join("; ")
            }
        ]));
    }
    let h = &c["hours"];
    rows.push(json!([
        "Runs",
        if h.is_null() {
            "Whenever the laptop is awake".to_string()
        } else {
            format!(
                "{} to {}, while the laptop is awake",
                h["from"].as_str().unwrap_or(""),
                h["to"].as_str().unwrap_or("")
            )
        }
    ]));
    let digest = words("digest");
    let each_run = if c["trigger"]["kind"] == "schedule" {
        "Each time it runs, and when it needs you"
    } else {
        "When it needs you"
    };
    rows.push(json!([
        "Tells you",
        if digest.is_empty() {
            each_run.to_string()
        } else {
            format!("{each_run}; a digest at {}", digest.join(" and "))
        }
    ]));
    // When it ends by itself ("for the rest of the day"): the daemon says it in words.
    if let Some(u) = r["until"].as_str() {
        rows.push(json!([
            if state_now == "ended" {
                "Ended"
            } else {
                "Ends"
            },
            u
        ]));
    }
    rows.push(json!([
        "Costs",
        format!(
            "At most {} requests a day",
            c["daily_requests"].as_i64().unwrap_or(50)
        )
    ]));
    // What waits for the person (the canvas's 2B and 2C): a question with what it found, what it would do and its
    // choices; a draft whole, with Send and Drop. Every button is words to her, who passes them on.
    let waiting: Vec<Value> = r["waiting"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|w| {
            let d = &w["detail"];
            let n = w["event"].as_i64().unwrap_or(0);
            let text = |k: &str| d[k].as_str().filter(|s| !s.trim().is_empty()).map(str::to_string);
            if w["kind"] == "drafted" {
                json!({"kind": "draft", "title": w["title"], "text": text("preview"),
                       "buttons": [{"label": "Send it", "say": format!("Send {name}'s draft {n}")},
                                   {"label": "Drop it", "say": format!("Drop {name}'s draft {n}")}]})
            } else {
                let mut b: Vec<Value> = d["choices"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .take(3)
                    .map(|c| json!({"label": c, "say": format!("Answer {name}'s question {n}: {c}")}))
                    .collect();
                b.push(json!({"label": "And next time too", "say":
                    format!("Answer {name}'s question {n} as it would, and do the same next time")}));
                json!({"kind": "question", "title": w["title"], "context": text("context"), "would": text("would"),
                       "buttons": b})
            }
        })
        .collect();
    let problems: Vec<String> =
        if r["check"]["ok"] == json!(false) && r["check"]["current"] == json!(true) {
            r["check"]["result"]["problems"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|p| p.as_str().map(str::to_string))
                .collect()
        } else {
            Vec::new()
        };
    let (word, buttons): (&str, Vec<Value>) = match state {
        "live" => (
            "live",
            vec![json!({"label": "Show its log", "say": format!("Show me what {name} did")})],
        ),
        "checking" => ("checking", Vec::new()),
        "paused" => (
            "paused",
            vec![json!({"label": "Resume it", "say": format!("Resume {name}")})],
        ),
        "removed" => ("removed", Vec::new()),
        "ended" => (
            "ended",
            vec![
                json!({"label": "Run it again", "say": format!("Give {name} a new end time and start it again")}),
            ],
        ),
        _ => ("draft", {
            let mut b = vec![json!({"label": "Start it", "say": format!("Start {name}")})];
            if c["trigger"]["kind"] == "source" {
                b.insert(0, json!({"label": "Try it on yesterday", "say": format!("Try {name} on yesterday first")}));
            }
            b
        }),
    };
    Some(
        json!({"type": "routine", "routine": r["routine"], "name": name, "state": word,
                "version": r["version"], "rules": c["rules"], "rows": rows, "waiting": waiting,
                "problems": problems, "buttons": buttons}),
    )
}

/// The blocks without what only the host keeps (`base`: the unfiltered rows), for the screen and the database.
pub fn public(blocks: &[Value]) -> Vec<Value> {
    blocks
        .iter()
        .map(|b| {
            let mut b = b.clone();
            if let Some(o) = b.as_object_mut() {
                o.remove("base");
            }
            b
        })
        .collect()
}

#[cfg(test)]
mod routine_card_tests {
    use super::*;

    #[test]
    fn a_routine_call_draws_its_card_before_her_suggestions() {
        let out = ToolOut {
            name: "routine".into(),
            value: json!({"routine": 3, "name": "Slack desk", "state": "draft", "version": 1, "trigger": "Slack, every 2 min",
                "until": "today 20:00",
                "card": {"trigger": {"kind": "source", "where": "#artist-support"}, "rules": ["FAQ: reply."],
                         "on_its_own": [{"tool": "slack_post_message", "when": "rule 1"}], "asks_first": [], "never": ["Promise a date."],
                         "digest": ["13:00"], "hours": null, "daily_requests": 150},
                "waiting": [], "check": null}),
        };
        let b = build("Drafted.\n```suggestions\nStart it\n```", &[out]);
        assert_eq!(b[0]["type"], "markdown");
        assert_eq!(b[1]["type"], "routine");
        assert_eq!(b[2]["type"], "suggestions");
        let rows = b[1]["rows"].as_array().unwrap();
        assert_eq!(
            rows[0],
            json!(["Watches", "Slack, every 2 min · #artist-support"])
        );
        assert!(
            rows.iter()
                .any(|r| r[0] == "On its own" && r[1] == "slack post message: rule 1"),
            "{rows:?}"
        );
        assert!(rows
            .iter()
            .any(|r| r[0] == "Tells you" && r[1].as_str().unwrap().contains("13:00")));
        assert_eq!(b[1]["buttons"][0]["label"], "Try it on yesterday");
        assert!(
            rows.iter().any(|r| r[0] == "Ends" && r[1] == "today 20:00"),
            "{rows:?}"
        );
        assert!(build("Hi.", &[]).iter().all(|x| x["type"] != "routine"));
        // What waits: a question with its choices and "next time too", a draft with Send and Drop.
        let waiting = ToolOut {
            name: "routine".into(),
            value: json!({"routine": 3, "name": "Slack desk", "state": "live", "version": 1, "trigger": "Slack",
                "card": {"trigger": {"kind": "source"}, "rules": ["r"]},
                "waiting": [{"event": 4, "kind": "asked", "title": "Who answers Kabir?",
                             "detail": {"context": "late report", "would": "tell him December", "choices": ["Arjun", "Me"]}},
                            {"event": 5, "kind": "drafted", "title": "Reply to Studio Nine", "detail": {"preview": "Hi team"}}]}),
        };
        let c = routine_card(&[waiting]).unwrap();
        let w = c["waiting"].as_array().unwrap();
        assert_eq!(w[0]["kind"], "question");
        assert_eq!(
            w[0]["buttons"][0]["say"],
            "Answer Slack desk's question 4: Arjun"
        );
        assert!(w[0]["buttons"]
            .as_array()
            .unwrap()
            .iter()
            .any(|b| b["label"] == "And next time too"));
        assert_eq!(w[1]["kind"], "draft");
        assert_eq!(w[1]["text"], "Hi team");
        assert_eq!(w[1]["buttons"][1]["say"], "Drop Slack desk's draft 5");
        // routine list draws every routine in a line.
        let list = ToolOut {
            name: "routine".into(),
            value: json!({"routines": [{"name": "Slack desk", "state": "live", "today": {"events": {"acted": 7}}, "waiting": [{}]}],
                          "requests_today": 38}),
        };
        let b = build("Eleven things.", &[list]);
        assert_eq!(b[1]["type"], "routines");
        assert_eq!(b[1]["rows"][0]["today"], "7 done");
        assert_eq!(b[1]["rows"][0]["waiting"], 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jira() -> ToolOut {
        ToolOut {
            name: "jira_search".into(),
            value: json!({"total": 4, "issues": [
                {"key": "AD-2320", "summary": "Fix login redirect", "status": "In review", "due": "2026-11-27", "priority": "High"},
                {"key": "AD-2331", "summary": "Rate-limit OTP", "status": "To do", "due": "2026-11-28", "priority": "Medium"},
                {"key": "AD-2342", "summary": "Mandate retry backoff", "status": "Done", "due": "2026-11-29", "priority": "Low"},
                {"key": "AD-2350", "summary": "Payout CSV", "status": "To do", "due": null, "priority": "Highest"}]}),
        }
    }

    #[test]
    fn a_results_block_draws_the_rows_of_that_call_filtered_and_sorted() {
        let screen = "Seven open, two overdue.\n\n```results\nfrom: jira_search\ntitle: 3 open\ncolumns: key, summary, status, due\nwhere: status != Done\nsort: due\n```\n\n```suggestions\n- Only the overdue ones\n- Sort them by priority\n```";
        let b = build(screen, &[jira()]);
        assert_eq!(b[0]["type"], "markdown");
        let r = &b[1];
        assert_eq!(r["type"], "results");
        assert_eq!(r["title"], "3 open");
        assert_eq!(r["matched"], 3);
        assert_eq!(r["total"], 4);
        let keys: Vec<&str> = r["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x["cells"][0].as_str().unwrap())
            .collect();
        assert_eq!(
            keys,
            vec!["AD-2320", "AD-2331", "AD-2350"],
            "sorted by due, the undated last"
        );
        assert_eq!(
            r["rows"][0]["entity"],
            json!({"kind": "jira", "id": "AD-2320"})
        );
        assert_eq!(
            r["rows"][0]["said"],
            "AD-2320, Fix login redirect, In review, due 2026-11-27"
        );
        assert_eq!(
            b[2],
            json!({"type": "suggestions", "items": ["Only the overdue ones", "Sort them by priority"]})
        );
        assert!(
            public(&b)[1].get("base").is_none(),
            "the unfiltered rows stay with the host"
        );
    }

    #[test]
    fn a_block_naming_a_missing_call_or_field_falls_back_to_her_words() {
        let b = build(
            "```results\nfrom: slack_search\ntitle: Robin's messages\n```",
            &[jira()],
        );
        assert_eq!(
            b,
            vec![json!({"type": "markdown", "text": "Robin's messages"})]
        );
        let b = build(
            "```results\nfrom: jira_search\ntitle: Open\ncolumns: key, assignee_email\n```",
            &[jira()],
        );
        assert_eq!(b[0]["type"], "markdown", "a mistyped column falls back");
    }

    #[test]
    fn sort_by_priority_knows_the_words() {
        let rows = rows_of(&jira().value);
        let s = apply(&rows, &[], Some(&("priority".into(), false)));
        assert_eq!(cell(&s[0], "key"), "AD-2350");
        let c = parse_where("status = To do and priority ~ med");
        assert_eq!(apply(&rows, &c, None).len(), 1);
    }

    #[test]
    fn a_read_she_didnt_call_is_fetched_by_the_host() {
        // Spike C1: she answered from what she knew up front and named list_todos, which she hadn't called.
        let screen = "```results\nfrom: list_todos\ntitle: Open todos\ncolumns: id, text, due\n```";
        let fetch = |tool: &str| {
            (tool == "list_todos").then(
                || json!({"todos": [{"todo": 7, "text": "Pacing report", "due": "2026-11-30"}]}),
            )
        };
        let b = build_with(screen, &[], &fetch);
        assert_eq!(b[0]["type"], "results", "{b:?}");
        assert_eq!(
            b[0]["rows"][0]["cells"],
            json!(["7", "Pacing report", "2026-11-30"]),
            "id is the todo's number"
        );
        assert_eq!(
            build_with(screen, &[], &|_| None)[0]["type"],
            "markdown",
            "nothing to fetch: her words"
        );
    }

    #[test]
    fn status_done_reads_the_category_of_jiras_many_statuses() {
        // Real use: "status != Done" kept "Done in Prod" issues.
        let rows = vec![
            json!({"key": "AD-1", "status": "Done in Prod", "status_category": "done"}),
            json!({"key": "AD-2", "status": "In Progress", "status_category": "indeterminate"}),
            json!({"key": "AD-3", "status": "QA", "status_category": "indeterminate"}),
        ];
        let open = apply(&rows, &parse_where("status != Done"), None);
        assert_eq!(
            open.iter().map(|r| cell(r, "key")).collect::<Vec<_>>(),
            vec!["AD-2", "AD-3"]
        );
        let wip = apply(&rows, &parse_where("status = in progress"), None);
        assert_eq!(wip.len(), 2, "QA is in progress too, by its category");
    }

    #[test]
    fn sort_by_status_puts_the_work_first_and_done_last() {
        let rows = vec![
            json!({"key": "B-1", "status": "Done", "status_category": "done"}),
            json!({"key": "B-2", "status": "To Do", "status_category": "new"}),
            json!({"key": "B-3", "status": "In Progress", "status_category": "indeterminate"}),
            json!({"key": "B-4", "status": "Done in Prod", "status_category": "done"}),
        ];
        let s = apply(&rows, &[], parse_sort("status").as_ref());
        assert_eq!(
            s.iter().map(|r| cell(r, "key")).collect::<Vec<_>>(),
            vec!["B-3", "B-2", "B-1", "B-4"]
        );
    }

    #[test]
    fn with_no_where_the_finished_work_is_hidden_and_counted() {
        let out = ToolOut {
            name: "list_jira_issues".into(),
            value: json!({"issues": [
                {"key": "AD-1", "summary": "a", "status": "Done/Prod", "status_category": "done"},
                {"key": "AD-2", "summary": "b", "status": "In Progress", "status_category": "indeterminate"},
                {"key": "AD-3", "summary": "c", "status": "Done", "status_category": "done"},
            ]}),
        };
        let b = resolve(
            "from: list_jira_issues\ncolumns: key, status",
            std::slice::from_ref(&out),
            &|_| None,
        )
        .unwrap();
        assert_eq!(
            (b["matched"].as_u64(), b["total"].as_u64()),
            (Some(1), Some(3))
        );
        assert_eq!(b["where"], "status != Done");
        // Asked about the finished ones, she says so, and they are drawn.
        let b = resolve(
            "from: list_jira_issues\ncolumns: key\nwhere: status = Done",
            std::slice::from_ref(&out),
            &|_| None,
        )
        .unwrap();
        assert_eq!(b["matched"], 2);
        // All finished: nothing to hide.
        let only_done = ToolOut {
            name: "list_jira_issues".into(),
            value: json!({"issues": [{"key": "AD-1", "status": "Done", "status_category": "done"}]}),
        };
        let b = resolve(
            "from: list_jira_issues\ncolumns: key",
            &[only_done],
            &|_| None,
        )
        .unwrap();
        assert_eq!(b["matched"], 1);
    }

    #[test]
    fn an_empty_field_is_left_out_and_a_mistyped_one_falls_back() {
        let out = ToolOut {
            name: "list_todos".into(),
            value: json!({"todos": [
                {"todo": "TD-1", "text": "Pay rent", "due": null, "status": "open"},
                {"todo": "TD-2", "text": "Call bank", "due": null, "status": "open"},
            ]}),
        };
        let b = resolve(
            "from: list_todos\ncolumns: id, text, due, status",
            std::slice::from_ref(&out),
            &|_| None,
        )
        .unwrap();
        assert_eq!(b["columns"], json!(["id", "text", "status"]));
        assert!(resolve(
            "from: list_todos\ncolumns: text, duedate",
            std::slice::from_ref(&out),
            &|_| None
        )
        .is_none());
    }
}
