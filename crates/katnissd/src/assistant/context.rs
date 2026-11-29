//! What she knows up front (PLAN A17.3, "to save round trips"), built locally with no model call and sent at the top of
//! each turn's message: the time, the open todos (≤ 30, with the ids her tools take), how many suggested ones wait, the
//! followed people and channels, the projects, the running timer, a live recording, whether today's Daybook is written,
//! the screen the request came from, and what she did earlier in the conversation. Everything here is the person's own
//! data from this laptop; window titles and the clipboard are never in it (§1.10, D38).

use chrono::TimeZone;
use katniss_core::day::DayClock;
use rusqlite::Connection;
use serde_json::Value;

/// What the context is built from besides the database.
pub struct Moment<'a> {
    pub now: i64,
    pub recording: bool,
    /// The view and row the request came from (`{view, row}`), if any.
    pub screen: Option<&'a Value>,
    /// What happened since her last message that she didn't see (the person's answers to her previews, undos).
    pub notes: &'a [String],
}

fn rows(conn: &Connection, sql: &str, p: &[&dyn rusqlite::ToSql]) -> Vec<Vec<String>> {
    let Ok(mut st) = conn.prepare(sql) else {
        return Vec::new();
    };
    let n = st.column_count();
    st.query_map(p, |r| {
        (0..n)
            .map(|i| {
                r.get::<_, Option<rusqlite::types::Value>>(i)
                    .map(|v| match v {
                        Some(rusqlite::types::Value::Text(s)) => s,
                        Some(rusqlite::types::Value::Integer(i)) => i.to_string(),
                        Some(rusqlite::types::Value::Real(f)) => f.to_string(),
                        _ => String::new(),
                    })
            })
            .collect::<rusqlite::Result<Vec<String>>>()
    })
    .map(|it| it.filter_map(Result::ok).collect())
    .unwrap_or_default()
}

/// The context block for one turn.
pub fn build(conn: &Connection, clock: &DayClock, m: &Moment<'_>) -> String {
    let mut out = String::from("What I know right now:\n");
    let local = clock
        .tz
        .timestamp_opt(m.now, 0)
        .single()
        .map(|t| t.format("%A %-d %B %Y, %H:%M").to_string())
        .unwrap_or_default();
    out.push_str(&format!("- Now: {local}.\n"));
    let today = clock.day_key(m.now);

    let todos = rows(
        conn,
        "SELECT t.id, t.text, COALESCE(t.status,'open'), COALESCE(t.due,''), COALESCE(t.jira,''), COALESCE(p.name,'')
         FROM todos t LEFT JOIN projects p ON p.id = t.project_id
         WHERE COALESCE(t.status,'open') IN ('open','waiting') AND COALESCE(t.owner,'me') = 'me'
         ORDER BY t.due IS NULL, t.due, COALESCE(t.updated_at, t.created_at) DESC LIMIT 30",
        &[],
    );
    if todos.is_empty() {
        out.push_str("- Open todos: none.\n");
    } else {
        out.push_str("- Open todos (id: text):\n");
        for t in &todos {
            let mut extra = Vec::new();
            if t[2] == "waiting" {
                extra.push("waiting".to_string());
            }
            if !t[3].is_empty() {
                extra.push(format!("due {}", t[3]));
            }
            if !t[4].is_empty() {
                extra.push(format!("Jira {}", t[4]));
            }
            if !t[5].is_empty() {
                extra.push(t[5].clone());
            }
            let extra = if extra.is_empty() {
                String::new()
            } else {
                format!(" ({})", extra.join(", "))
            };
            out.push_str(&format!("  - {}: {}{extra}\n", t[0], one_line(&t[1], 120)));
        }
    }
    let suggested: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM todos WHERE status = 'suggested'",
            [],
            |r| r.get(0),
        )
        .unwrap_or(0);
    if suggested > 0 {
        out.push_str(&format!(
            "- Suggested todos not yet accepted: {suggested} (find_by_name finds them).\n"
        ));
    }
    let followed = rows(
        conn,
        "SELECT kind, COALESCE(label, ref) FROM selections WHERE integration = 'slack' ORDER BY kind, label LIMIT 80",
        &[],
    );
    let people: Vec<&str> = followed
        .iter()
        .filter(|r| r[0] == "person")
        .map(|r| r[1].as_str())
        .collect();
    let channels: Vec<&str> = followed
        .iter()
        .filter(|r| r[0] != "person")
        .map(|r| r[1].as_str())
        .collect();
    if !people.is_empty() {
        out.push_str(&format!(
            "- People they follow on Slack (a misheard name is one of these): {}.\n",
            people.join(", ")
        ));
    }
    if !channels.is_empty() {
        out.push_str(&format!(
            "- Slack channels they follow: {}.\n",
            channels.join(", ")
        ));
    }
    let projects = rows(
        conn,
        "SELECT name FROM projects WHERE excluded = 0 ORDER BY id DESC LIMIT 20",
        &[],
    );
    if !projects.is_empty() {
        let names: Vec<&str> = projects.iter().map(|r| r[0].as_str()).collect();
        out.push_str(&format!("- Projects: {}.\n", names.join(", ")));
    }
    let running = rows(
        conn,
        "SELECT t.text, e.started_at FROM time_entries e JOIN todos t ON t.id = e.todo_id
         WHERE e.started_at IS NOT NULL AND e.ended_at IS NULL ORDER BY e.started_at DESC LIMIT 1",
        &[],
    );
    match running.first() {
        Some(r) => {
            let mins = r[1].parse::<i64>().map_or(0, |s| ((m.now - s) / 60).max(0));
            out.push_str(&format!(
                "- Timer running on \"{}\" for {mins} min.\n",
                one_line(&r[0], 80)
            ));
        }
        None => out.push_str("- No timer running on a todo.\n"),
    }
    // Fewer round trips (A17.7 S2's target): the facts her most common reads would fetch, all local and cheap.
    let (day_start, _) = clock.bounds(clock.day_of(m.now));
    let logged = rows(
        conn,
        "SELECT COALESCE(SUM(CASE WHEN ended_at IS NULL AND started_at IS NOT NULL THEN ?2 - started_at ELSE seconds END), 0),
                COUNT(DISTINCT todo_id)
         FROM time_entries WHERE day = ?1",
        &[&today, &m.now],
    );
    if let Some(r) = logged.first() {
        let secs: i64 = r[0].parse().unwrap_or(0);
        if secs > 0 {
            out.push_str(&format!(
                "- Time logged today: {} on {} todo{}.\n",
                duration_words(secs),
                r[1],
                if r[1] == "1" { "" } else { "s" }
            ));
        } else {
            out.push_str("- Time logged today: none yet.\n");
        }
    }
    let meetings = rows(
        conn,
        "SELECT title, started_at, ended_at FROM meetings WHERE started_at >= ?1 AND started_at < ?2
         ORDER BY started_at LIMIT 6",
        &[&day_start, &(day_start + 86_400)],
    );
    if meetings.is_empty() {
        out.push_str("- Calls recorded today: none.\n");
    } else {
        let list: Vec<String> = meetings
            .iter()
            .map(|r| {
                let at = r[1]
                    .parse::<i64>()
                    .ok()
                    .and_then(|t| clock.tz.timestamp_opt(t, 0).single());
                let mins = match (r[1].parse::<i64>(), r[2].parse::<i64>()) {
                    (Ok(a), Ok(b)) if b > a => format!(", {} min", (b - a) / 60),
                    _ => String::new(),
                };
                format!(
                    "{} {}{mins}",
                    at.map(|t| t.format("%H:%M").to_string())
                        .unwrap_or_default(),
                    one_line(&r[0], 60)
                )
            })
            .collect();
        out.push_str(&format!("- Calls recorded today: {}.\n", list.join("; ")));
    }
    let prs = rows(
        conn,
        "SELECT number, title FROM prs WHERE state = 'open' ORDER BY COALESCE(updated_at, created_at) DESC LIMIT 6",
        &[],
    );
    let open_prs: i64 = conn
        .query_row("SELECT COUNT(*) FROM prs WHERE state = 'open'", [], |r| {
            r.get(0)
        })
        .unwrap_or(0);
    if open_prs > 0 {
        let list: Vec<String> = prs
            .iter()
            .map(|r| format!("#{} {}", r[0], one_line(&r[1], 60)))
            .collect();
        out.push_str(&format!(
            "- Open pull requests: {open_prs} ({}).\n",
            list.join("; ")
        ));
    } else {
        out.push_str("- Open pull requests: none.\n");
    }
    let sprint = rows(
        conn,
        "SELECT status_category, COUNT(*) FROM jira_issues
         WHERE assignee_me = 1 AND sprint_state = 'active' AND COALESCE(closed_by_sync, 0) = 0 GROUP BY status_category",
        &[],
    );
    if !sprint.is_empty() {
        let total: i64 = sprint
            .iter()
            .map(|r| r[1].parse::<i64>().unwrap_or(0))
            .sum();
        let parts: Vec<String> = sprint
            .iter()
            .map(|r| format!("{} {}", r[1], status_words(&r[0])))
            .collect();
        let doing = rows(
            conn,
            "SELECT key, summary FROM jira_issues WHERE assignee_me = 1 AND sprint_state = 'active'
             AND status_category = 'indeterminate' AND COALESCE(closed_by_sync, 0) = 0 ORDER BY updated_ts DESC LIMIT 5",
            &[],
        );
        let doing: Vec<String> = doing
            .iter()
            .map(|r| format!("{} {}", r[0], one_line(&r[1], 50)))
            .collect();
        out.push_str(&format!(
            "- Their Jira sprint: {total} issues ({}){}.\n",
            parts.join(", "),
            if doing.is_empty() {
                String::new()
            } else {
                format!("; in progress: {}", doing.join("; "))
            }
        ));
    }
    let failed: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM jobs WHERE state = 'failed'",
            [],
            |r| r.get(0),
        )
        .unwrap_or(0);
    if failed > 0 {
        out.push_str(&format!(
            "- Background jobs that failed: {failed} (jobs_list has them).\n"
        ));
    }
    if m.recording {
        out.push_str("- A call is being recorded right now (so I answer on screen, not aloud).\n");
    }
    let day = rows(
        conn,
        "SELECT COALESCE(state,'') FROM days WHERE day = ?1",
        &[&today],
    );
    let daybook = match day.first().map(|r| r[0].as_str()) {
        Some("closed" | "amended") => "written",
        Some("draft" | "closing") => "a draft is written",
        _ => "not written yet (the evening draft makes it; get_day shows yesterday's)",
    };
    out.push_str(&format!("- Today's Daybook ({today}): {daybook}.\n"));
    if let Some(s) = m.screen.filter(|s| !s.is_null()) {
        out.push_str(&format!(
            "- They asked from this screen (\"this\" means it): {}.\n",
            one_line(&s.to_string(), 300)
        ));
    }
    if !m.notes.is_empty() {
        out.push_str("- Since my last message:\n");
        for n in m.notes {
            out.push_str(&format!("  - {}\n", one_line(n, 300)));
        }
    }
    out
}

/// "3 h 20 min", "45 min", "under a minute" (the design system's durations).
fn duration_words(secs: i64) -> String {
    let m = secs / 60;
    match (m / 60, m % 60) {
        (0, 0) => "under a minute".into(),
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}

/// Jira's status categories in words.
fn status_words(cat: &str) -> &'static str {
    match cat {
        "new" => "to do",
        "indeterminate" => "in progress",
        "done" => "done",
        _ => "other",
    }
}

fn one_line(s: &str, max: usize) -> String {
    let s: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() <= max {
        s
    } else {
        format!("{}…", s.chars().take(max).collect::<String>())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveTime;

    #[test]
    fn the_context_says_what_she_needs_without_a_lookup() {
        let dir = std::env::temp_dir().join(format!("katniss-ctx-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let conn = katniss_core::db::open(&dir.join("k.sqlite")).unwrap();
        conn.execute_batch(
            "INSERT INTO projects(id, key, name, excluded, created_at) VALUES(1, 'github.com/o/ledger', 'ledger', 0, 0);
             INSERT INTO todos(id, text, owner, status, project_id, jira, created_at, updated_at) VALUES(7, 'Pacing report', 'me', 'open', 1, 'AD-12', 0, 0);
             INSERT INTO todos(id, text, owner, status, created_at, updated_at) VALUES(8, 'Research SSO vendors', 'me', 'suggested', 0, 0);
             INSERT INTO todos(id, text, owner, status, created_at, updated_at) VALUES(9, 'Old thing', 'me', 'done', 0, 0);
             INSERT INTO selections(integration, kind, ref, label, created_at) VALUES('slack', 'person', 'U1', 'Jazer Ross', 0);
             INSERT INTO selections(integration, kind, ref, label, created_at) VALUES('slack', 'channel', 'C1', '#design', 0);
             INSERT INTO time_entries(id, todo_id, day, started_at, seconds, source, created_at, updated_at) VALUES(1, 7, '2026-11-28', 1000, 0, 'manual', 0, 0);
             INSERT INTO time_entries(id, todo_id, day, started_at, ended_at, seconds, source, created_at, updated_at) VALUES(2, 7, '1970-01-01', 100, 3700, 3600, 'manual', 0, 0);
             INSERT INTO prs(id, project_id, number, title, state, created_at, updated_at) VALUES(1, 1, 1479, 'Pricing page', 'open', 0, 0);
             INSERT INTO jira_issues(key, summary, status, status_category, assignee_me, sprint_state, updated_ts, seen_at) VALUES('AD-12', 'Pacing report', 'In Progress', 'indeterminate', 1, 'active', 0, 0);
             INSERT INTO jira_issues(key, summary, status, status_category, assignee_me, sprint_state, updated_ts, seen_at) VALUES('AD-13', 'Export', 'To Do', 'new', 1, 'active', 0, 0);",
        )
        .unwrap();
        let clock = DayClock::new(
            chrono_tz::Asia::Kolkata,
            NaiveTime::from_hms_opt(4, 0, 0).unwrap(),
        );
        let screen = serde_json::json!({"view": "todos", "row": 7});
        let notes = vec!["The person confirmed: sent to Jazer.".to_string()];
        let started = std::time::Instant::now();
        let c = build(
            &conn,
            &clock,
            &Moment {
                now: 1000 + 25 * 60,
                recording: false,
                screen: Some(&screen),
                notes: &notes,
            },
        );
        assert!(
            started.elapsed() < std::time::Duration::from_millis(150),
            "A17.11: built while the person speaks"
        );
        for want in [
            "- 7: Pacing report (Jira AD-12, ledger)",
            "Suggested todos not yet accepted: 1",
            "Jazer Ross",
            "#design",
            "Projects: ledger",
            "Timer running on \"Pacing report\" for 25 min",
            "Today's Daybook (1970-01-01): not written yet",
            "\"row\":7",
            "Time logged today: 1 h on 1 todo",
            "Open pull requests: 1 (#1479 Pricing page)",
            "Their Jira sprint: 2 issues",
            "in progress: AD-12 Pacing report",
            "Calls recorded today: none",
            "The person confirmed: sent to Jazer.",
        ] {
            assert!(c.contains(want), "{want}:\n{c}");
        }
        assert!(
            !c.contains("Old thing") && !c.contains("Research SSO"),
            "{c}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
