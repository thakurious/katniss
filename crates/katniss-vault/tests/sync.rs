//! The whole vault from a fixture database: notes, links, bases, canvas, idempotence, user edits and
//! excluded projects (PLAN A4 acceptance, the parts that need no model).

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

use katniss_core::day::DayClock;
use katniss_vault::notes::Ctx;
use katniss_vault::sync;
use katniss_vault::Vault;
use rusqlite::{params, Connection};
use serde_json::json;

// 2026-11-18 14:32 IST
const T: i64 = 1_794_992_520;

struct Fx {
    root: PathBuf,
    conn: Connection,
    clock: DayClock,
}

impl Fx {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("katniss-sync-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let conn = katniss_core::db::open_in_memory().unwrap();
        conn.execute(
            "INSERT INTO projects(id, key, name, created_at) VALUES(1, 'github.com/o/plat', 'plat', 0)",
            [],
        )
        .unwrap();
        conn.execute("INSERT INTO projects(id, key, name, excluded, created_at) VALUES(2, 'github.com/o/secret', 'secret', 1, 0)", []).unwrap();
        conn.execute(
            "INSERT INTO features(id, project_id, slug, title, status, first_ts, last_ts)
             VALUES(1, 1, 'ad-1854', 'Publishing order fulfilment', 'active', ?1, ?2)",
            params![T, T + 7200],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO features(id, project_id, slug, title, status, first_ts, last_ts)
             VALUES(2, 2, 'sec', 'Secret thing', 'active', ?1, ?1)",
            [T],
        )
        .unwrap();
        let summary = json!({
            "ref": "s1", "title": "Fix service fee on resubmit", "goal": "Make the service fee apply once.",
            "outcome": "done", "what_changed": ["`applyFee()` now checks `paid_at`", "Added a regression test"],
            "decisions": ["Charge on first submit only; rejected: charging per resubmit"],
            "follow_ups": ["Backfill old invoices"], "files": ["apps/web/fee.ts", "/tmp/scratch.py"],
            "feature_hint": "service fee", "project_hint": null, "people": [], "tickets": ["AD-1854"]
        })
        .to_string();
        for (id, project, feature) in [("claude:s1", 1, Some(1)), ("claude:x1", 2, Some(2))] {
            conn.execute(
                "INSERT INTO sessions(id, tool, project_id, branch, title, started_at, last_at, turns, settled, summary, feature_id)
                 VALUES(?1, 'claude', ?2, 'fix/ad-1854-pro', 'raw title', ?3, ?4, 12, 1, ?5, ?6)",
                params![id, project, T, T + 3600, summary, feature],
            )
            .unwrap();
        }
        conn.execute(
            "INSERT INTO events(ts, day, kind, source, source_ref, project_id, feature_id, payload)
             VALUES(?1, '2026-11-18', 'commit', 'git', 'abc1234567890', 1, 1, ?2)",
            params![
                T + 1800,
                json!({"sha": "abc1234567890", "subject": "fix(web): apply service fee once"})
                    .to_string()
            ],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO prs(id, project_id, number, title, body, state, branch, base, created_at, url, additions, deletions, review_state)
             VALUES('github.com/o/plat#7', 1, 7, 'Apply service fee once', 'Body text', 'open', 'fix/ad-1854-pro', 'main', ?1,
                    'https://github.com/o/plat/pull/7', 10, 2, 'approved')",
            [T + 3000],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO events(ts, day, kind, source, source_ref, project_id, feature_id, payload)
             VALUES(?1, '2026-11-18', 'pr_open', 'github', 'pr_open:7', 1, 1, ?2)",
            params![
                T + 3000,
                json!({"pr": "github.com/o/plat#7", "number": 7}).to_string()
            ],
        )
        .unwrap();
        Self {
            root,
            conn,
            clock: DayClock::new(
                chrono_tz::Asia::Kolkata,
                chrono::NaiveTime::from_hms_opt(4, 0, 0).unwrap(),
            ),
        }
    }

    fn run(&self) -> sync::Stats {
        let c = Ctx {
            conn: &self.conn,
            clock: &self.clock,
            root: "Katniss",
            daybook_dir: "Daybook",
        };
        sync::run(
            &c,
            &Vault::new(&self.root),
            T + 86_400,
            &AtomicBool::new(false),
        )
        .unwrap()
    }

    fn read(&self, rel: &str) -> String {
        std::fs::read_to_string(self.root.join(rel)).unwrap()
    }
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

#[test]
fn the_fixture_becomes_linked_notes_bases_and_a_canvas() {
    let fx = Fx::new("all");
    let st = fx.run();
    assert!(st.errors.is_empty(), "{st:?}");
    // home, project, feature, session, PR = 5 notes.
    assert_eq!(st.created, 5, "{st:?}");
    assert_eq!(st.canvases, 1);

    let session =
        fx.read("Katniss/Sessions/2026/11/2026-11-18 1432 claude · Fix service fee on resubmit.md");
    assert!(session.starts_with(
        "---\nkatniss_id: \"session:claude:s1\"\ntype: session\nproject: plat\ndate: 2026-11-18\ntools: [claude]\nstatus: done\nfeature: ad-1854\ntags: [ad-1854]\n---\n"
    ), "{session}");
    for want in [
        "> done · 12 prompts · claude · 14:32 to 15:32",
        "## Goal\nMake the service fee apply once.",
        "- `applyFee()` now checks `paid_at`",
        "- Charge on first submit only; rejected: charging per resubmit",
        "- Backfill old invoices",
        "- `apps/web/fee.ts`",
        "- Feature: [[Katniss/Features/plat/Publishing order fulfilment|Publishing order fulfilment]]",
        "- Project: [[Katniss/Projects/plat|plat]]",
        "- Day: [[Daybook/2026/2026-11-18|2026-11-18]]",
        "- Branch: `fix/ad-1854-pro`",
        "- [`abc12345`](https://github.com/o/plat/commit/abc1234567890) fix(web): apply service fee once",
    ] {
        assert!(session.contains(want), "missing {want:?} in\n{session}");
    }
    assert!(
        !session.contains("/tmp/scratch.py"),
        "scratch paths are noise"
    );

    let feature = fx.read("Katniss/Features/plat/Publishing order fulfilment.md");
    for want in [
        "status: active",
        "**Status:** active · 2026-11-18 to 2026-11-18 · 1 session · 1 commit · 1 PR",
        "[[Katniss/PRs/plat/PR 7 Apply service fee once|#7 Apply service fee once]] · open",
        "(done) Make the service fee apply once.",
        "### 2026-11-18",
        "14:32 session [[Katniss/Sessions/2026/11/2026-11-18 1432 claude · Fix service fee on resubmit|Fix service fee on resubmit]]",
        "opened PR #7 Apply service fee once",
    ] {
        assert!(feature.contains(want), "missing {want:?} in\n{feature}");
    }

    let pr = fx.read("Katniss/PRs/plat/PR 7 Apply service fee once.md");
    assert!(pr.contains("`fix/ad-1854-pro` → `main` · +10 −2 · review: approved"));
    assert!(pr.contains("[Open on GitHub](https://github.com/o/plat/pull/7)"));

    let project = fx.read("Katniss/Projects/plat.md");
    assert!(project.contains(
        "[[Katniss/Features/plat/Publishing order fulfilment|Publishing order fulfilment]] · active"
    ));
    let home = fx.read("Katniss/Home.md");
    assert!(
        home.contains("![[Katniss/Bases/Features.base]]")
            && home.contains("[[Katniss/Projects/plat|plat]]")
    );
    assert!(fx
        .read("Katniss/Bases/Features.base")
        .contains("type == \"feature\""));

    let canvas: serde_json::Value =
        serde_json::from_str(&fx.read("Katniss/Canvas/plat.canvas")).unwrap();
    assert_eq!(
        canvas["nodes"][1]["file"],
        "Katniss/Features/plat/Publishing order fulfilment.md"
    );
}

#[test]
fn an_excluded_project_leaves_no_trace_in_the_vault() {
    let fx = Fx::new("excluded");
    fx.run();
    let mut all = String::new();
    let mut stack = vec![fx.root.clone()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else {
                all.push_str(&p.to_string_lossy());
                all.push_str(&std::fs::read_to_string(&p).unwrap_or_default());
            }
        }
    }
    assert!(
        !all.contains("secret") && !all.contains("Secret thing"),
        "{all}"
    );
}

#[test]
fn a_second_run_writes_nothing_and_a_data_change_updates_only_what_it_touches() {
    let fx = Fx::new("idem");
    fx.run();
    let p = fx
        .root
        .join("Katniss/Features/plat/Publishing order fulfilment.md");
    let before = std::fs::metadata(&p).unwrap().modified().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(20));
    let again = fx.run();
    assert_eq!(
        (again.created, again.updated, again.canvases),
        (0, 0, 0),
        "{again:?}"
    );
    assert_eq!(again.unchanged, 5);
    assert_eq!(std::fs::metadata(&p).unwrap().modified().unwrap(), before);

    fx.conn
        .execute("UPDATE features SET status='merged' WHERE id=1", [])
        .unwrap();
    let st = fx.run();
    assert!(st.updated >= 1 && st.created == 0, "{st:?}");
    assert!(fx
        .read("Katniss/Features/plat/Publishing order fulfilment.md")
        .contains("status: merged"));
}

#[test]
fn an_edit_inside_a_region_becomes_an_inbox_item_and_the_text_stays() {
    let fx = Fx::new("edit");
    fx.run();
    let rel = "Katniss/Features/plat/Publishing order fulfilment.md";
    let text = fx
        .read(rel)
        .replace("**Status:** active", "**Status:** active (my words)");
    std::fs::write(fx.root.join(rel), text).unwrap();
    fx.conn
        .execute("UPDATE features SET title='A new title' WHERE id=1", [])
        .unwrap();
    fx.conn
        .execute("UPDATE features SET status='merged' WHERE id=1", [])
        .unwrap();
    let st = fx.run();
    assert_eq!(st.user_edited, 1, "{st:?}");
    assert!(fx.read(rel).contains("active (my words)"));
    let (kind, title): (String, String) = fx
        .conn
        .query_row(
            "SELECT kind, title FROM inbox WHERE kind='vault_edit'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(kind, "vault_edit");
    assert!(title.contains("You edited the generated part"), "{title}");
    // Asking again doesn't duplicate the item.
    fx.run();
    let n: i64 = fx
        .conn
        .query_row(
            "SELECT count(*) FROM inbox WHERE kind='vault_edit'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(n, 1);
}

/// Every file of the generated fixture vault, relative path → text.
fn tree(root: &std::path::Path) -> std::collections::BTreeMap<String, String> {
    let mut out = std::collections::BTreeMap::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else {
                let rel = p.strip_prefix(root).unwrap().to_string_lossy().into_owned();
                out.insert(rel, std::fs::read_to_string(&p).unwrap());
            }
        }
    }
    out
}

/// A4 acceptance: the generated vault of the fixture day matches the golden files byte for byte (the
/// notes carry no timestamps of their own). `UPDATE_GOLDEN=1 cargo test -p katniss-vault` rewrites them
/// after a deliberate change to a template.
#[test]
fn the_generated_vault_matches_the_golden_files() {
    let fx = Fx::new("golden");
    fx.run();
    let got = tree(&fx.root);
    let golden = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden");
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        let _ = std::fs::remove_dir_all(&golden);
        for (rel, text) in &got {
            let p = golden.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
    }
    let want = tree(&golden);
    assert_eq!(
        got.keys().collect::<Vec<_>>(),
        want.keys().collect::<Vec<_>>(),
        "the set of files differs from tests/golden"
    );
    for (rel, text) in &got {
        assert_eq!(text, &want[rel], "{rel} differs from its golden file");
    }
}
