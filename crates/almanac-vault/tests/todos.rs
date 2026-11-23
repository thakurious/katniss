//! `Todos.md`: written from the database, ticks read back by id, new lines outside the generated part become
//! todos once, text edits inside it are replaced, nothing outside it is touched, and none of it is mistaken for
//! an edit of generated text.

use std::path::PathBuf;

use almanac_core::day::DayClock;
use almanac_core::todos::{self, Filter, NewTodo};
use almanac_vault::notes::Ctx;
use almanac_vault::{todos as vt, Vault};
use rusqlite::Connection;

const NOW: i64 = 1_794_992_520; // 2026-11-18 14:32 IST

struct Fx {
    root: PathBuf,
    vault: Vault,
    conn: Connection,
    clock: DayClock,
}

impl Fx {
    fn new(name: &str) -> Self {
        let root =
            std::env::temp_dir().join(format!("almanac-vtodos-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let conn = almanac_core::db::open_in_memory().unwrap();
        conn.execute("INSERT INTO projects(id, key, name, excluded, created_at) VALUES(1,'github.com/o/ledger','ledger',0,0)", []).unwrap();
        Self {
            vault: Vault::new(&root),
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
            root: "Almanac",
            daybook_dir: "Daybook",
        }
    }
    fn cycle(&self, now: i64) -> vt::ReadBack {
        vt::cycle(&self.ctx(), &self.vault, now).unwrap().0
    }
    fn file(&self) -> String {
        std::fs::read_to_string(self.root.join("Almanac/Todos.md")).unwrap()
    }
    fn add(&self, text: &str, due: Option<&str>) -> i64 {
        todos::add(
            &self.conn,
            &NewTodo {
                text: text.into(),
                due: due.map(Into::into),
                project_id: Some(1),
                ..NewTodo::default()
            },
            NOW,
        )
        .unwrap()
        .id
    }
    fn status(&self, id: i64) -> String {
        todos::get(&self.conn, id).unwrap().status
    }
    fn inbox_open(&self) -> i64 {
        self.conn
            .query_row("SELECT count(*) FROM inbox WHERE state='open'", [], |r| {
                r.get(0)
            })
            .unwrap()
    }
}

#[test]
fn the_list_is_written_in_due_groups_with_ids_and_never_changes_when_nothing_did() {
    let f = Fx::new("render");
    let a = f.add("Send invoice to ronan", Some("2026-11-17"));
    let b = f.add("Fix AD-2404 split income", Some("2026-11-18"));
    f.add("Think about pricing", None);
    f.cycle(NOW);
    let t = f.file();
    assert!(
        t.contains("## Overdue\n- [ ] Send invoice to ronan — *due Tue 17 Nov · ledger*"),
        "{t}"
    );
    assert!(t.contains(&format!("<!--t:{a}-->")));
    assert!(
        t.contains("## Today\n- [ ] Fix AD-2404 split income — *due today · ledger · AD-2404*"),
        "{t}"
    );
    assert!(t.contains(&format!("<!--t:{b}-->")));
    assert!(t.contains("## No date\n- [ ] Think about pricing"), "{t}");
    assert!(
        t.contains("almanac_id: \"todos\"") || t.contains("almanac_id: todos"),
        "{t}"
    );
    let before = std::fs::metadata(f.root.join("Almanac/Todos.md"))
        .unwrap()
        .modified()
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(20));
    let rb = f.cycle(NOW + 5);
    assert_eq!(rb, vt::ReadBack::default());
    assert_eq!(
        std::fs::metadata(f.root.join("Almanac/Todos.md"))
            .unwrap()
            .modified()
            .unwrap(),
        before,
        "an unchanged list rewrites nothing"
    );
}

#[test]
fn ticking_a_box_in_obsidian_marks_the_todo_done_and_unticking_reopens_it() {
    let f = Fx::new("tick");
    let a = f.add("Send invoice to ronan", None);
    f.cycle(NOW);
    let ticked = f.file().replace("- [ ] Send invoice", "- [x] Send invoice");
    std::fs::write(f.root.join("Almanac/Todos.md"), ticked).unwrap();
    let rb = f.cycle(NOW + 10);
    assert_eq!((rb.done, rb.reopened), (1, 0));
    assert_eq!(f.status(a), "done");
    assert!(
        f.file().contains("## Done this week\n- [x] Send invoice"),
        "{}",
        f.file()
    );
    assert_eq!(f.inbox_open(), 0, "a tick is not an edit of generated text");
    // And back.
    let unticked = f.file().replace("- [x] Send invoice", "- [ ] Send invoice");
    std::fs::write(f.root.join("Almanac/Todos.md"), unticked).unwrap();
    let rb = f.cycle(NOW + 20);
    assert_eq!((rb.done, rb.reopened), (0, 1));
    assert_eq!(f.status(a), "open");
}

#[test]
fn a_change_made_elsewhere_shows_up_in_the_file() {
    let f = Fx::new("db");
    let a = f.add("Send invoice to ronan", None);
    f.cycle(NOW);
    todos::set_status(&f.conn, a, "done", NOW + 5).unwrap();
    f.cycle(NOW + 6);
    assert!(f.file().contains("- [x] Send invoice"), "{}", f.file());
}

#[test]
fn text_edits_in_the_generated_part_are_replaced_and_my_own_text_stays() {
    let f = Fx::new("edit");
    let a = f.add("Send invoice to ronan", None);
    f.cycle(NOW);
    let mut t = f
        .file()
        .replace("Send invoice to ronan", "SOMETHING ELSE ENTIRELY");
    t.push_str("\nMy own notes about invoices.\n");
    std::fs::write(f.root.join("Almanac/Todos.md"), t).unwrap();
    f.cycle(NOW + 10);
    let t = f.file();
    assert!(
        t.contains("Send invoice to ronan") && !t.contains("SOMETHING ELSE"),
        "{t}"
    );
    assert!(t.contains("My own notes about invoices."), "{t}");
    assert_eq!(
        todos::get(&f.conn, a).unwrap().text,
        "Send invoice to ronan"
    );
    assert_eq!(f.inbox_open(), 0);
}

#[test]
fn lines_written_outside_the_list_become_todos_once_with_their_dates() {
    let f = Fx::new("inbox");
    f.cycle(NOW);
    let mut t = f.file();
    t.push_str("\n- [ ] Call the accountant fri\n- [x] already done thing\nplain sentence\n");
    std::fs::write(f.root.join("Almanac/Todos.md"), &t).unwrap();
    let rb = f.cycle(NOW + 10);
    assert_eq!(rb.added, 1);
    let all = todos::list(&f.conn, &Filter::default()).unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!(
        (
            all[0].text.as_str(),
            all[0].due.as_deref(),
            all[0].source_kind.as_deref()
        ),
        ("Call the accountant", Some("2026-11-20"), Some("obsidian"))
    );
    // The line is still there (it is the human's), and reading again adds nothing.
    assert!(f.file().contains("- [ ] Call the accountant fri"));
    let rb = f.cycle(NOW + 20);
    assert_eq!(rb.added, 0);
    assert_eq!(todos::list(&f.conn, &Filter::default()).unwrap().len(), 1);
    // It shows in the generated list too.
    assert!(f.file().contains("Call the accountant — *"), "{}", f.file());
}

#[test]
fn todos_that_are_suggestions_drops_or_duplicates_are_not_listed() {
    let f = Fx::new("hidden");
    f.add("Real one", None);
    todos::add(
        &f.conn,
        &NewTodo {
            text: "Offered follow up from a session".into(),
            status: Some("suggested".into()),
            source_kind: Some("session".into()),
            source_id: Some("s#0".into()),
            ..NewTodo::default()
        },
        NOW,
    )
    .unwrap();
    let d = f.add("Dropped one", None);
    todos::set_status(&f.conn, d, "dropped", NOW).unwrap();
    f.cycle(NOW);
    let t = f.file();
    assert!(
        t.contains("Real one") && !t.contains("Offered follow up") && !t.contains("Dropped one"),
        "{t}"
    );
}
