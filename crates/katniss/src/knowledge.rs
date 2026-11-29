//! `katniss assistant knowledge`: what she knows about the person's people and work, written by the model from what is
//! indexed on this laptop (Slack, mail, Jira, meetings, coding sessions, Daybooks), for her prompt. It replaces the
//! word lists that tried to fix misheard names (the human, 2026-11-29: "the massive word list can just be a specific
//! claude skill once it scans all my indexed meetings, daybooks etc and knows the people and work").
//!
//! The facts are gathered here, capped, and sent through the model client, which redacts before anything leaves the
//! machine (§1.6). No email addresses, no message bodies beyond short meeting notes and Daybook stand-ups. One model
//! request per build.

use std::fmt::Write as _;
use std::sync::atomic::AtomicBool;

use katniss_core::paths::Paths;
use rusqlite::Connection;

const SYSTEM: &str = "You write a short reference that a voice assistant keeps in mind about the person she works \
for: who the people around them are and what their work is. It is used to understand requests heard by speech \
recognition, which mishears names and terms. Write Markdown, at most about 1,800 words, with these sections:\n\
## People: one line each, most important first: the name as written, who they seem to be (role, team, how they relate \
to the person), where they show up (Slack DMs or channels, mail, Jira, meetings), and **heard as:** two to five ways \
speech recognition might mishear the name (by sound: \"Jazer\" → Juser, user, Jusser).\n\
## Work: the projects and repositories, what each is, the Jira projects with their keys and what they hold (KAN, AD, \
BUGS…), and the current sprint's open issues as `KEY: title`.\n\
## Channels and sources: Slack channels by purpose; the mail senders that matter.\n\
## Words: product names, jargon and acronyms from their work, each with how it might be misheard (\"KAN\" → can, \
khan; \"T3 Code\" → three code, tea three).\n\
## How they work: three to six lines on rhythm and habits that help interpret a request (what \"the sprint\", \
\"standup\", \"the refund one\" usually mean).\n\
Only what the facts support; no guesses stated as facts; no email addresses, phone numbers or secrets. Plain, \
compact lines.";

fn rows(db: &Connection, sql: &str) -> Vec<Vec<String>> {
    let Ok(mut st) = db.prepare(sql) else {
        return Vec::new();
    };
    let n = st.column_count();
    st.query_map([], |r| {
        Ok((0..n)
            .map(|i| {
                r.get::<_, Option<String>>(i)
                    .ok()
                    .flatten()
                    .or_else(|| {
                        r.get::<_, Option<i64>>(i)
                            .ok()
                            .flatten()
                            .map(|v| v.to_string())
                    })
                    .unwrap_or_default()
            })
            .collect::<Vec<_>>())
    })
    .map(|it| it.flatten().collect())
    .unwrap_or_default()
}

fn section(out: &mut String, title: &str, lines: &[Vec<String>], max_chars: usize) {
    let _ = writeln!(out, "\n# {title}");
    let mut used = 0;
    for l in lines {
        let line = l
            .iter()
            .map(|c| no_addresses(&c.replace('\n', " ")).trim().to_string())
            .filter(|c| !c.is_empty())
            .collect::<Vec<_>>()
            .join(" | ");
        if line.is_empty() {
            continue;
        }
        if used + line.len() > max_chars {
            let _ = writeln!(out, "(more not shown)");
            break;
        }
        used += line.len() + 1;
        let _ = writeln!(out, "- {line}");
    }
}

/// An email address is never sent (redaction is for secrets; addresses are left in titles like "… (someone@gmail.com)").
fn no_addresses(s: &str) -> String {
    s.split(' ')
        .map(|w| {
            let at = w.find('@');
            match at {
                Some(i) if i > 0 && w[i + 1..].contains('.') => "[email]",
                _ => w,
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The facts the model reads, from the person's own data on this laptop.
pub fn facts(db: &Connection) -> String {
    let mut out = String::new();
    section(
        &mut out,
        "Slack people (messages, last 30 days)",
        &rows(
            db,
            "SELECT user_name, count(*), group_concat(DISTINCT channel_name) FROM slack_messages
             WHERE user_name IS NOT NULL AND user_name != '' AND created_at > strftime('%s','now','-30 days')
             GROUP BY user_name ORDER BY count(*) DESC LIMIT 40",
        ),
        4000,
    );
    section(
        &mut out,
        "Followed on Slack",
        &rows(
            db,
            "SELECT kind, label FROM selections WHERE integration = 'slack' ORDER BY kind, label",
        ),
        1500,
    );
    section(
        &mut out,
        "Slack channels (messages)",
        &rows(
            db,
            "SELECT channel_name, channel_kind, count(*) FROM slack_messages WHERE channel_name IS NOT NULL
             GROUP BY channel_name ORDER BY count(*) DESC LIMIT 25",
        ),
        1500,
    );
    section(
        &mut out,
        "Mail senders (not bulk; names only)",
        &rows(
            db,
            "SELECT from_name, count(*), max(subject) FROM gmail_messages WHERE bulk = 0 AND from_name != ''
             GROUP BY from_name ORDER BY count(*) DESC LIMIT 25",
        ),
        2500,
    );
    section(
        &mut out,
        "Jira people (assignee, reporter)",
        &rows(
            db,
            "SELECT name, count(*) FROM (SELECT assignee AS name FROM jira_issues UNION ALL SELECT reporter FROM jira_issues)
             WHERE name IS NOT NULL AND name != '' GROUP BY name ORDER BY count(*) DESC LIMIT 25",
        ),
        1200,
    );
    section(
        &mut out,
        "Jira projects",
        &rows(
            db,
            "SELECT substr(key, 1, instr(key, '-') - 1), project, count(*), sum(status_category != 'done')
             FROM jira_issues GROUP BY 1 ORDER BY count(*) DESC",
        ),
        800,
    );
    section(
        &mut out,
        "Jira issues not done (key, title, status, sprint, assignee)",
        &rows(
            db,
            "SELECT key, summary, status, sprint_name, assignee FROM jira_issues WHERE status_category != 'done'
             ORDER BY assignee_me DESC, updated_ts DESC LIMIT 40",
        ),
        5000,
    );
    section(
        &mut out,
        "Projects and repositories",
        &rows(
            db,
            "SELECT p.name, count(r.path) FROM projects p LEFT JOIN repos r ON r.project_id = p.id
             WHERE p.excluded = 0 GROUP BY p.id ORDER BY count(r.path) DESC LIMIT 30",
        ),
        1500,
    );
    section(
        &mut out,
        "People named in coding sessions",
        &rows(
            db,
            "SELECT value, count(*) FROM sessions, json_each(json_extract(summary, '$.people'))
             WHERE json_valid(summary) GROUP BY value ORDER BY count(*) DESC LIMIT 40",
        ),
        1500,
    );
    section(
        &mut out,
        "Meetings (title, attendees)",
        &rows(
            db,
            "SELECT title, attendees, date(started_at, 'unixepoch') FROM meetings WHERE state != 'discarded'
             ORDER BY started_at DESC LIMIT 15",
        ),
        2500,
    );
    section(
        &mut out,
        "Named speakers",
        &rows(
            db,
            "SELECT name FROM speakers WHERE name IS NOT NULL AND name != ''",
        ),
        500,
    );
    section(
        &mut out,
        "Meeting notes (the newest, cut)",
        &rows(
            db,
            "SELECT title, substr(notes, 1, 700) FROM meetings WHERE notes IS NOT NULL AND notes != ''
             ORDER BY started_at DESC LIMIT 8",
        ),
        6000,
    );
    // What the person told her to remember (A22.7): her corrections become the reference's own.
    section(
        &mut out,
        "What the person told the assistant to remember",
        &rows(db, "SELECT kind, text FROM assistant_memory ORDER BY id"),
        3000,
    );
    section(
        &mut out,
        "Daybook stand-ups (the newest days)",
        &rows(
            db,
            "SELECT day, substr(standup, 1, 1200) FROM days WHERE standup IS NOT NULL AND standup != ''
             ORDER BY day DESC LIMIT 7",
        ),
        9000,
    );
    out
}

pub fn path(paths: &Paths) -> std::path::PathBuf {
    paths.data_dir.join("knowledge.md")
}

pub fn build(paths: &Paths) -> anyhow::Result<std::process::ExitCode> {
    let cfg = katniss_core::settings::load(paths)?;
    let db = katniss_core::db::open(&paths.db_file())?;
    let facts = facts(&db);
    let client = katniss_llm::Client::new(&cfg.llm, paths);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    eprintln!("Facts: {} kB; asking the model once…", facts.len() / 1024);
    let reply = client
        .stream_text(
            &db,
            &katniss_llm::TextCall {
                purpose: "assistant_knowledge",
                system: SYSTEM,
                input: &facts,
                effort: "high",
            },
            &mut |_| {},
            &AtomicBool::new(false),
            now,
        )
        .map_err(|e| anyhow::anyhow!("{e:?}"))?;
    let text = katniss_core::redact::redact(&reply.text).text;
    let p = path(paths);
    std::fs::write(&p, format!("{}\n", text.trim()))?;
    println!(
        "Wrote {} ({} kB, {} {}).",
        p.display(),
        text.len() / 1024,
        reply.provider,
        reply.model
    );
    Ok(std::process::ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A22.13: what the model reads has no email addresses, stays capped, and carries what she was told to remember.
    #[test]
    fn the_facts_have_no_addresses_stay_capped_and_carry_her_memory() {
        let mut db = Connection::open_in_memory().unwrap();
        katniss_core::db::migrate(&mut db).unwrap();
        for i in 0..400 {
            db.execute(
                "INSERT INTO meetings(id, title, attendees, started_at, state)
                 VALUES(?1, ?2, 'jazer@acme.example, Robin', ?3, 'done')",
                rusqlite::params![
                    format!("m{i}"),
                    format!("Weekly sync {i} (ops@acme.example)"),
                    i
                ],
            )
            .unwrap();
        }
        db.execute(
            "INSERT INTO assistant_memory(kind, text, created_at, updated_at) VALUES('alias', 'Sagar is Sasha', 0, 0)",
            [],
        )
        .unwrap();
        let f = facts(&db);
        assert!(!f.contains("@acme.example"), "{f}");
        assert!(f.contains("[email]"));
        assert!(f.contains("Sagar is Sasha"));
        assert!(f.contains("(more not shown)") || f.len() < 40_000);
        assert!(f.len() < 40_000, "{} bytes", f.len());
    }
}
