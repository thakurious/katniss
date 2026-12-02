//! The gate on a fake runner: what stops a change, what stages, and that the apply preview's facts are recorded.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use katniss_safe::change::{Change, State};
use katniss_safe::gate::{self, Gate, Runner};
use katniss_safe::layout::{Layout, Part};
use katniss_safe::store::Store;

struct Fake {
    changed: Vec<&'static str>,
    dirty: &'static str,
    fail: Option<&'static str>,
    target: PathBuf,
    ran: Mutex<Vec<String>>,
    /// Main has moved and doesn't merge.
    conflict: bool,
    /// The first `cargo test` fails on one test that passes when it runs alone.
    flaky: bool,
    /// The one test that fails even alone.
    stubborn: bool,
}

impl Runner for Fake {
    fn run(&self, _dir: &Path, env: &[(String, String)], cmd: &[&str]) -> (bool, String) {
        self.ran.lock().unwrap().push(cmd.join(" "));
        match cmd {
            ["git", "merge-base", ..] if self.conflict => (false, String::new()),
            ["git", "merge", "--abort"] => (true, String::new()),
            ["git", "merge", ..] if self.conflict => (false, "CONFLICT (content)".into()),
            ["git", "diff", "--name-only", "--diff-filter=U"] => (true, "src/clash.rs\n".into()),
            ["git", "diff", "--name-only", ..] => (true, self.changed.join("\n")),
            ["git", "status", ..] => (true, self.dirty.to_string()),
            ["git", "diff", "--shortstat", ..] => {
                (true, " 3 files changed, 10 insertions(+)".into())
            }
            ["git", "rev-parse", ..] => (true, "abc123\n".into()),
            ["cargo", sub, ..] => {
                assert!(
                    env.iter().any(|(k, _)| k == "CARGO_TARGET_DIR"),
                    "a shared target folder"
                );
                if self.fail == Some(sub) {
                    return (false, format!("error: {sub} went wrong\nline2"));
                }
                if *sub == "test" && (self.flaky || self.stubborn) {
                    let alone = cmd.contains(&"--exact");
                    if !alone || self.stubborn {
                        return (false, "test index::waits ... FAILED\n\nfailures: 1".into());
                    }
                }
                if *sub == "build" {
                    std::fs::create_dir_all(self.target.join("release")).unwrap();
                    std::fs::write(self.target.join("release/katnissd"), "daemon v2").unwrap();
                    std::fs::write(self.target.join("release/katniss"), "cli v1").unwrap();
                }
                (true, "ok".into())
            }
            _ => (true, String::new()),
        }
    }
}

struct Sandbox {
    root: PathBuf,
    layout: Layout,
    store: Store,
    wt: PathBuf,
}

fn sandbox(name: &str) -> Sandbox {
    let root = std::env::temp_dir().join(format!("katniss-gate-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let home = root.join("home");
    let repo = root.join("repo");
    let layout = Layout::standard(&home, Some(&repo));
    std::fs::create_dir_all(&layout.bin_dir).unwrap();
    std::fs::write(layout.bin_dir.join("katnissd"), "daemon v1").unwrap();
    std::fs::write(layout.bin_dir.join("katniss"), "cli v1").unwrap();
    std::fs::create_dir_all(layout.ui_dirs[0].join("Katniss")).unwrap();
    std::fs::write(layout.ui_dirs[0].join("Katniss/Island.qml"), "Island v1").unwrap();
    let wt = root.join("wt");
    std::fs::create_dir_all(wt.join("ui/qml/Katniss")).unwrap();
    std::fs::write(wt.join("ui/qml/Katniss/Island.qml"), "Island v2").unwrap();
    let store = Store::new(&layout.safe_dir);
    Sandbox {
        root,
        layout,
        store,
        wt,
    }
}

fn snapshotted() -> Change {
    let mut c = Change::new("c-gate", "calmer island", 1);
    c.advance(State::Snapshotted, 2, "").unwrap();
    c
}

fn run(s: &Sandbox, f: &Fake, c: &mut Change) -> Vec<String> {
    let target = s.root.join("target");
    let tmp = s.root.join("tmp");
    let g = Gate {
        store: &s.store,
        layout: &s.layout,
        runner: f,
        worktree: &s.wt,
        base: "main",
        target_dir: &target,
        tmp_dir: &tmp,
        at: 10,
    };
    let mut seen = Vec::new();
    gate::verify(&g, c, &mut |st| seen.push(format!("{}:{}", st.name, st.ok))).unwrap();
    seen
}

fn fake(s: &Sandbox, changed: Vec<&'static str>, fail: Option<&'static str>) -> Fake {
    Fake {
        changed,
        dirty: "",
        fail,
        target: s.root.join("target"),
        ran: Mutex::new(Vec::new()),
        conflict: false,
        flaky: false,
        stubborn: false,
    }
}

#[test]
fn a_change_that_passes_everything_is_staged_and_verified() {
    let s = sandbox("pass");
    let f = fake(
        &s,
        vec!["crates/katnissd/src/t3_ops.rs", "ui/qml/Katniss/Island.qml"],
        None,
    );
    let mut c = snapshotted();
    let seen = run(&s, &f, &mut c);
    assert_eq!(
        seen,
        [
            "main:true",
            "paths:true",
            "format:true",
            "lint:true",
            "tests:true",
            "build:true",
            "qml:true",
            "stage:true"
        ]
    );
    assert_eq!(c.state, State::Verified);
    c.can_apply().unwrap();
    // Only what differs from what is installed: the new daemon and the QML, not the unchanged CLI.
    let mut staged: Vec<(Part, String)> = c
        .staged
        .iter()
        .map(|f| {
            (
                f.part,
                f.target.file_name().unwrap().to_string_lossy().into_owned(),
            )
        })
        .collect();
    staged.sort_by_key(|x| x.1.clone());
    assert_eq!(
        staged,
        vec![
            (Part::Ui, "Island.qml".into()),
            (Part::Bin, "katnissd".into())
        ]
    );
    assert_eq!(c.commit.as_deref(), Some("abc123"));
    assert!(c.diffstat.contains("3 files changed"));
    assert_eq!(
        Change::load(&s.store, "c-gate").unwrap(),
        c,
        "the record on disk is the verified one"
    );
    // Nothing was installed by checking.
    assert_eq!(
        std::fs::read_to_string(s.layout.bin_dir.join("katnissd")).unwrap(),
        "daemon v1"
    );
}

#[test]
fn a_failing_step_ends_it_and_says_which_and_stages_nothing() {
    for failing in ["fmt", "clippy", "test", "build"] {
        let s = sandbox(&format!("fail-{failing}"));
        let f = fake(&s, vec!["crates/katnissd/src/t3_ops.rs"], Some(failing));
        let mut c = snapshotted();
        let seen = run(&s, &f, &mut c);
        assert!(
            seen.last().unwrap().ends_with(":false"),
            "{failing}: {seen:?}"
        );
        assert_eq!(c.state, State::Failed);
        assert!(c.staged.is_empty());
        assert!(c.gate.last().unwrap().output.contains("went wrong"));
        assert_eq!(c.can_apply().unwrap_err().code(), "not_verified");
        // The steps after it didn't run.
        let ran = f.ran.lock().unwrap().join("\n");
        if failing == "fmt" {
            assert!(!ran.contains("clippy") && !ran.contains("cargo test"));
        }
    }
}

#[test]
fn touching_the_machinery_stops_the_gate_before_anything_is_built() {
    let s = sandbox("machinery");
    let f = fake(
        &s,
        vec![
            "crates/katnissd/src/t3_ops.rs",
            "crates/katniss-safe/src/apply.rs",
        ],
        None,
    );
    let mut c = snapshotted();
    let seen = run(&s, &f, &mut c);
    assert_eq!(seen, ["main:true", "paths:false"]);
    assert_eq!(c.state, State::Failed);
    assert!(
        c.gate[1]
            .output
            .contains("crates/katniss-safe/src/apply.rs")
            && c.gate[1].output.contains("takes her back")
    );
    assert!(
        !f.ran.lock().unwrap().iter().any(|l| l.starts_with("cargo")),
        "nothing was built"
    );
}

#[test]
fn uncommitted_work_is_refused_because_it_would_be_built_but_never_merged() {
    let s = sandbox("dirty");
    let mut f = fake(&s, vec!["ui/qml/Katniss/Island.qml"], None);
    f.dirty = " M ui/qml/Katniss/Island.qml\n";
    let mut c = snapshotted();
    assert_eq!(run(&s, &f, &mut c), ["tree:false"]);
    assert!(c.gate[0].output.contains("commit your work"));
    assert!(!f.ran.lock().unwrap().iter().any(|l| l.starts_with("cargo")));
    // A failed change can be checked again once it is committed.
    let f = fake(&s, vec!["ui/qml/Katniss/Island.qml"], None);
    assert_eq!(c.state, State::Failed);
    let seen = run(&s, &f, &mut c);
    assert_eq!(seen.last().unwrap(), "stage:true");
    assert_eq!(c.state, State::Verified);
}

#[test]
fn today_s_main_is_merged_in_before_the_build_and_a_conflict_ends_it_naming_the_file() {
    let s = sandbox("conflict");
    let mut f = fake(&s, vec!["ui/qml/Katniss/Island.qml"], None);
    f.conflict = true;
    let mut c = snapshotted();
    assert_eq!(run(&s, &f, &mut c), ["main:false"]);
    assert!(c.gate[0].output.contains("src/clash.rs"));
    let ran = f.ran.lock().unwrap().join("\n");
    assert!(
        ran.contains("git merge --abort"),
        "the branch is left as it was"
    );
    assert!(!ran.contains("cargo"));
}

#[test]
fn the_checks_cover_the_crates_the_change_touched_not_the_whole_workspace() {
    let s = sandbox("scope");
    let crate_dir = s.wt.join("crates/katniss-connect");
    std::fs::create_dir_all(&crate_dir).unwrap();
    std::fs::write(
        crate_dir.join("Cargo.toml"),
        "[package]\nname = \"katniss-connect\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    let f = fake(
        &s,
        vec!["crates/katniss-connect/src/slack.rs", "Cargo.lock"],
        None,
    );
    let mut c = snapshotted();
    run(&s, &f, &mut c);
    let ran = f.ran.lock().unwrap().join("\n");
    assert!(
        ran.contains("cargo clippy -p katniss-connect --all-targets -- -D warnings"),
        "{ran}"
    );
    assert!(ran.contains("cargo test -p katniss-connect"), "{ran}");
    assert!(!ran.contains("--workspace"), "{ran}");
    assert!(ran.contains("cargo build --release -p katnissd -p katniss -p katniss-paneld"));
    // The workspace manifest changing is everyone's business.
    let f = fake(
        &s,
        vec!["Cargo.toml", "crates/katniss-connect/src/slack.rs"],
        None,
    );
    let mut c = snapshotted();
    run(&s, &f, &mut c);
    assert!(f
        .ran
        .lock()
        .unwrap()
        .join("\n")
        .contains("cargo test --workspace"));
}

#[test]
fn a_test_that_fails_only_under_load_is_run_once_more_alone_and_named() {
    let s = sandbox("flaky");
    let mut f = fake(&s, vec!["crates/katnissd/src/t3_ops.rs"], None);
    f.flaky = true;
    let mut c = snapshotted();
    let seen = run(&s, &f, &mut c);
    assert!(seen.contains(&"tests:true".to_string()), "{seen:?}");
    assert_eq!(c.state, State::Verified);
    let tests = c.gate.iter().find(|g| g.name == "tests").unwrap();
    assert!(
        tests.output.contains("passed on a second run") && tests.output.contains("index::waits")
    );
    assert!(f
        .ran
        .lock()
        .unwrap()
        .join("\n")
        .contains("-- index::waits --exact"));
    // One that still fails alone is a real failure.
    let s = sandbox("stubborn");
    let mut f = fake(&s, vec!["crates/katnissd/src/t3_ops.rs"], None);
    f.stubborn = true;
    let mut c = snapshotted();
    let seen = run(&s, &f, &mut c);
    assert_eq!(seen.last().unwrap(), "tests:false");
    assert_eq!(c.state, State::Failed);
}

#[test]
fn rules_and_dependencies_are_said_for_the_preview_and_qml_only_changes_skip_cargo() {
    let s = sandbox("qml-only");
    let f = fake(&s, vec!["ui/qml/Katniss/Island.qml", "CLAUDE.md"], None);
    let mut c = snapshotted();
    let seen = run(&s, &f, &mut c);
    assert_eq!(seen, ["main:true", "paths:true", "qml:true", "stage:true"]);
    assert_eq!(
        c.notices,
        vec!["CLAUDE.md changes the project's rules".to_string()]
    );
    assert!(!f.ran.lock().unwrap().iter().any(|l| l.starts_with("cargo")));
    assert_eq!(c.staged.len(), 1);
}

#[test]
fn an_empty_change_or_one_with_nothing_new_is_not_verified() {
    let s = sandbox("empty");
    let mut c = snapshotted();
    assert_eq!(
        run(&s, &fake(&s, vec![], None), &mut c),
        ["main:true", "paths:false"]
    );
    // A change whose files are what is already installed.
    let s = sandbox("same");
    std::fs::write(s.layout.ui_dirs[0].join("Katniss/Island.qml"), "Island v2").unwrap();
    let mut c = snapshotted();
    let seen = run(
        &s,
        &fake(&s, vec!["ui/qml/Katniss/Island.qml"], None),
        &mut c,
    );
    assert_eq!(seen.last().unwrap(), "stage:false");
    assert_eq!(c.state, State::Failed);
    // A failed change can be checked again; one that is applied can't be checked from the wrong state.
    c.state = State::OnProbation;
    let g = Gate {
        store: &s.store,
        layout: &s.layout,
        runner: &fake(&s, vec![], None),
        worktree: &s.wt,
        base: "main",
        target_dir: &s.root,
        tmp_dir: &s.root,
        at: 1,
    };
    assert!(gate::verify(&g, &mut c, &mut |_| {}).is_err());
}
