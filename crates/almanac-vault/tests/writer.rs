//! The vault writer on a scratch vault (PLAN §1.9, A4.1 and the vault edge cases of Appendix A).

use std::path::{Path, PathBuf};

use almanac_vault::{Note, Outcome, Value, Vault};
use rusqlite::Connection;

struct T {
    root: PathBuf,
    conn: Connection,
    vault: Vault,
}

impl T {
    fn new(name: &str) -> Self {
        let root =
            std::env::temp_dir().join(format!("almanac-vault-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        Self {
            vault: Vault::new(&root),
            root,
            conn: almanac_core::db::open_in_memory().unwrap(),
        }
    }
    fn read(&self, rel: &str) -> String {
        std::fs::read_to_string(self.root.join(rel)).unwrap()
    }
    fn put(&self, rel: &str, text: &str) {
        let p = self.root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
    fn write(&self, n: &Note) -> Outcome {
        self.vault.write(&self.conn, n, 100).unwrap()
    }
}

impl Drop for T {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn note(id: &str, path: &str, regions: &[(&str, &str)]) -> Note {
    Note {
        id: id.into(),
        path: path.into(),
        title: "A title".into(),
        frontmatter: vec![
            ("type".into(), Value::Str("session".into())),
            ("project".into(), Value::Str("plat".into())),
        ],
        regions: regions
            .iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect(),
    }
}

fn mtime(p: &Path) -> std::time::SystemTime {
    std::fs::metadata(p).unwrap().modified().unwrap()
}

#[test]
fn a_new_note_has_frontmatter_a_title_and_marked_regions_and_no_temp_file_is_left() {
    let t = T::new("create");
    let n = note(
        "s1",
        "Almanac/Sessions/one.md",
        &[("summary", "Did a thing."), ("links", "- [[x]]")],
    );
    assert_eq!(t.write(&n), Outcome::Created);
    assert_eq!(
        t.read("Almanac/Sessions/one.md"),
        "---\nalmanac_id: s1\ntype: session\nproject: plat\n---\n\n# A title\n\n\
         <!-- almanac:begin summary -->\nDid a thing.\n<!-- almanac:end summary -->\n\n\
         <!-- almanac:begin links -->\n- [[x]]\n<!-- almanac:end links -->\n"
    );
    let left: Vec<_> = std::fs::read_dir(t.root.join("Almanac/Sessions"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(left, ["one.md"]);
}

#[test]
fn writing_the_same_note_again_touches_nothing() {
    let t = T::new("idem");
    let n = note("s1", "a/one.md", &[("summary", "Did a thing.")]);
    t.write(&n);
    let p = t.root.join("a/one.md");
    let before = (mtime(&p), t.read("a/one.md"));
    std::thread::sleep(std::time::Duration::from_millis(20));
    assert_eq!(t.write(&n), Outcome::Unchanged);
    assert_eq!((mtime(&p), t.read("a/one.md")), before);
}

#[test]
fn text_outside_the_regions_survives_and_a_changed_region_is_replaced() {
    let t = T::new("outside");
    t.write(&note("s1", "a/one.md", &[("summary", "v1")]));
    let mut text = t.read("a/one.md");
    text.push_str("\nMy own notes, below the generated part.\n");
    text = text.replace("# A title", "# A title\n\nIntro I wrote.");
    t.put("a/one.md", &text);
    assert_eq!(
        t.write(&note("s1", "a/one.md", &[("summary", "v2")])),
        Outcome::Updated
    );
    let out = t.read("a/one.md");
    assert!(out.contains("v2") && !out.contains("v1"));
    assert!(
        out.contains("Intro I wrote.") && out.contains("My own notes, below the generated part.")
    );
}

#[test]
fn a_region_the_user_edited_is_not_overwritten_and_the_other_regions_still_are() {
    let t = T::new("edited");
    t.write(&note(
        "s1",
        "a/one.md",
        &[("summary", "v1"), ("links", "l1")],
    ));
    t.put(
        "a/one.md",
        &t.read("a/one.md").replace("v1", "v1 but I fixed a typo"),
    );
    let out = t.write(&note(
        "s1",
        "a/one.md",
        &[("summary", "v2"), ("links", "l2")],
    ));
    assert_eq!(out, Outcome::UserEdited(vec!["summary".into()]));
    let text = t.read("a/one.md");
    assert!(text.contains("v1 but I fixed a typo") && !text.contains("v2"));
    assert!(text.contains("l2"), "{text}");
    // Still flagged next time, until the human answers.
    assert_eq!(
        t.write(&note(
            "s1",
            "a/one.md",
            &[("summary", "v2"), ("links", "l2")]
        )),
        Outcome::UserEdited(vec!["summary".into()])
    );
}

#[test]
fn keep_mine_freezes_a_region_and_regenerate_takes_it_back() {
    let t = T::new("resolve");
    t.write(&note("s1", "a/one.md", &[("summary", "v1")]));
    t.put("a/one.md", &t.read("a/one.md").replace("v1", "mine"));
    let n2 = note("s1", "a/one.md", &[("summary", "v2")]);
    assert!(matches!(t.write(&n2), Outcome::UserEdited(_)));
    t.vault.resolve(&t.conn, "s1", "summary", true).unwrap();
    assert_eq!(t.write(&n2), Outcome::Unchanged);
    assert!(t.read("a/one.md").contains("mine"));

    // Regenerate on a second note: the edit is accepted as the baseline, so the next write replaces it.
    t.write(&note("s2", "a/two.md", &[("summary", "v1")]));
    t.put("a/two.md", &t.read("a/two.md").replace("v1", "mine"));
    let n3 = note("s2", "a/two.md", &[("summary", "v3")]);
    assert!(matches!(t.write(&n3), Outcome::UserEdited(_)));
    t.vault.resolve(&t.conn, "s2", "summary", false).unwrap();
    assert_eq!(t.write(&n3), Outcome::Updated);
    assert!(t.read("a/two.md").contains("v3"));
}

#[test]
fn a_renamed_or_moved_note_is_found_by_its_id() {
    let mut t = T::new("moved");
    t.write(&note("session:claude:s1", "a/one.md", &[("summary", "v1")]));
    std::fs::create_dir_all(t.root.join("Elsewhere")).unwrap();
    std::fs::rename(t.root.join("a/one.md"), t.root.join("Elsewhere/My name.md")).unwrap();
    assert_eq!(
        t.write(&note("session:claude:s1", "a/one.md", &[("summary", "v2")])),
        Outcome::Updated
    );
    assert!(t.read("Elsewhere/My name.md").contains("v2"));
    assert!(!t.root.join("a/one.md").exists(), "no second copy");
    // Even with the recorded path forgotten (a fresh database), the id scan finds it.
    t.conn = almanac_core::db::open_in_memory().unwrap();
    assert_ne!(
        t.vault
            .write(
                &t.conn,
                &note("session:claude:s1", "a/one.md", &[("summary", "v3")]),
                5
            )
            .unwrap(),
        Outcome::Created
    );
    assert!(!t.root.join("a/one.md").exists());
}

#[test]
fn a_sync_conflict_copy_stops_the_write() {
    let t = T::new("conflict");
    t.write(&note("s1", "a/one.md", &[("summary", "v1")]));
    t.put("a/one (conflicted copy 2026-11-23).md", "x");
    let out = t.write(&note("s1", "a/one.md", &[("summary", "v2")]));
    assert!(
        matches!(out, Outcome::SyncConflict(p) if p.ends_with("one (conflicted copy 2026-11-23).md"))
    );
    assert!(t.read("a/one.md").contains("v1"));
    std::fs::remove_file(t.root.join("a/one (conflicted copy 2026-11-23).md")).unwrap();
    t.put("a/one.sync-conflict-20261123-abc.md", "x");
    assert!(matches!(
        t.write(&note("s1", "a/one.md", &[("summary", "v2")])),
        Outcome::SyncConflict(_)
    ));
}

#[test]
fn secrets_never_reach_the_vault() {
    let t = T::new("redact");
    let mut n = note(
        "s1",
        "a/one.md",
        &[("summary", "key AKIAIOSFODNN7EXAMPLE used")],
    );
    n.title = "token ghp_abcdefghijklmnopqrstuvwxyz0123456789 leaked".into();
    t.write(&n);
    let text = t.read("a/one.md");
    assert!(
        !text.contains("AKIAIOSFODNN7EXAMPLE") && !text.contains("ghp_abcdef"),
        "{text}"
    );
}

#[test]
fn an_existing_maestro_daybook_keeps_its_region_and_gets_ours_below() {
    let t = T::new("maestro");
    let maestro = "# 2026-09-22\n\n<!-- maestro-daybook:2026-09-22:start -->\n## Workday recap\nold\n<!-- maestro-daybook:2026-09-22:end -->\n";
    t.put("Daybook/2026/2026-09-22.md", maestro);
    let mut n = note(
        "day:2026-09-22",
        "Daybook/2026/2026-09-22.md",
        &[("daybook", "## Summary\n- new")],
    );
    n.frontmatter.clear();
    assert_eq!(t.write(&n), Outcome::Updated);
    let text = t.read("Daybook/2026/2026-09-22.md");
    assert!(
        text.starts_with(maestro),
        "Maestro's text is byte-for-byte first: {text}"
    );
    assert!(text.ends_with(
        "<!-- almanac:begin daybook -->\n## Summary\n- new\n<!-- almanac:end daybook -->\n"
    ));
    assert!(
        !text.starts_with("---"),
        "no frontmatter forced on a file that has none"
    );
    // Re-writing finds it by the recorded path and changes nothing.
    assert_eq!(t.write(&n), Outcome::Unchanged);
}

#[test]
fn a_new_region_is_appended_and_broken_markers_are_an_error_not_a_guess() {
    let t = T::new("append");
    t.write(&note("s1", "a/one.md", &[("summary", "v1")]));
    t.write(&note(
        "s1",
        "a/one.md",
        &[("summary", "v1"), ("links", "l")],
    ));
    assert!(t.read("a/one.md").contains("<!-- almanac:begin links -->"));
    t.put("a/one.md", "<!-- almanac:begin summary -->\nbroken\n");
    assert!(t
        .vault
        .write(&t.conn, &note("s1", "a/one.md", &[("summary", "x")]), 1)
        .is_err());
    assert_eq!(
        t.read("a/one.md"),
        "<!-- almanac:begin summary -->\nbroken\n"
    );
}

#[test]
fn the_users_own_frontmatter_keys_survive_and_ours_follow_the_data() {
    let t = T::new("fm");
    t.write(&note("s1", "a/one.md", &[("summary", "v1")]));
    t.put(
        "a/one.md",
        &t.read("a/one.md")
            .replace("project: plat\n", "project: plat\ncssclasses: wide\n"),
    );
    let mut n = note("s1", "a/one.md", &[("summary", "v1")]);
    n.frontmatter[1] = ("project".into(), Value::Str("renamed".into()));
    t.write(&n);
    let text = t.read("a/one.md");
    assert!(
        text.contains("project: renamed") && text.contains("cssclasses: wide"),
        "{text}"
    );
}

#[test]
fn two_notes_that_want_the_same_name_do_not_share_a_file() {
    let t = T::new("clash");
    t.write(&note("project:a", "p/Ledger.md", &[("summary", "A")]));
    t.write(&note("project:b", "p/Ledger.md", &[("summary", "B")]));
    assert!(t.read("p/Ledger.md").contains("A"));
    assert!(t.read("p/Ledger (2).md").contains("B"));
    // Both stay put and unchanged on the next pass.
    assert_eq!(
        t.write(&note("project:a", "p/Ledger.md", &[("summary", "A")])),
        Outcome::Unchanged
    );
    assert_eq!(
        t.write(&note("project:b", "p/Ledger.md", &[("summary", "B")])),
        Outcome::Unchanged
    );
}
