//! The Daybook: evidence for a day, the prompt contract, and rendering a model answer into a note whose
//! every link points at something real (PLAN A4.3). No model is called here.

use std::path::PathBuf;

use katniss_core::day::DayClock;
use katniss_vault::daybook::{self, finish, gather, schema, up_to_date};
use katniss_vault::notes::Ctx;
use katniss_vault::Vault;
use rusqlite::{params, Connection};
use serde_json::{json, Value};

// 2026-11-18 14:32 IST
const T: i64 = 1_794_992_520;

struct Fx {
    root: PathBuf,
    conn: Connection,
    clock: DayClock,
}

impl Fx {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("katniss-day-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let conn = katniss_core::db::open_in_memory().unwrap();
        conn.execute("INSERT INTO projects(id, key, name, created_at) VALUES(1, 'github.com/o/plat', 'plat', 0)", []).unwrap();
        conn.execute("INSERT INTO projects(id, key, name, excluded, created_at) VALUES(2, 'github.com/o/secret', 'secret', 1, 0)", []).unwrap();
        conn.execute("INSERT INTO features(id, project_id, slug, title, status, first_ts, last_ts) VALUES(1, 1, 'ad-1854', 'Publishing order fulfilment', 'active', ?1, ?1)", [T]).unwrap();
        let summary = json!({
            "title": "Fix service fee on resubmit", "goal": "Make the service fee apply once.", "outcome": "done",
            "what_changed": ["`applyFee()` now checks `paid_at`"], "decisions": ["Charge on first submit only"],
            "follow_ups": ["Backfill old invoices"], "files": ["apps/web/fee.ts"], "tickets": ["AD-1854"]
        })
        .to_string();
        for (id, project, feature) in [("claude:s1", 1, 1), ("claude:x1", 2, 0)] {
            conn.execute(
                "INSERT INTO sessions(id, tool, project_id, branch, title, started_at, last_at, turns, settled, summary, feature_id)
                 VALUES(?1, 'claude', ?2, 'fix/ad-1854-pro', 'raw', ?3, ?4, 12, 1, ?5, NULLIF(?6, 0))",
                params![id, project, T, T + 3600, summary, feature],
            )
            .unwrap();
        }
        conn.execute("INSERT INTO commits(sha, project_id, ts, subject, files, insertions, deletions) VALUES('abc1234567890', 1, ?1, 'fix(web): apply service fee once', 3, 20, 4)", [T + 1800]).unwrap();
        conn.execute("INSERT INTO commits(sha, project_id, ts, subject, superseded_by) VALUES('dup1234567890', 1, ?1, 'fix(web): apply service fee once', 'abc1234567890')", [T + 1900]).unwrap();
        for (sha, ts) in [("abc1234567890", T + 1800), ("dup1234567890", T + 1900)] {
            conn.execute(
                "INSERT INTO events(ts, day, kind, source, source_ref, project_id, feature_id, payload) VALUES(?1, '2026-11-18', 'commit', 'git', ?2, 1, 1, ?3)",
                params![ts, sha, json!({"sha": sha, "subject": "fix(web): apply service fee once"}).to_string()],
            )
            .unwrap();
        }
        conn.execute("INSERT INTO prs(id, project_id, number, title, body, state, branch, base, created_at, url) VALUES('github.com/o/plat#7', 1, 7, 'Apply service fee once', 'Body   text', 'open', 'fix/x', 'main', ?1, 'https://github.com/o/plat/pull/7')", [T]).unwrap();
        conn.execute("INSERT INTO events(ts, day, kind, source, source_ref, project_id, feature_id, payload) VALUES(?1, '2026-11-18', 'pr_open', 'github', 'o7', 1, 1, ?2)", params![T + 3000, json!({"pr": "github.com/o/plat#7"}).to_string()]).unwrap();
        Self {
            root,
            conn,
            clock: DayClock::new(
                chrono_tz::Asia::Kolkata,
                chrono::NaiveTime::from_hms_opt(4, 0, 0).unwrap(),
            ),
        }
    }
    fn ctx(&self) -> Ctx<'_> {
        Ctx {
            conn: &self.conn,
            clock: &self.clock,
            root: "Katniss",
            daybook_dir: "Daybook",
        }
    }
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn answer() -> Value {
    json!({
        "summary": [{"text": "The service fee now applies once.", "refs": ["S1", "C1", "S99"]}],
        "projects": [{"project": "plat", "features": [{
            "title": "service fee on resubmit", "state": "in_review",
            "why": "Resubmitting charged the fee twice.",
            "what_changed": ["`applyFee()` checks `paid_at`", "Regression test added"],
            "how": "Idempotent check before charging.", "next": "Backfill old invoices.",
            "refs": ["F1", "S1", "C1", "R1", "Z9"]}]}],
        "decisions": [{"text": "Charge on first submit only.", "reason": "resubmits are corrections", "rejected": "charging per resubmit", "refs": ["S1"]}],
        "open_loops": [{"text": "Backfill old invoices", "refs": ["S1"]}],
        "standup": {"yesterday": "Fixed the service fee.", "today": "Backfill invoices.", "blockers": ""}
    })
}

#[test]
fn the_evidence_names_everything_with_references_and_leaves_out_excluded_projects_and_duplicates() {
    let fx = Fx::new("evidence");
    let ev = gather(&fx.ctx(), "2026-11-18").unwrap().unwrap();
    for want in [
        "DAY 2026-11-18",
        "## PROJECT plat",
        "### FEATURE F1: Publishing order fulfilment (status active)",
        "SESSION S1 [claude, 14:32–15:32, outcome done]: Fix service fee on resubmit",
        "  goal: Make the service fee apply once.",
        "- `applyFee()` now checks `paid_at`",
        "COMMIT C1 abc12345 15:02 fix(web): apply service fee once (3 files, +20 −4)",
        "PR R1 #7 \"Apply service fee once\" (state open, branch fix/x; today: opened)",
        "description: Body text",
    ] {
        assert!(ev.text.contains(want), "missing {want:?} in\n{}", ev.text);
    }
    assert!(
        !ev.text.contains("dup12345"),
        "the rewritten copy is hidden"
    );
    assert!(!ev.text.contains("secret"), "excluded project");
    assert_eq!(ev.targets.len(), 4, "S1 C1 R1 F1: {:?}", ev.targets.keys());
    // Same data, same hash; a quiet day has no evidence at all.
    assert_eq!(
        ev.hash,
        gather(&fx.ctx(), "2026-11-18").unwrap().unwrap().hash
    );
    assert!(gather(&fx.ctx(), "2026-11-17").unwrap().is_none());
    assert!(gather(&fx.ctx(), "not a date").unwrap().is_none());
}

#[test]
fn the_schema_accepts_a_good_answer_and_rejects_a_malformed_one() {
    assert_eq!(katniss_llm::schema::validate(&schema(), &answer()), Ok(()));
    let mut bad = answer();
    bad["projects"][0]["features"][0]["state"] = json!("finished");
    assert!(katniss_llm::schema::validate(&schema(), &bad).is_err());
    let mut bad = answer();
    bad["standup"].as_object_mut().unwrap().remove("today");
    assert!(katniss_llm::schema::validate(&schema(), &bad).is_err());
}

#[test]
fn the_note_has_the_plan_layout_real_links_and_drops_references_the_model_invented() {
    let fx = Fx::new("render");
    let ev = gather(&fx.ctx(), "2026-11-18").unwrap().unwrap();
    let r = daybook::render(&fx.ctx(), &ev, &answer(), "");
    assert_eq!(r.dropped_refs, 2, "S99 and Z9");
    let body = &r.note.regions[0].1;
    for want in [
        "## Summary\n- The service fee now applies once. ([[Katniss/Sessions/2026/11/2026-11-18 1432 claude · Fix service fee on resubmit|Fix service fee on resubmit]] · [`abc12345`](https://github.com/o/plat/commit/abc1234567890))",
        "## What moved\n### plat\n#### service fee on resubmit · in review",
        "**Why:** Resubmitting charged the fee twice.",
        "**What changed:**\n- `applyFee()` checks `paid_at`\n- Regression test added",
        "**How:** Idempotent check before charging.",
        "**State / next:** Backfill old invoices.",
        "Evidence: [[Katniss/Features/plat/Publishing order fulfilment|Publishing order fulfilment]] · [[Katniss/Sessions/",
        "[#7](https://github.com/o/plat/pull/7)",
        "## Decisions\n- Charge on first submit only. Reason: resubmits are corrections. Rejected: charging per resubmit.",
        "## Open loops\n- Backfill old invoices",
        "## Standup\n**Yesterday:** Fixed the service fee. **Today:** Backfill invoices. **Blockers:** none",
    ] {
        assert!(body.contains(want), "missing {want:?} in\n{body}");
    }
    assert!(!body.contains("S99") && !body.contains("Z9"));
    assert_eq!(
        r.standup,
        "**Yesterday:** Fixed the service fee. **Today:** Backfill invoices. **Blockers:** none"
    );
    assert_eq!(r.note.path, PathBuf::from("Daybook/2026/2026-11-18.md"));
    // A draft says so.
    let d = daybook::render(&fx.ctx(), &ev, &answer(), "Draft");
    assert!(d.note.regions[0].1.starts_with("_Draft_\n\n## Summary"));
}

#[test]
fn finishing_writes_beside_a_maestro_daybook_and_remembers_the_evidence_so_nothing_is_asked_twice()
{
    let fx = Fx::new("finish");
    let vault = Vault::new(&fx.root);
    let maestro = "# 2026-11-18\n\n<!-- maestro-daybook:2026-11-18:start -->\nold recap\n<!-- maestro-daybook:2026-11-18:end -->\n";
    std::fs::create_dir_all(fx.root.join("Daybook/2026")).unwrap();
    std::fs::write(fx.root.join("Daybook/2026/2026-11-18.md"), maestro).unwrap();
    let ev = gather(&fx.ctx(), "2026-11-18").unwrap().unwrap();
    assert!(!up_to_date(&fx.conn, &vault, &ev).unwrap());
    let (out, _) = finish(&fx.ctx(), &vault, &ev, &answer(), "", 5).unwrap();
    assert_eq!(out, katniss_vault::Outcome::Updated);
    let text = std::fs::read_to_string(fx.root.join("Daybook/2026/2026-11-18.md")).unwrap();
    assert!(text.starts_with(maestro) && text.contains("<!-- katniss:begin daybook -->"));
    assert!(up_to_date(&fx.conn, &vault, &ev).unwrap());
    // New evidence (another commit that day) → not up to date any more.
    fx.conn.execute("INSERT INTO events(ts, day, kind, source, source_ref, project_id, feature_id, payload) VALUES(?1, '2026-11-18', 'commit', 'git', 'zzz', 1, 1, ?2)", params![T + 5000, json!({"sha": "zzz1234567890", "subject": "more"}).to_string()]).unwrap();
    let ev2 = gather(&fx.ctx(), "2026-11-18").unwrap().unwrap();
    assert!(!up_to_date(&fx.conn, &vault, &ev2).unwrap());
    // The written Daybook is a region like any other: an edit inside it isn't overwritten.
    std::fs::write(
        fx.root.join("Daybook/2026/2026-11-18.md"),
        text.replace("The service fee now applies once.", "mine"),
    )
    .unwrap();
    let (out, _) = finish(&fx.ctx(), &vault, &ev2, &answer(), "Updated 17:05", 6).unwrap();
    assert!(
        matches!(out, katniss_vault::Outcome::UserEdited(_)),
        "{out:?}"
    );
}

#[test]
fn a_session_resumed_from_an_earlier_day_is_a_stub_and_filler_reasons_are_not_printed() {
    let fx = Fx::new("resumed");
    // Started three days before, with two prompts on 2026-11-18 (T) and a summary full of old work.
    let old = T - 3 * 86_400;
    fx.conn
        .execute(
            "INSERT INTO sessions(id, tool, project_id, title, started_at, last_at, turns, settled, summary, feature_id)
             VALUES('claude:old', 'claude', 1, 'raw', ?1, ?2, 30, 1, ?3, 1)",
            params![
                old,
                T + 60,
                json!({"title": "Old rollout", "goal": "roll it out", "outcome": "done",
                       "what_changed": ["ANCIENT-CHANGE"], "decisions": [], "follow_ups": [], "files": [], "tickets": []})
                .to_string()
            ],
        )
        .unwrap();
    for (uid, ts) in [("a", T + 10), ("b", T + 20), ("c", old + 5)] {
        fx.conn
            .execute(
                "INSERT INTO session_turns(session_id, uid, ts, role, text) VALUES('claude:old', ?1, ?2, 'user', 'x')",
                params![uid, ts],
            )
            .unwrap();
    }
    let ev = gather(&fx.ctx(), "2026-11-18").unwrap().unwrap();
    assert!(
        ev.text.contains(
            "RESUMED SESSION S1 [claude, started 2026-11-15, 2 prompts today]: Old rollout"
        ),
        "{}",
        ev.text
    );
    assert!(
        !ev.text.contains("ANCIENT-CHANGE"),
        "an old session's work is not today's"
    );
    // On its own start day it is a full session.
    let day0 = gather(&fx.ctx(), "2026-11-15").unwrap().unwrap();
    assert!(day0.text.contains("SESSION S1 [claude") && day0.text.contains("ANCIENT-CHANGE"));
    // Resumed with no prompts that day: not mentioned at all.
    assert!(!gather(&fx.ctx(), "2026-11-16")
        .unwrap()
        .is_some_and(|e| e.text.contains("Old rollout")));

    let mut a = answer();
    a["decisions"][0]["reason"] = json!("Evidence gives no further reason.");
    a["decisions"][0]["rejected"] = json!("");
    let body = daybook::render(&fx.ctx(), &ev, &a, "").note.regions[0]
        .1
        .clone();
    assert!(body.contains("- Charge on first submit only. ("), "{body}");
    assert!(!body.contains("Reason:") && !body.contains("Rejected:"));
}

#[test]
fn a_day_with_a_finished_meeting_lists_it_from_the_database_and_only_that_day_changes_its_hash() {
    let fx = Fx::new("meetings");
    let before = gather(&fx.ctx(), "2026-11-18").unwrap().unwrap();
    assert!(before.meetings.is_empty());
    let notes = json!({"summary": ["They walked through the release plan.", "QA gaps remain."],
        "decisions": [{"text": "Freeze the branch on Wednesday", "at": "10:00"}], "action_items": [], "open_questions": [],
        "topics": [], "features_mentioned": [], "language_mix": "en"});
    fx.conn
        .execute(
            "INSERT INTO meetings(id, title, started_at, ended_at, state, notes, attendees)
             VALUES('m1', 'Weekly sync', ?1, ?2, 'done', ?3, '[\"Sasha\",\"Mara\"]')",
            params![T - 600, T + 1500, notes.to_string()],
        )
        .unwrap();
    // A meeting on another day, and one still being processed, are not in this day.
    fx.conn.execute("INSERT INTO meetings(id, title, started_at, state, notes) VALUES('m2', 'Other day', ?1, 'done', ?2)", params![T + 3 * 86_400, notes.to_string()]).unwrap();
    fx.conn.execute("INSERT INTO meetings(id, title, started_at, state) VALUES('m3', 'Working', ?1, 'transcribing')", params![T]).unwrap();
    let after = gather(&fx.ctx(), "2026-11-18").unwrap().unwrap();
    assert_ne!(
        before.hash, after.hash,
        "the day is regenerated when a meeting is added"
    );
    assert_eq!(
        before.text, after.text,
        "the model is not shown the meeting: the section is written from the database"
    );
    for want in [
        "- **14:22 Weekly sync** (35 min, with Sasha, Mara) · [[Katniss/Meetings/2026/",
        "|notes]]",
        "  - They walked through the release plan.",
        "  - Decision: Freeze the branch on Wednesday",
    ] {
        assert!(after.meetings.contains(want), "{want}\n{}", after.meetings);
    }
    assert!(!after.meetings.contains("Other day") && !after.meetings.contains("Working"));
    let r = daybook::render(&fx.ctx(), &after, &answer(), "");
    let body = &r.note.regions[0].1;
    let at = |s: &str| body.find(s).unwrap_or_else(|| panic!("{s}\n{body}"));
    assert!(
        at("## Decisions") < at("## Meetings") && at("## Meetings") < at("## Standup"),
        "the plan's order"
    );
    let none = daybook::render(&fx.ctx(), &before, &answer(), "");
    assert!(!none.note.regions[0].1.contains("## Meetings"));
}

#[test]
fn slack_and_email_sections_come_from_the_database_and_digests_and_late_mail_changes_only_its_day()
{
    let fx = Fx::new("connect");
    let before = gather(&fx.ctx(), "2026-11-18").unwrap().unwrap();
    assert!(
        before.slack.is_empty() && before.email.is_empty(),
        "nothing tracked, no sections"
    );

    fx.conn.execute("INSERT INTO selections(integration, kind, ref, label, created_at) VALUES('slack','channel','C1','#dev',1)", []).unwrap();
    // Quiet day: the section says so.
    let quiet = gather(&fx.ctx(), "2026-11-18").unwrap().unwrap();
    assert!(
        quiet
            .slack
            .contains("Nothing in the conversations you follow"),
        "{}",
        quiet.slack
    );

    fx.conn.execute(
        "INSERT INTO slack_messages(channel_id, ts, ts_s, channel_name, channel_kind, user_name, text, permalink, mine, mentions_me, created_at)
         VALUES('C1','1794992600.000100',?1,'dev','public','Pia','ship friday?','https://x.slack.com/p1',0,1,1),
               ('C1','1794992700.000100',?2,'dev','public','me','yes','https://x.slack.com/p2',1,0,1)",
        params![T + 80, T + 180],
    ).unwrap();
    let counts = gather(&fx.ctx(), "2026-11-18").unwrap().unwrap();
    assert!(
        counts
            .slack
            .contains("**#dev** (2 messages, 1 yours, 1 mentioning you)"),
        "{}",
        counts.slack
    );
    assert!(!counts.slack.contains("link"), "no digest yet: counts only");
    fx.conn.execute(
        "INSERT INTO digests(day, kind, input_hash, body, created_at) VALUES('2026-11-18','slack','h',?1,1)",
        [json!({"items": [{"conv": "C1", "kind": "decision", "line": "Pia and you agreed to ship on Friday.", "permalink": "https://x.slack.com/p1"}]}).to_string()],
    ).unwrap();
    let with = gather(&fx.ctx(), "2026-11-18").unwrap().unwrap();
    assert!(
        with.slack.contains(
            "- Decision: Pia and you agreed to ship on Friday. ([link](https://x.slack.com/p1))"
        ),
        "{}",
        with.slack
    );
    assert_ne!(with.hash, counts.hash, "a new digest regenerates that day");

    fx.conn.execute(
        "INSERT INTO gmail_messages(id, thread_id, ts, from_addr, from_name, subject, reason, verdict, url, created_at)
         VALUES('g1','t1',?1,'p@acme.com','Pia N','Contract','deadline Friday','important','https://mail.google.com/t1',1),
               ('g2','t2',?1,'deals@x.com','Deals','50% off','bulk','ignore',NULL,1)",
        [T + 100],
    ).unwrap();
    fx.conn.execute(
        "INSERT INTO gmail_messages(id, thread_id, ts, to_addrs, subject, sent, verdict, created_at) VALUES('g3','t1',?1,'p@acme.com','Re: Contract',1,'sent',1)",
        [T + 400],
    ).unwrap();
    let mail = gather(&fx.ctx(), "2026-11-18").unwrap().unwrap();
    assert!(
        mail.email.contains("**")
            && mail.email.contains(
                "Contract** from Pia N: deadline Friday ([mail](https://mail.google.com/t1))"
            ),
        "{}",
        mail.email
    );
    assert!(mail
        .email
        .contains("- Sent: Re: Contract \u{2192} p@acme.com"));
    assert!(
        !mail.email.contains("50% off"),
        "ignored mail is not logged"
    );
    let body = daybook::render(&fx.ctx(), &mail, &answer(), "")
        .note
        .regions[0]
        .1
        .clone();
    let at = |s: &str| body.find(s).unwrap_or_else(|| panic!("{s}\n{body}"));
    assert!(
        at("## Slack") < at("## Email") && at("## Email") < at("## Standup"),
        "{body}"
    );
    // Another day isn't touched.
    assert!(gather(&fx.ctx(), "2026-11-17").unwrap().is_none());
}
