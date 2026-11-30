//! A routine's card (PLAN A26.3): written by her model, checked here for shape only. The words (purpose, rules, when a
//! tool may be used) are the model's to understand (D62 (4)); the host reads only the structure: the trigger, the tool
//! names, the hours, the limit.

use chrono::{Datelike, Duration, NaiveTime, TimeZone, Timelike};
use katniss_core::capabilities::{self as caps, Target};
use katniss_core::day::DayClock;
use serde_json::{json, Map, Value};

/// What a routine can watch: the stores this laptop already keeps in step. `work` is the person's own work as it is
/// collected: commits and pushes, pull requests (opened, reviewed, commented, merged, closed), coding-agent sessions,
/// recorded meetings.
pub const SOURCES: &[&str] = &["slack", "mail", "jira", "work"];
/// The kinds of `work` a card may narrow to.
pub const WORK_KINDS: &[&str] = &[
    "commit",
    "push",
    "branch_create",
    "pr_open",
    "pr_review",
    "pr_comment",
    "pr_merge",
    "pr_close",
    "session",
    "meeting",
];
pub const DAYS: [&str; 7] = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];

fn strs(v: &Value, what: &str, max: usize, each: usize) -> Result<Vec<String>, String> {
    let Some(a) = v.as_array() else {
        return if v.is_null() {
            Ok(Vec::new())
        } else {
            Err(format!("{what} is a list of sentences"))
        };
    };
    let out: Vec<String> = a
        .iter()
        .filter_map(Value::as_str)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    if out.len() != a.len() {
        return Err(format!("{what} is a list of sentences"));
    }
    if out.len() > max {
        return Err(format!("{what}: at most {max}"));
    }
    if let Some(s) = out.iter().find(|s| s.chars().count() > each) {
        return Err(format!(
            "{what}: \"{}…\" is too long (at most {each} characters)",
            s.chars().take(40).collect::<String>()
        ));
    }
    Ok(out)
}

pub fn hhmm(s: &str) -> Option<NaiveTime> {
    NaiveTime::parse_from_str(s.trim(), "%H:%M").ok()
}

fn times(v: &Value, what: &str) -> Result<Vec<String>, String> {
    let t = strs(v, what, 24, 5)?;
    for x in &t {
        if hhmm(x).is_none() {
            return Err(format!("{what}: \"{x}\" isn't a time like 09:30"));
        }
    }
    Ok(t)
}

fn days(v: &Value) -> Result<Vec<String>, String> {
    if v.is_null() {
        return Ok(DAYS.iter().map(|d| d.to_string()).collect());
    }
    let d = strs(v, "days", 7, 3)?;
    let d: Vec<String> = d.iter().map(|x| x.to_lowercase()).collect();
    if let Some(bad) = d.iter().find(|x| !DAYS.contains(&x.as_str())) {
        return Err(format!("days: \"{bad}\" isn't one of mon … sun"));
    }
    if d.is_empty() {
        return Err("days: at least one".into());
    }
    Ok(d)
}

fn tool_list(v: &Value, what: &str, known: &dyn Fn(&str) -> bool) -> Result<Vec<Value>, String> {
    let Some(a) = v.as_array() else {
        return if v.is_null() {
            Ok(Vec::new())
        } else {
            Err(format!("{what} is a list of {{tool, when}}"))
        };
    };
    let mut out = Vec::new();
    for x in a {
        let tool = x["tool"].as_str().map(str::trim).unwrap_or("");
        if tool.is_empty() {
            return Err(format!("{what}: every entry names a tool"));
        }
        if tool.starts_with("routine") {
            return Err(format!("{what}: a routine can't change routines"));
        }
        if !known(tool) {
            return Err(format!(
                "{what}: \"{tool}\" isn't one of your abilities: use the exact tool name"
            ));
        }
        let when = x["when"].as_str().map(str::trim).unwrap_or("");
        out.push(json!({"tool": tool, "when": when}));
    }
    Ok(out)
}

/// The card in its kept shape, or what is wrong with it in a sentence for the model.
pub fn validate(v: &Value, known: &dyn Fn(&str) -> bool) -> Result<Value, String> {
    let Some(o) = v.as_object() else {
        return Err("the card is an object".into());
    };
    let text = |k: &str, max: usize| -> Result<String, String> {
        let s = o
            .get(k)
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        if s.is_empty() {
            return Err(format!("the card needs its {k}"));
        }
        if s.chars().count() > max {
            return Err(format!("{k}: at most {max} characters"));
        }
        Ok(s.to_string())
    };
    let name = text("name", 60)?;
    let purpose = text("purpose", 1200)?;
    let t = &o.get("trigger").cloned().unwrap_or(Value::Null);
    let trigger = match t["kind"].as_str() {
        Some("schedule") => {
            let ts = times(&t["times"], "trigger.times")?;
            let every = t["every_minutes"].as_i64();
            if let Some(e) = every {
                if !(5..=1440).contains(&e) {
                    return Err("trigger.every_minutes: 5 to 1440".into());
                }
            }
            if ts.is_empty() && every.is_none() {
                return Err("a schedule needs times (09:30) or every_minutes".into());
            }
            json!({"kind": "schedule", "times": ts, "days": days(&t["days"])?, "every_minutes": every})
        }
        Some("source") => {
            let src = t["source"].as_str().unwrap_or("");
            if !SOURCES.contains(&src) {
                return Err(format!(
                    "trigger.source is one of {} (what this laptop keeps in step; work: commits, pull requests, coding sessions, meetings)",
                    SOURCES.join(", ")
                ));
            }
            let conv = strs(&t["conversations"], "trigger.conversations", 50, 40)?;
            let check = t["check_minutes"].as_i64().unwrap_or(2).clamp(1, 60);
            let kinds = strs(&t["kinds"], "trigger.kinds", 10, 20)?;
            if let Some(k) = kinds.iter().find(|k| !WORK_KINDS.contains(&k.as_str())) {
                return Err(format!("trigger.kinds: \"{k}\" isn't one of {}", WORK_KINDS.join(", ")));
            }
            json!({"kind": "source", "source": src, "where": t["where"].as_str().unwrap_or("").trim(),
                   "conversations": conv, "kinds": kinds, "check_minutes": check})
        }
        _ => {
            return Err(
                "trigger.kind is \"schedule\" (times or every_minutes) or \"source\" (new items in slack, mail or jira)"
                    .into(),
            )
        }
    };
    let rules = strs(o.get("rules").unwrap_or(&Value::Null), "rules", 40, 600)?;
    if rules.is_empty() {
        return Err("the card needs at least one rule".into());
    }
    let hours = match o.get("hours") {
        None | Some(Value::Null) => Value::Null,
        Some(h) => {
            let (from, to) = (
                h["from"].as_str().unwrap_or(""),
                h["to"].as_str().unwrap_or(""),
            );
            if hhmm(from).is_none() || hhmm(to).is_none() {
                return Err("hours: {days, from: \"10:00\", to: \"19:00\"}".into());
            }
            json!({"days": days(&h["days"])?, "from": from, "to": to})
        }
    };
    let limit = o
        .get("daily_requests")
        .and_then(Value::as_i64)
        .unwrap_or(50);
    if !(1..=1000).contains(&limit) {
        return Err("daily_requests: 1 to 1000".into());
    }
    // When it ends by itself (\"for the rest of the day\", \"until Friday\"): a local time the model works out from
    // the person's words; the runner ends the routine then.
    let until = match o.get("until") {
        None | Some(Value::Null) => Value::Null,
        Some(Value::String(s)) if s.trim().is_empty() => Value::Null,
        Some(Value::String(s)) => {
            if local_time(s).is_none() {
                return Err(format!(
                    "until: \"{s}\" isn't a local time like \"2026-12-01 20:00\" (work it out from their words: \"for the rest of the day\" is today 23:59)"
                ));
            }
            json!(s.trim())
        }
        Some(_) => return Err("until is a local time like \"2026-12-01 20:00\"".into()),
    };
    Ok(json!({
        "name": name,
        "purpose": purpose,
        "trigger": trigger,
        "rules": rules,
        "on_its_own": tool_list(o.get("on_its_own").unwrap_or(&Value::Null), "on_its_own", known)?,
        "asks_first": tool_list(o.get("asks_first").unwrap_or(&Value::Null), "asks_first", known)?,
        "never": strs(o.get("never").unwrap_or(&Value::Null), "never", 20, 300)?,
        "digest": times(o.get("digest").unwrap_or(&Value::Null), "digest")?,
        "hours": hours,
        "daily_requests": limit,
        "until": until,
    }))
}

/// "2026-12-01 20:00" (or with seconds, or a T between): a local date and time.
pub fn local_time(s: &str) -> Option<chrono::NaiveDateTime> {
    let s = s.trim().replace('T', " ");
    ["%Y-%m-%d %H:%M", "%Y-%m-%d %H:%M:%S"]
        .iter()
        .find_map(|f| chrono::NaiveDateTime::parse_from_str(&s, f).ok())
}

/// When the card's routine ends, if it has an end.
pub fn until_ts(card: &Value, clock: &DayClock) -> Option<i64> {
    let t = local_time(card["until"].as_str()?)?;
    clock
        .tz
        .from_local_datetime(&t)
        .earliest()
        .map(|x| x.timestamp())
}

/// Its end in words: "today 20:00", "tomorrow 09:00", "Fri 4 Dec 18:00".
pub fn until_words(card: &Value, clock: &DayClock, now: i64) -> Option<String> {
    let ts = until_ts(card, clock)?;
    let t = local(clock, ts);
    let days = (t.date() - local(clock, now).date()).num_days();
    let hm = format!("{:02}:{:02}", t.hour(), t.minute());
    Some(match days {
        0 => format!("today {hm}"),
        1 => format!("tomorrow {hm}"),
        _ => format!("{} {hm}", t.format("%a %-d %b")),
    })
}

/// The tool names on one of the card's lists.
pub fn tools_on(card: &Value, list: &str) -> Vec<String> {
    card[list]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|x| x["tool"].as_str().map(str::to_string))
        .collect()
}

/// A new version lets the routine do something alone that the started one didn't: it needs Start again.
pub fn widens(started: &Value, new: &Value) -> bool {
    let old = tools_on(started, "on_its_own");
    tools_on(new, "on_its_own").iter().any(|t| !old.contains(t))
}

fn local(clock: &DayClock, ts: i64) -> chrono::NaiveDateTime {
    clock
        .tz
        .timestamp_opt(ts, 0)
        .single()
        .map(|t| t.naive_local())
        .unwrap_or_default()
}

fn day_word(d: chrono::Weekday) -> &'static str {
    DAYS[d.num_days_from_monday() as usize]
}

/// Whether `ts` is within the card's hours (no hours: always).
pub fn in_hours(card: &Value, ts: i64, clock: &DayClock) -> bool {
    let h = &card["hours"];
    if h.is_null() {
        return true;
    }
    let t = local(clock, ts);
    let on_day = h["days"]
        .as_array()
        .is_none_or(|d| d.iter().any(|x| x.as_str() == Some(day_word(t.weekday()))));
    let (Some(from), Some(to)) = (
        h["from"].as_str().and_then(hhmm),
        h["to"].as_str().and_then(hhmm),
    ) else {
        return true;
    };
    let now = t.time();
    on_day
        && if from <= to {
            now >= from && now < to
        } else {
            now >= from || now < to
        }
}

/// The first moment after `after` at which a schedule fires (None for a source).
pub fn next_fire(card: &Value, after: i64, clock: &DayClock) -> Option<i64> {
    let t = &card["trigger"];
    if t["kind"] != "schedule" {
        return None;
    }
    let days: Vec<&str> = t["days"]
        .as_array()
        .map(|d| d.iter().filter_map(Value::as_str).collect())
        .unwrap_or_else(|| DAYS.to_vec());
    if let Some(every) = t["every_minutes"].as_i64() {
        // Every N minutes on its days (and within its hours, checked by the runner).
        let mut at = after + every * 60;
        for _ in 0..(8 * 1440 / every.max(5)) {
            if days.contains(&day_word(local(clock, at).weekday())) {
                return Some(at);
            }
            at += every * 60;
        }
        return None;
    }
    let times: Vec<NaiveTime> = t["times"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|x| x.as_str().and_then(hhmm))
        .collect();
    let start = local(clock, after).date();
    for i in 0..9 {
        let date = start + Duration::days(i);
        if !days.contains(&day_word(date.weekday())) {
            continue;
        }
        let mut best: Option<i64> = None;
        for tm in &times {
            let Some(dt) = clock.tz.from_local_datetime(&date.and_time(*tm)).earliest() else {
                continue;
            };
            let ts = dt.timestamp();
            if ts > after && best.is_none_or(|b| ts < b) {
                best = Some(ts);
            }
        }
        if best.is_some() {
            return best;
        }
    }
    None
}

/// How the trigger reads in a row: "Weekdays 09:30", "Every 30 min", "Slack, live".
pub fn trigger_words(card: &Value) -> String {
    let t = &card["trigger"];
    if t["kind"] == "source" {
        let s = match t["source"].as_str() {
            Some("slack") => "Slack",
            Some("mail") => "Mail",
            Some("jira") => "Jira",
            Some("work") => "Your work",
            _ => "Its source",
        };
        return format!(
            "{s}, every {} min",
            t["check_minutes"].as_i64().unwrap_or(2)
        );
    }
    let days: Vec<&str> = t["days"]
        .as_array()
        .map(|d| d.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let when = if days.len() == 7 || days.is_empty() {
        "Every day".to_string()
    } else if days == ["mon", "tue", "wed", "thu", "fri"] {
        "Weekdays".to_string()
    } else {
        days.iter()
            .map(|d| {
                let mut c = d.chars();
                c.next()
                    .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
                    .unwrap_or_default()
            })
            .collect::<Vec<_>>()
            .join(", ")
    };
    match t["every_minutes"].as_i64() {
        Some(m) if m % 60 == 0 => format!("{when}, every {} h", m / 60),
        Some(m) => format!("{when}, every {m} min"),
        None => {
            let ts: Vec<&str> = t["times"]
                .as_array()
                .map(|d| d.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            format!("{when} {}", ts.join(", "))
        }
    }
}

/// The time of day in words for a run's message: "Monday 1 December, 09:30".
pub fn now_words(ts: i64, clock: &DayClock) -> String {
    let t = local(clock, ts);
    format!(
        "{} {} {}, {:02}:{:02}",
        t.format("%A"),
        t.day(),
        t.format("%B"),
        t.hour(),
        t.minute()
    )
}

/// The tool names a call to `op` can be (A26.5): a remote tool's own name, the agent tools the registry lists, and
/// the generated tool's name (`crates/katniss/src/mcp/assistant.rs`: `t3_*` is `coding_*`, a `meeting_do` action is
/// `meeting_<action>`).
pub fn tools_of(target: Target, op: &str, p: &Map<String, Value>) -> Vec<String> {
    if matches!(op, "remote_propose" | "remote_read") {
        return p
            .get("tool")
            .and_then(Value::as_str)
            .map(|t| vec![t.to_string()])
            .unwrap_or_default();
    }
    let mut out = Vec::new();
    if let Some(c) = crate::assistant::capability_of(target, op, p) {
        out.extend(c.tools.iter().map(|t| t.to_string()));
        out.push(generated_name(c));
    }
    out
}

fn generated_name(c: &caps::Capability) -> String {
    match (c.target, c.op, c.variant) {
        (Target::Katniss, "meeting_do" | "meeting_stop", Some(v)) => format!("meeting_{v}"),
        (Target::Katniss, op, _) if op.starts_with("t3_") => format!("coding_{}", &op[3..]),
        (_, op, _) => op.to_string(),
    }
}

/// Every name of her own abilities (remote tools are added by the caller from the live servers).
pub fn own_tools() -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for c in caps::CAPABILITIES {
        out.extend(c.tools.iter().map(|t| t.to_string()));
        out.push(generated_name(c));
        if c.target == Target::Panel {
            out.push(format!("panel_{}", c.op));
        }
    }
    out.sort();
    out.dedup();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clock() -> DayClock {
        DayClock::new(
            "Asia/Kolkata".parse().unwrap(),
            NaiveTime::from_hms_opt(4, 0, 0).unwrap(),
        )
    }

    fn any(_: &str) -> bool {
        true
    }

    fn good() -> Value {
        json!({"name": "Due today", "purpose": "Every weekday morning, say what is due.",
               "trigger": {"kind": "schedule", "times": ["09:30"], "days": ["mon", "tue", "wed", "thu", "fri"]},
               "rules": ["Say what is due today, overdue first."],
               "on_its_own": [{"tool": "add_todo", "when": "never"}]})
    }

    #[test]
    fn a_card_is_checked_for_shape_and_kept_whole() {
        let c = validate(&good(), &any).unwrap();
        assert_eq!(c["daily_requests"], 50);
        assert_eq!(c["trigger"]["days"].as_array().unwrap().len(), 5);
        assert_eq!(trigger_words(&c), "Weekdays 09:30");
        let bad = |patch: Value, want: &str| {
            let mut v = good();
            for (k, x) in patch.as_object().unwrap() {
                v[k] = x.clone();
            }
            let e = validate(&v, &|t| t != "slack_dm").unwrap_err();
            assert!(e.contains(want), "{want}: {e}");
        };
        bad(json!({"rules": []}), "at least one rule");
        bad(
            json!({"trigger": {"kind": "schedule", "times": ["9.30"]}}),
            "isn't a time",
        );
        bad(
            json!({"trigger": {"kind": "source", "source": "twitter"}}),
            "slack, mail or jira".split(',').next().unwrap(),
        );
        bad(
            json!({"on_its_own": [{"tool": "slack_dm"}]}),
            "isn't one of your abilities",
        );
        bad(
            json!({"asks_first": [{"tool": "routine"}]}),
            "can't change routines",
        );
        bad(json!({"name": ""}), "needs its name");
        bad(json!({"until": "tonight"}), "isn't a local time");
        bad(
            json!({"trigger": {"kind": "source", "source": "work", "kinds": ["tweet"]}}),
            "isn't one of commit",
        );
        let s = validate(
            &json!({"name": "Desk", "purpose": "p", "rules": ["r"],
                    "trigger": {"kind": "source", "source": "slack", "conversations": ["C1"], "check_minutes": 0}}),
            &any,
        )
        .unwrap();
        assert_eq!(s["trigger"]["check_minutes"], 1);
        assert_eq!(trigger_words(&s), "Slack, every 1 min");
    }

    #[test]
    fn widening_what_it_does_alone_is_seen() {
        let a = validate(&good(), &any).unwrap();
        let mut b = a.clone();
        assert!(!widens(&a, &b));
        b["on_its_own"]
            .as_array_mut()
            .unwrap()
            .push(json!({"tool": "slack_dm", "when": "x"}));
        assert!(widens(&a, &b));
        assert!(!widens(&b, &a), "taking away is never widening");
    }

    #[test]
    fn a_schedule_fires_at_its_times_on_its_days() {
        let c = validate(&good(), &any).unwrap();
        let k = clock();
        // Friday 4 December 2026, 10:00 IST: the next is Monday 7 December 09:30 IST.
        let fri =
            k.tz.with_ymd_and_hms(2026, 12, 4, 10, 0, 0)
                .unwrap()
                .timestamp();
        let mon =
            k.tz.with_ymd_and_hms(2026, 12, 7, 9, 30, 0)
                .unwrap()
                .timestamp();
        assert_eq!(next_fire(&c, fri, &k), Some(mon));
        let thu =
            k.tz.with_ymd_and_hms(2026, 12, 3, 9, 0, 0)
                .unwrap()
                .timestamp();
        assert_eq!(next_fire(&c, thu, &k), Some(thu + 1800));
        let mut e = c.clone();
        e["trigger"] = json!({"kind": "schedule", "times": [], "days": DAYS, "every_minutes": 30});
        assert_eq!(next_fire(&e, thu, &k), Some(thu + 1800));
        assert_eq!(trigger_words(&e), "Every day, every 30 min");
    }

    #[test]
    fn an_end_time_is_kept_and_said_in_words() {
        let mut v = good();
        v["until"] = json!("2026-12-03 20:00");
        let c = validate(&v, &any).unwrap();
        let k = clock();
        let thu =
            k.tz.with_ymd_and_hms(2026, 12, 3, 9, 0, 0)
                .unwrap()
                .timestamp();
        assert_eq!(until_ts(&c, &k), Some(thu + 11 * 3600));
        assert_eq!(until_words(&c, &k, thu).as_deref(), Some("today 20:00"));
        assert_eq!(
            until_words(&c, &k, thu - 86_400).as_deref(),
            Some("tomorrow 20:00")
        );
        assert_eq!(validate(&good(), &any).unwrap()["until"], Value::Null);
    }

    #[test]
    fn hours_bound_when_it_acts() {
        let mut c = validate(&good(), &any).unwrap();
        c["hours"] =
            json!({"days": ["mon", "tue", "wed", "thu", "fri"], "from": "10:00", "to": "19:00"});
        let k = clock();
        let at = |d, h| {
            k.tz.with_ymd_and_hms(2026, 12, d, h, 0, 0)
                .unwrap()
                .timestamp()
        };
        assert!(in_hours(&c, at(3, 11), &k));
        assert!(!in_hours(&c, at(3, 9), &k));
        assert!(!in_hours(&c, at(5, 11), &k), "Saturday");
        assert_eq!(now_words(at(3, 11), &k), "Thursday 3 December, 11:00");
    }

    #[test]
    fn a_call_is_named_as_the_model_sees_its_tool() {
        let p = |v: Value| v.as_object().cloned().unwrap();
        assert_eq!(
            tools_of(
                Target::Katniss,
                "remote_propose",
                &p(json!({"server": "slack", "tool": "slack_post_message"}))
            ),
            ["slack_post_message"]
        );
        let t = tools_of(Target::Katniss, "todo_add", &p(json!({})));
        assert!(t.contains(&"add_todo".to_string()), "{t:?}");
        let all = own_tools();
        assert!(all.contains(&"add_todo".to_string()) && all.contains(&"coding_start".to_string()));
    }
}
