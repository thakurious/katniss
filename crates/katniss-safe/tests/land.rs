//! Landing and the settle pass, on real git repositories and real files: a trusted change is merged into the local main
//! (with main checked out elsewhere, moved on, conflicting, or in the way of someone's uncommitted work), a watch that
//! lost its process is finished from the record, and an install over a change ends it as superseded.

use std::path::{Path, PathBuf};
use std::process::Command;

use katniss_safe::apply::{self, Config, Ctx, Watch};
use katniss_safe::change::{Change, StagedFile, State};
use katniss_safe::gate::Shell;
use katniss_safe::host::Host;
use katniss_safe::land;
use katniss_safe::layout::{Layout, Part};
use katniss_safe::store::{hash_file, Store};

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(dir)
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.com")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.com")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn commit_file(dir: &Path, name: &str, text: &str) -> String {
    std::fs::write(dir.join(name), text).unwrap();
    git(dir, &["add", name]);
    git(dir, &["commit", "-q", "-m", name]);
    git(dir, &["rev-parse", "HEAD"])
}

struct Repo {
    root: PathBuf,
    main: PathBuf,
    wt: PathBuf,
}

/// A repository with `main` checked out in `main/` and a worktree on `self/x` with one commit.
fn repo(name: &str) -> Repo {
    let root = std::env::temp_dir().join(format!("katniss-land-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let main = root.join("main");
    std::fs::create_dir_all(&main).unwrap();
    git(&main, &["init", "-q", "-b", "main"]);
    commit_file(&main, "a.txt", "a\n");
    let wt = root.join("wt");
    git(
        &main,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "self/x",
            wt.to_str().unwrap(),
        ],
    );
    Repo { root, main, wt }
}

fn trusted(r: &Repo) -> Change {
    let mut c = Change::new("c-x", "a change", 1);
    c.state = State::Confirmed;
    c.worktree = Some(r.wt.to_string_lossy().into_owned());
    c.branch = Some("self/x".into());
    c.commit = Some(git(&r.wt, &["rev-parse", "HEAD"]));
    c
}

#[test]
fn a_trusted_change_moves_main_forward_and_the_checkout_that_has_main_follows() {
    let r = repo("ff");
    commit_file(&r.wt, "b.txt", "b\n");
    let mut c = trusted(&r);
    let l = land::land(&Shell, &mut c, None, 5).unwrap();
    assert!(!l.merged_main && !l.already);
    assert_eq!(
        git(&r.main, &["rev-parse", "main"]),
        c.commit.clone().unwrap()
    );
    assert!(
        r.main.join("b.txt").is_file(),
        "the checkout's files follow main"
    );
    assert_eq!(c.landed, Some(l.head));
    // Again: nothing more to do.
    assert!(land::land(&Shell, &mut c, None, 6).unwrap().already);
}

#[test]
fn when_main_moved_it_is_merged_into_the_branch_first() {
    let r = repo("moved");
    commit_file(&r.wt, "b.txt", "b\n");
    commit_file(&r.main, "c.txt", "c\n");
    let mut c = trusted(&r);
    let l = land::land(&Shell, &mut c, None, 5).unwrap();
    assert!(l.merged_main);
    assert!(r.main.join("b.txt").is_file() && r.main.join("c.txt").is_file());
    assert_eq!(git(&r.main, &["rev-parse", "main"]), l.head);
}

#[test]
fn a_conflict_stops_it_names_the_file_and_leaves_main_and_the_branch_as_they_were() {
    let r = repo("conflict");
    commit_file(&r.wt, "a.txt", "branch\n");
    commit_file(&r.main, "a.txt", "main\n");
    let main_before = git(&r.main, &["rev-parse", "main"]);
    let mut c = trusted(&r);
    let e = land::land(&Shell, &mut c, None, 5).unwrap_err().to_string();
    assert!(
        e.contains("conflicts with main") && e.contains("a.txt"),
        "{e}"
    );
    assert_eq!(git(&r.main, &["rev-parse", "main"]), main_before);
    assert_eq!(
        git(&r.wt, &["status", "--porcelain"]),
        "",
        "the merge was aborted"
    );
    assert!(c.landed.is_none());
}

#[test]
fn someone_s_uncommitted_file_in_the_way_blocks_it_instead_of_being_overwritten() {
    let r = repo("dirty");
    commit_file(&r.wt, "b.txt", "branch\n");
    std::fs::write(r.main.join("b.txt"), "someone's own work\n").unwrap();
    let main_before = git(&r.main, &["rev-parse", "main"]);
    let mut c = trusted(&r);
    let e = land::land(&Shell, &mut c, None, 5).unwrap_err().to_string();
    assert!(e.contains("main couldn't be moved"), "{e}");
    assert_eq!(git(&r.main, &["rev-parse", "main"]), main_before);
    assert_eq!(
        std::fs::read_to_string(r.main.join("b.txt")).unwrap(),
        "someone's own work\n"
    );
}

#[test]
fn files_applied_live_into_the_checkout_do_not_block_the_merge_that_brings_the_same_bytes() {
    let r = repo("live-qml");
    commit_file(&r.main, "ui.qml", "v1\n");
    git(&r.wt, &["merge", "-q", "--no-edit", "main"]);
    commit_file(&r.wt, "ui.qml", "v2\n");
    // The apply copied the new file into the checkout that has main; another file there is someone's own work.
    std::fs::write(r.main.join("ui.qml"), "v2\n").unwrap();
    let mut c = trusted(&r);
    land::land(&Shell, &mut c, None, 5).unwrap();
    assert_eq!(
        std::fs::read_to_string(r.main.join("ui.qml")).unwrap(),
        "v2\n"
    );
    assert_eq!(git(&r.main, &["status", "--porcelain"]), "");
    // The same with a file that differs from what arrives: it stays and blocks.
    let r = repo("own-work");
    commit_file(&r.main, "ui.qml", "v1\n");
    git(&r.wt, &["merge", "-q", "--no-edit", "main"]);
    commit_file(&r.wt, "ui.qml", "v2\n");
    std::fs::write(r.main.join("ui.qml"), "my edit\n").unwrap();
    let mut c = trusted(&r);
    assert!(land::land(&Shell, &mut c, None, 5).is_err());
    assert_eq!(
        std::fs::read_to_string(r.main.join("ui.qml")).unwrap(),
        "my edit\n"
    );
}

#[test]
fn main_that_nobody_has_checked_out_is_moved_by_reference() {
    let r = repo("bare-main");
    git(&r.main, &["checkout", "-q", "-b", "other"]);
    commit_file(&r.wt, "b.txt", "b\n");
    let mut c = trusted(&r);
    land::land(&Shell, &mut c, None, 5).unwrap();
    assert_eq!(
        git(&r.main, &["rev-parse", "main"]),
        c.commit.clone().unwrap()
    );
}

#[test]
fn a_change_whose_worktree_is_gone_is_marked_when_its_commit_is_in_main_and_refused_when_not() {
    let r = repo("gone");
    commit_file(&r.wt, "b.txt", "b\n");
    let mut merged = trusted(&r);
    land::land(&Shell, &mut merged, None, 5).unwrap();
    // Another change, whose branch was merged by hand, then its worktree removed.
    let mut c = Change::new("c-y", "old", 1);
    c.state = State::Confirmed;
    c.commit = merged.commit.clone();
    c.worktree = Some(r.root.join("removed").to_string_lossy().into_owned());
    assert!(land::land(&Shell, &mut c, None, 6).is_err());
    let l = land::land(&Shell, &mut c, Some(&r.main), 6).unwrap();
    assert!(l.already && c.landed.is_some());
    // One that never reached main can't be merged from nothing.
    let mut lost = Change::new("c-z", "lost", 1);
    lost.state = State::Confirmed;
    lost.commit = Some("0000000000000000000000000000000000000000".into());
    lost.worktree = Some(r.root.join("removed").to_string_lossy().into_owned());
    assert!(land::land(&Shell, &mut lost, Some(&r.main), 7).is_err());
}

#[test]
fn a_branch_that_grew_or_a_dirty_worktree_is_not_merged_unchecked() {
    let r = repo("grew");
    commit_file(&r.wt, "b.txt", "b\n");
    let mut c = trusted(&r);
    commit_file(&r.wt, "d.txt", "never checked\n");
    assert!(land::land(&Shell, &mut c, None, 5)
        .unwrap_err()
        .to_string()
        .contains("new commits"));
    assert!(apply::check_fresh(&Shell, &c).is_err());
}

// ---- the watch that lost its process -------------------------------------------------------------------------------

struct Quiet {
    now: i64,
    healthy: bool,
    said: std::sync::Mutex<Vec<String>>,
}

impl Host for Quiet {
    fn now(&self) -> i64 {
        self.now
    }
    fn sleep(&self, _d: std::time::Duration) {}
    fn stop(&self, _u: &[String]) -> Result<(), String> {
        Ok(())
    }
    fn start(&self, _u: &[String]) -> Result<(), String> {
        Ok(())
    }
    fn healthy(&self, _w: std::time::Duration) -> Result<(), String> {
        if self.healthy {
            Ok(())
        } else {
            Err("down".into())
        }
    }
    fn notify(&self, title: &str, _body: &str) {
        self.said.lock().unwrap().push(title.to_string());
    }
}

fn on_probation(
    r: &Repo,
    root: &Path,
    file_text: &str,
    installed_text: &str,
) -> (Layout, Store, Change) {
    let home = root.join("home");
    let layout = Layout::standard(&home, Some(&root.join("repo")));
    std::fs::create_dir_all(&layout.bin_dir).unwrap();
    let target = layout.bin_dir.join("katnissd");
    let stage = root.join("stage-katnissd");
    std::fs::write(&stage, file_text).unwrap();
    std::fs::write(&target, installed_text).unwrap();
    std::fs::write(layout.db_file.clone(), "").ok();
    let store = Store::new(&layout.safe_dir);
    let mut c = trusted(r);
    c.state = State::OnProbation;
    c.probation_until = Some(1_000);
    c.staged = vec![StagedFile {
        part: Part::Bin,
        target,
        stage: stage.clone(),
        sha256: hash_file(&stage).unwrap(),
    }];
    c.snapshot = None;
    (layout, store, c)
}

fn ctx<'a>(
    layout: &'a Layout,
    store: &'a Store,
    host: &'a Quiet,
    db: &'a dyn Fn(&Path) -> katniss_safe::Result<()>,
) -> Ctx<'a> {
    Ctx {
        store,
        layout,
        host,
        db,
        runner: &Shell,
        cfg: Config::default(),
        who: "watchdog",
    }
}

#[test]
fn a_watch_whose_process_died_is_finished_by_the_watchdog_and_the_change_lands() {
    let r = repo("settle");
    commit_file(&r.wt, "b.txt", "b\n");
    let (layout, store, c) = on_probation(&r, &r.root, "daemon v2", "daemon v2");
    store.open().unwrap();
    c.save(&store).unwrap();
    let host = Quiet {
        now: 2_000,
        healthy: true,
        said: Default::default(),
    };
    let db = |to: &Path| std::fs::write(to, "").map_err(|e| katniss_safe::Error::Io(e.to_string()));
    let w = apply::watch(&ctx(&layout, &store, &host, &db)).unwrap();
    assert!(
        matches!(w, Watch::Settled { ref changes } if changes.len() == 1),
        "{w:?}"
    );
    let after = Change::load(&store, "c-x").unwrap();
    assert_eq!(after.state, State::Confirmed);
    assert!(after.landed.is_some());
    assert!(r.main.join("b.txt").is_file(), "it is in main now");
    assert!(store.last_good().is_some());
}

#[test]
fn an_install_over_the_change_ends_it_as_superseded_and_nothing_is_rolled_back() {
    let r = repo("superseded");
    commit_file(&r.wt, "b.txt", "b\n");
    let (layout, store, c) = on_probation(&r, &r.root, "daemon v2", "somebody else's build");
    store.open().unwrap();
    c.save(&store).unwrap();
    let host = Quiet {
        now: 2_000,
        healthy: true,
        said: Default::default(),
    };
    let db = |to: &Path| std::fs::write(to, "").map_err(|e| katniss_safe::Error::Io(e.to_string()));
    let w = apply::watch(&ctx(&layout, &store, &host, &db)).unwrap();
    assert!(matches!(w, Watch::Settled { .. }), "{w:?}");
    assert_eq!(
        Change::load(&store, "c-x").unwrap().state,
        State::Superseded
    );
    assert_eq!(
        std::fs::read_to_string(layout.bin_dir.join("katnissd")).unwrap(),
        "somebody else's build",
        "the other install stays"
    );
    assert!(host
        .said
        .lock()
        .unwrap()
        .iter()
        .any(|t| t.contains("replaced by another install")));
    assert!(
        !r.main.join("b.txt").exists(),
        "an unproven change isn't merged"
    );
}

#[test]
fn a_confirmed_change_that_could_not_be_merged_is_retried_and_the_reason_is_said_once() {
    let r = repo("retry");
    commit_file(&r.wt, "b.txt", "branch\n");
    std::fs::write(r.main.join("b.txt"), "someone's own work\n").unwrap();
    let (layout, store, mut c) = on_probation(&r, &r.root, "daemon v2", "daemon v2");
    c.state = State::Confirmed;
    store.open().unwrap();
    c.save(&store).unwrap();
    let host = Quiet {
        now: 2_000,
        healthy: true,
        said: Default::default(),
    };
    let db = |to: &Path| std::fs::write(to, "").map_err(|e| katniss_safe::Error::Io(e.to_string()));
    for _ in 0..3 {
        apply::watch(&ctx(&layout, &store, &host, &db)).unwrap();
    }
    let blocked = Change::load(&store, "c-x").unwrap();
    assert!(blocked.landed.is_none());
    assert_eq!(
        blocked
            .history
            .iter()
            .filter(|h| h.2.starts_with("not in main yet"))
            .count(),
        1
    );
    // The person clears their file; the next pass merges it.
    std::fs::remove_file(r.main.join("b.txt")).unwrap();
    let w = apply::watch(&ctx(&layout, &store, &host, &db)).unwrap();
    assert!(matches!(w, Watch::Settled { .. }), "{w:?}");
    assert!(Change::load(&store, "c-x").unwrap().landed.is_some());
}
