//! The note for one meeting (PLAN A6.8): summary, decisions, action items, open questions and topics in
//! the summary region, links, and the transcript in a collapsed callout. Built from what the meeting
//! job stored; nothing here calls a model.

use std::fmt::Write as _;

use katniss_core::meetings::mmss;
use katniss_core::meetings::{self, Meeting, Segment};
use rusqlite::Connection;
use serde_json::Value as Json;

use crate::notes::{bullets, plural, strings, Ctx};
use crate::{Note, Value};

pub fn note_id(id: &str) -> String {
    format!("meeting:{id}")
}

/// `Segment`'s best text: the cleaned line when there is one.
fn text(s: &Segment) -> &str {
    s.clean
        .as_deref()
        .filter(|c| !c.is_empty())
        .unwrap_or(&s.raw)
}

/// The transcript as a collapsed Obsidian callout: one `[mm:ss] **Speaker:** text` line each.
pub fn transcript_callout(segs: &[Segment]) -> String {
    let mut out = String::from("> [!note]- Transcript\n");
    for s in segs {
        let who = s.speaker.as_deref().unwrap_or(&s.track);
        let _ = writeln!(
            out,
            "> [{}] **{who}:** {}",
            mmss(s.start_ms),
            text(s).replace('\n', " ")
        );
    }
    out
}

/// The note, or None for a meeting that has no notes yet.
pub fn note(c: &Ctx<'_>, conn: &Connection, id: &str) -> rusqlite::Result<Option<Note>> {
    let Some(m) = meetings::get(conn, id)? else {
        return Ok(None);
    };
    let Some(n) = m.notes.clone().filter(|_| m.state == "done") else {
        return Ok(None);
    };
    let segs = meetings::segments(conn, id)?;
    Ok(Some(build(c, &m, &n, &segs)))
}

pub fn build(c: &Ctx<'_>, m: &Meeting, n: &Json, segs: &[Segment]) -> Note {
    let day = c.date(m.started_at);
    let mins = m.ended_at.map_or(0, |e| ((e - m.started_at) / 60).max(0));
    let title = if m.title.is_empty() {
        "Meeting"
    } else {
        &m.title
    };

    let mut head = format!(
        "> {} · {}{}\n",
        c.local(m.started_at).format("%a %-d %b %H:%M"),
        if mins > 0 {
            format!("{mins} min")
        } else {
            "short".into()
        },
        if m.attendees.is_empty() {
            String::new()
        } else {
            format!(" · {}", m.attendees.join(", "))
        }
    );
    if let Some(d) = m.description.as_deref() {
        let _ = writeln!(head, "\n{}", d.replace('\n', "\n> "));
    }
    bullets(&mut head, "Summary", &strings(n, "summary"));
    let decisions: Vec<String> = n["decisions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|d| {
            Some(format!(
                "{} `{}`",
                d["text"].as_str()?,
                d["at"].as_str().unwrap_or("")
            ))
        })
        .collect();
    bullets(&mut head, "Decisions", &decisions);
    // Tasks proposed for the person; whether they were added to the todo list is in Katniss, not here.
    let actions: Vec<String> = n["action_items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|a| {
            let due = a["due"]
                .as_str()
                .map(|d| format!(" · due {d}"))
                .unwrap_or_default();
            Some(format!("{}{due}", a["text"].as_str()?))
        })
        .collect();
    bullets(&mut head, "Tasks for you", &actions);
    bullets(&mut head, "Open questions", &strings(n, "open_questions"));
    let topics: Vec<String> = n["topics"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| {
            let points = strings(t, "points");
            let mut s = format!(
                "**{}** `{}–{}`",
                t["title"].as_str()?,
                t["from"].as_str().unwrap_or(""),
                t["to"].as_str().unwrap_or("")
            );
            for p in points.iter().take(4) {
                let _ = write!(s, "\n  - {p}");
            }
            Some(s)
        })
        .collect();
    bullets(&mut head, "Topics", &topics);

    let mut links = format!(
        "- Day: {}\n",
        c.link(&format!("day:{day}"), &c.daybook_rel(&day), &day)
    );
    let feats = strings(n, "features_mentioned");
    if !feats.is_empty() {
        let _ = writeln!(links, "- Features discussed: {}", feats.join(", "));
    }
    if !segs.is_empty() {
        let _ = writeln!(
            links,
            "- {} of transcript below",
            plural(segs.len(), "line")
        );
    }

    let mut fm: Vec<(String, Value)> = vec![
        ("type".into(), "meeting".into()),
        ("date".into(), day.into()),
        ("status".into(), "done".into()),
    ];
    if !m.attendees.is_empty() {
        fm.push(("attendees".into(), Value::List(m.attendees.clone())));
    }
    if mins > 0 {
        fm.push(("duration_min".into(), Value::Int(mins)));
    }
    if let Some(l) = n["language_mix"].as_str() {
        fm.push(("language".into(), l.into()));
    }
    Note {
        id: note_id(&m.id),
        path: c.meeting_rel(m.started_at, title).into(),
        title: title.to_string(),
        frontmatter: fm,
        regions: vec![
            ("summary".into(), head),
            ("links".into(), links),
            ("transcript".into(), transcript_callout(segs)),
        ],
    }
}

/// The meeting's notes for a reader that draws Markdown itself (Katniss's preview, an agent through MCP): plain,
/// standard Markdown without Obsidian callouts, quotes, wiki links or indented lines. Summary, decisions, action items
/// (a task list), open questions, the notes by topic, then `## Transcript` with one paragraph per line said:
/// `**Speaker** · 03:12 — text`. At most `max_segments` lines of transcript.
pub fn preview_markdown(n: &Json, segs: &[Segment], max_segments: usize) -> String {
    let mut out = String::new();
    let section = |out: &mut String, heading: &str, items: &[String]| {
        if items.is_empty() {
            return;
        }
        let _ = write!(out, "## {heading}\n\n");
        for i in items {
            let _ = writeln!(out, "- {}", i.replace('\n', " "));
        }
        out.push('\n');
    };
    section(&mut out, "Summary", &strings(n, "summary"));
    let decisions: Vec<String> = n["decisions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|d| {
            let text = d["text"].as_str()?;
            Some(match d["at"].as_str().filter(|a| !a.is_empty()) {
                Some(at) => format!("{text} · {at}"),
                None => text.to_string(),
            })
        })
        .collect();
    section(&mut out, "Decisions", &decisions);
    let actions: Vec<String> = n["action_items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|a| {
            let due = a["due"]
                .as_str()
                .map(|d| {
                    chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d")
                        .map_or(d.to_string(), |x| x.format("%a %-d %b").to_string())
                })
                .map(|d| format!(" · due {d}"))
                .unwrap_or_default();
            Some(format!("[ ] {}{due}", a["text"].as_str()?))
        })
        .collect();
    section(&mut out, "Action items", &actions);
    section(&mut out, "Open questions", &strings(n, "open_questions"));
    let topics: Vec<&Json> = n["topics"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|t| t["title"].is_string())
        .collect();
    if !topics.is_empty() {
        out.push_str("## Notes\n\n");
        for t in topics {
            let span = match (t["from"].as_str(), t["to"].as_str()) {
                (Some(a), Some(b)) if !a.is_empty() => format!(" · {a}–{b}"),
                _ => String::new(),
            };
            let _ = write!(out, "### {}{span}\n\n", t["title"].as_str().unwrap_or(""));
            for p in strings(t, "points") {
                let _ = writeln!(out, "- {}", p.replace('\n', " "));
            }
            out.push('\n');
        }
    }
    if !segs.is_empty() {
        out.push_str("## Transcript\n\n");
        for s in segs.iter().take(max_segments) {
            let who = s.speaker.as_deref().unwrap_or(&s.track);
            let _ = write!(
                out,
                "**{who}** · {} — {}\n\n",
                mmss(s.start_ms),
                text(s).replace('\n', " ").trim()
            );
        }
        if segs.len() > max_segments {
            let _ = writeln!(
                out,
                "*The first {max_segments} of {} lines; the note in Obsidian has them all.*",
                segs.len()
            );
        }
    }
    out.trim_end().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use katniss_core::day::DayClock;
    use serde_json::json;

    fn clock() -> DayClock {
        DayClock::new(
            chrono_tz::Asia::Kolkata,
            chrono::NaiveTime::from_hms_opt(4, 0, 0).unwrap(),
        )
    }

    #[test]
    fn the_note_reads_like_notes_and_keeps_the_transcript_collapsed() {
        let conn = Connection::open_in_memory().unwrap();
        let clock = clock();
        let c = Ctx {
            conn: &conn,
            clock: &clock,
            root: "Katniss",
            daybook_dir: "Daybook",
        };
        let m = Meeting {
            id: "20261124-100000".into(),
            title: "Weekly sync".into(),
            started_at: 1_795_600_000,
            ended_at: Some(1_795_600_000 + 38 * 60),
            state: "done".into(),
            failed_step: None,
            error: None,
            progress: None,
            audio_dir: None,
            audio_deleted: false,
            language: None,
            note_path: None,
            attendees: vec!["Ronan".into()],
            description: Some("Sprint planning".into()),
            reviewed: false,
            details_saved: false,
            notes: None,
        };
        let n = json!({"summary":["We agreed to ship Friday."],
          "decisions":[{"text":"Ship Friday","at":"12:05"}],
          "action_items":[{"text":"Send mapping","quote":"I will send it","due":"2026-11-27","due_phrase":"by Friday","at":"13:00","project_hint":null},
                          {"text":"Check logs","quote":"I'll check","due":null,"due_phrase":null,"at":"14:00","project_hint":null}],
          "open_questions":["Who owns QA?"],
          "topics":[{"title":"Release","from":"00:00","to":"12:30","points":["Friday cut"]}],
          "features_mentioned":["Mandate retry"],"language_mix":"en"});
        let segs = vec![
            Segment {
                id: 1,
                track: "them".into(),
                start_ms: 3000,
                end_ms: 5000,
                speaker: Some("Them".into()),
                raw: "helo".into(),
                clean: Some("Hello.".into()),
            },
            Segment {
                id: 2,
                track: "me".into(),
                start_ms: 6000,
                end_ms: 7000,
                speaker: Some("Me".into()),
                raw: "hi".into(),
                clean: None,
            },
        ];
        let note = build(&c, &m, &n, &segs);
        assert_eq!(note.id, "meeting:20261124-100000");
        let path = note.path.to_string_lossy().to_string();
        assert!(
            path.starts_with("Katniss/Meetings/2026/2026-11-") && path.ends_with("Weekly sync.md"),
            "{path}"
        );
        let summary = &note.regions[0].1;
        for want in [
            "38 min",
            "Ronan",
            "## Summary",
            "- We agreed to ship Friday.",
            "Ship Friday `12:05`",
            "## Tasks for you",
            "- Send mapping · due 2026-11-27",
            "- Check logs",
            "Sprint planning",
            "Who owns QA?",
            "**Release** `00:00–12:30`",
            "  - Friday cut",
        ] {
            assert!(summary.contains(want), "{want}\n{summary}");
        }
        let t = &note.regions[2].1;
        assert!(t.starts_with("> [!note]- Transcript\n"));
        assert!(t.contains("> [00:03] **Them:** Hello.") && t.contains("> [00:06] **Me:** hi"));
        assert!(note
            .frontmatter
            .iter()
            .any(|(k, v)| k == "duration_min" && *v == Value::Int(38)));
    }

    #[test]
    fn the_preview_is_plain_markdown_with_a_task_list_and_one_paragraph_per_line_said() {
        let n = json!({"summary": ["We agreed to ship Friday."], "decisions": [{"text": "Ship Friday", "at": "12:05"}],
          "action_items": [{"text": "Send mapping", "due": "2026-11-27"}, {"text": "Check logs", "due": null}],
          "open_questions": ["Who owns QA?"],
          "topics": [{"title": "Release", "from": "00:00", "to": "12:30", "points": ["Friday cut"]}]});
        let seg = |id, start_ms, who: &str, text: &str| Segment {
            id,
            track: "them".into(),
            start_ms,
            end_ms: start_ms + 1000,
            speaker: Some(who.into()),
            raw: text.into(),
            clean: None,
        };
        let segs = vec![
            seg(1, 192_000, "Jazer", "so we ship\nfriday"),
            seg(2, 200_000, "Me", "ok"),
        ];
        let md = preview_markdown(&n, &segs, 300);
        for want in [
            "## Summary\n\n- We agreed to ship Friday.",
            "## Decisions\n\n- Ship Friday · 12:05",
            "## Action items\n\n- [ ] Send mapping · due Fri 27 Nov\n- [ ] Check logs",
            "## Open questions\n\n- Who owns QA?",
            "## Notes\n\n### Release · 00:00–12:30\n\n- Friday cut",
            "## Transcript\n\n**Jazer** · 03:12 — so we ship friday\n\n**Me** · 03:20 — ok",
        ] {
            assert!(md.contains(want), "{want}\n---\n{md}");
        }
        for line in md.lines() {
            assert!(!line.starts_with(' '), "an indented line: {line:?}");
            assert!(!line.starts_with('>'), "a quote: {line:?}");
            assert!(!line.contains("[["), "a wiki link: {line:?}");
            assert!(!line.contains('`'), "code marks: {line:?}");
        }
        let short = preview_markdown(&json!({}), &segs, 1);
        assert!(
            short.starts_with("## Transcript")
                && short.ends_with("the note in Obsidian has them all.*"),
            "{short}"
        );
    }
}
