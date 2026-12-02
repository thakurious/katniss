//! The way back, tested on a sandbox "home" with a fake machine whose health depends on what is on disk, so every path of
//! the protocol (a good update, an update that won't start, one that fails while watched, one that migrated the database,
//! a rollback that doesn't take, the watchdog) runs for real against real files.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use katniss_safe::apply::{self, Config, Ctx, Outcome, Watch};
use katniss_safe::change::{new_id, Change, GateStep, StagedFile, State};
use katniss_safe::guard;
use katniss_safe::host::Host;
use katniss_safe::layout::{Layout, Part};
use katniss_safe::snapshot::{self, Keep, NewSnapshot, RestoreOpts};
use katniss_safe::store::{hash_file, Store};
use katniss_safe::Error;

type Health = Box<dyn Fn() -> Result<(), String> + Send + Sync>;
type Hook = Box<dyn Fn() + Send + Sync>;

struct Fake {
    clock: AtomicI64,
    log: Mutex<Vec<String>>,
    health: Health,
    on_start: Hook,
}

impl Host for Fake {
    fn now(&self) -> i64 {
        self.clock.load(Ordering::SeqCst)
    }
    fn sleep(&self, d: Duration) {
        self.clock.fetch_add(d.as_secs() as i64, Ordering::SeqCst);
    }
    fn stop(&self, units: &[String]) -> Result<(), String> {
        self.log
            .lock()
            .unwrap()
            .push(format!("stop {}", units.join(",")));
        Ok(())
    }
    fn start(&self, units: &[String]) -> Result<(), String> {
        (self.on_start)();
        self.log
            .lock()
            .unwrap()
            .push(format!("start {}", units.join(",")));
        Ok(())
    }
    fn healthy(&self, _within: Duration) -> Result<(), String> {
        (self.health)()
    }
    fn notify(&self, title: &str, body: &str) {
        self.log
            .lock()
            .unwrap()
            .push(format!("notify {title} | {body}"));
    }
}

impl Fake {
    fn new(health: impl Fn() -> Result<(), String> + Send + Sync + 'static) -> Self {
        Self {
            clock: AtomicI64::new(1_800_000_000),
            log: Mutex::new(Vec::new()),
            health: Box::new(health),
            on_start: Box::new(|| {}),
        }
    }
    fn on_start(mut self, f: impl Fn() + Send + Sync + 'static) -> Self {
        self.on_start = Box::new(f);
        self
    }
    fn said(&self) -> Vec<String> {
        self.log.lock().unwrap().clone()
    }
    fn notified(&self) -> Vec<String> {
        self.said()
            .into_iter()
            .filter(|l| l.starts_with("notify"))
            .collect()
    }
}

struct Box_ {
    root: PathBuf,
    layout: Layout,
    store: Store,
}

fn put(p: &Path, text: &str, mode: u32) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode)).unwrap();
}

fn read(p: &Path) -> String {
    std::fs::read_to_string(p).unwrap_or_else(|_| "<missing>".into())
}

/// A sandbox home: two binaries, a unit, a config, two QML files, a database, and something that isn't hers.
fn sandbox(name: &str) -> Box_ {
    let root = std::env::temp_dir().join(format!("katniss-safe-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let home = root.join("home");
    let repo = root.join("repo");
    let layout = Layout::standard(&home, Some(&repo));
    put(&layout.bin_dir.join("katnissd"), "daemon v1", 0o755);
    put(&layout.bin_dir.join("katniss"), "cli v1", 0o755);
    put(
        &layout.bin_dir.join("katnissd.bak.almanac-1"),
        "an old backup",
        0o755,
    );
    put(&layout.bin_dir.join("claude"), "someone else's", 0o755);
    put(
        &layout.units_dir.join("katnissd.service"),
        "[Service] v1",
        0o644,
    );
    put(
        &layout.units_dir.join("sshd-other.service"),
        "not hers",
        0o644,
    );
    put(
        &layout.config_dir.join("settings.toml"),
        "voice = \"a\"",
        0o600,
    );
    put(&layout.ui_dirs[0].join("Island.qml"), "Island v1", 0o644);
    put(&layout.ui_dirs[0].join("sub/Card.qml"), "Card v1", 0o644);
    put(&layout.db_file, "db v1", 0o600);
    put(&home.join(".config/hypr/hyprland.lua"), "hypr", 0o644);
    let store = Store::new(&layout.safe_dir);
    Box_ {
        root,
        layout,
        store,
    }
}

fn db_copy(layout: &Layout) -> impl Fn(&Path) -> katniss_safe::Result<()> + '_ {
    move |to| {
        std::fs::copy(&layout.db_file, to)
            .map(|_| ())
            .map_err(|e| Error::Io(e.to_string()))
    }
}

fn snap(b: &Box_, label: &str, with_data: bool, at: i64) -> snapshot::Manifest {
    snapshot::create(
        &b.store,
        &b.layout,
        &NewSnapshot {
            label,
            why: "test",
            who: "test",
            with_data,
            commit: None,
            db_schema: None,
            at,
        },
        &db_copy(&b.layout),
    )
    .unwrap()
}

fn ctx<'a>(
    b: &'a Box_,
    host: &'a Fake,
    db: &'a dyn Fn(&Path) -> katniss_safe::Result<()>,
) -> Ctx<'a> {
    Ctx {
        store: &b.store,
        layout: &b.layout,
        host,
        db,
        runner: &katniss_safe::gate::Shell,
        cfg: quick(),
        who: "test",
    }
}

fn blobs(b: &Box_) -> usize {
    let mut n = 0;
    for sub in std::fs::read_dir(b.store.root.join("blobs"))
        .unwrap()
        .flatten()
    {
        if sub.path().is_dir() {
            n += std::fs::read_dir(sub.path()).unwrap().count();
        }
    }
    n
}

#[test]
fn a_snapshot_holds_only_what_is_hers_and_stores_each_file_once() {
    let b = sandbox("holds");
    let m = snap(&b, "first", false, 1_800_000_000);
    let paths: Vec<&str> = m
        .files
        .iter()
        .map(|f| f.path.rsplit('/').next().unwrap())
        .collect();
    assert_eq!(
        paths,
        [
            "katniss",
            "katnissd",
            "katnissd.service",
            "settings.toml",
            "Island.qml",
            "Card.qml"
        ],
        "binaries, units, config, QML; no backups, no other program's, no database"
    );
    assert!(!m.with_data && m.files.iter().all(|f| f.part != Part::Data));
    let modes: Vec<u32> = m.files.iter().map(|f| f.mode).collect();
    assert_eq!(modes[..2], [0o755, 0o755]);
    assert!(m
        .files
        .iter()
        .any(|f| f.path.ends_with("settings.toml") && f.mode == 0o600));
    let n = blobs(&b);
    // The same files again: a second manifest, no new blob.
    let again = snap(&b, "second", false, 1_800_000_060);
    assert_eq!(blobs(&b), n, "unchanged files cost nothing");
    assert_ne!(m.id, again.id);
    // Same second, same label: a different id.
    let third = snap(&b, "second", false, 1_800_000_060);
    assert_ne!(again.id, third.id);
    assert_eq!(snapshot::list(&b.store).len(), 3);
    assert_eq!(snapshot::list(&b.store)[0].id, third.id, "newest first");
    snapshot::verify(&b.store, &m).unwrap();
}

#[test]
fn restore_puts_back_what_changed_and_removes_what_a_change_added() {
    let b = sandbox("restore");
    let m = snap(&b, "before", false, 1_800_000_000);
    put(&b.layout.bin_dir.join("katnissd"), "daemon BROKEN", 0o755);
    put(
        &b.layout.bin_dir.join("katniss-newtool"),
        "added by the change",
        0o755,
    );
    put(&b.layout.ui_dirs[0].join("sub/Card.qml"), "Card v2", 0o644);
    put(&b.layout.ui_dirs[0].join("Extra.qml"), "added", 0o644);
    put(
        &b.layout.config_dir.join("settings.toml"),
        "voice = \"b\"",
        0o600,
    );
    put(&b.layout.config_dir.join("new.toml"), "added config", 0o600);
    put(&b.layout.db_file, "db v2", 0o600);
    let r = snapshot::restore(&b.store, &b.layout, &m.id, &RestoreOpts::default()).unwrap();
    assert_eq!(read(&b.layout.bin_dir.join("katnissd")), "daemon v1");
    assert_eq!(
        std::fs::metadata(b.layout.bin_dir.join("katnissd"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o755
    );
    assert_eq!(read(&b.layout.ui_dirs[0].join("sub/Card.qml")), "Card v1");
    assert_eq!(
        read(&b.layout.config_dir.join("settings.toml")),
        "voice = \"a\""
    );
    // Added code goes; added config stays (it may be the person's); the database is never touched by a code restore.
    assert!(!b.layout.bin_dir.join("katniss-newtool").exists());
    assert!(!b.layout.ui_dirs[0].join("Extra.qml").exists());
    assert_eq!(read(&b.layout.config_dir.join("new.toml")), "added config");
    assert_eq!(read(&b.layout.db_file), "db v2");
    assert_eq!(r.removed.len(), 2);
    // Other programs' files and old backups were never touched.
    assert_eq!(read(&b.layout.bin_dir.join("claude")), "someone else's");
    assert_eq!(
        read(&b.layout.bin_dir.join("katnissd.bak.almanac-1")),
        "an old backup"
    );
    assert_eq!(read(&b.root.join("home/.config/hypr/hyprland.lua")), "hypr");
    // What is on disk now is the snapshot, plus the config file she may not remove.
    let d = snapshot::drift(&b.layout, &m).unwrap();
    assert!(d.changed.is_empty() && d.missing.is_empty(), "{d:?}");
    assert_eq!(d.extra.len(), 1);
    assert!(d.extra[0].ends_with("new.toml"));
}

#[test]
fn the_database_comes_back_only_when_asked_and_only_if_it_was_taken() {
    let b = sandbox("data");
    let code = snap(&b, "code", false, 1_800_000_000);
    let full = snap(&b, "full", true, 1_800_000_100);
    put(&b.layout.db_file, "db v2", 0o600);
    put(&b.layout.db_file.with_extension("sqlite-wal"), "wal", 0o600);
    let e = snapshot::restore(
        &b.store,
        &b.layout,
        &code.id,
        &RestoreOpts {
            with_data: true,
            parts: vec![],
        },
    )
    .unwrap_err();
    assert_eq!(e.code(), "bad_request", "{e}");
    assert_eq!(
        read(&b.layout.db_file),
        "db v2",
        "refused before touching anything"
    );
    snapshot::restore(
        &b.store,
        &b.layout,
        &full.id,
        &RestoreOpts {
            with_data: false,
            parts: vec![],
        },
    )
    .unwrap();
    assert_eq!(read(&b.layout.db_file), "db v2");
    snapshot::restore(
        &b.store,
        &b.layout,
        &full.id,
        &RestoreOpts {
            with_data: true,
            parts: vec![],
        },
    )
    .unwrap();
    assert_eq!(read(&b.layout.db_file), "db v1");
    assert!(
        !b.layout.db_file.with_extension("sqlite-wal").exists(),
        "a stale journal would replay over it"
    );
}

#[test]
fn a_damaged_copy_or_a_forged_manifest_stops_the_restore_before_anything_is_touched() {
    let b = sandbox("damaged");
    let m = snap(&b, "good", false, 1_800_000_000);
    put(&b.layout.bin_dir.join("katnissd"), "daemon v2", 0o755);
    // A blob changed on disk.
    let blob = b.store.blob(
        &m.files
            .iter()
            .find(|f| f.path.ends_with("/katnissd"))
            .unwrap()
            .sha256,
    );
    std::fs::set_permissions(&blob, std::fs::Permissions::from_mode(0o600)).unwrap();
    std::fs::write(&blob, "tampered").unwrap();
    let e = snapshot::restore(&b.store, &b.layout, &m.id, &RestoreOpts::default()).unwrap_err();
    assert_eq!(e.code(), "snapshot_corrupt", "{e}");
    assert_eq!(read(&b.layout.bin_dir.join("katnissd")), "daemon v2");
    assert!(!b.layout.bin_dir.join("katniss.katniss-new").exists());
    // A manifest that names a place outside what she may write.
    let m2 = snap(&b, "forged", false, 1_800_000_500);
    let f = b.store.snapshot_dir(&m2.id).join("manifest.json");
    let forged = std::fs::read_to_string(&f).unwrap().replace(
        &format!("{}/katniss\"", b.layout.bin_dir.display()),
        &format!("{}/.bashrc\"", b.root.join("home").display()),
    );
    std::fs::write(&f, forged).unwrap();
    let e = snapshot::restore(&b.store, &b.layout, &m2.id, &RestoreOpts::default()).unwrap_err();
    assert_eq!(e.code(), "forbidden_path", "{e}");
    assert!(!b.root.join("home/.bashrc").exists());
    assert_eq!(
        snapshot::restore(&b.store, &b.layout, "no-such", &RestoreOpts::default())
            .unwrap_err()
            .code(),
        "snapshot_missing"
    );
}

#[test]
fn the_layout_allows_only_her_files() {
    let b = sandbox("allows");
    let l = &b.layout;
    let ok = |p: PathBuf| l.allows(&p);
    assert_eq!(ok(l.bin_dir.join("katnissd")), Some(Part::Bin));
    assert_eq!(
        ok(l.units_dir.join("katniss-paneld.service")),
        Some(Part::Unit)
    );
    assert_eq!(ok(l.ui_dirs[0].join("a/b.qml")), Some(Part::Ui));
    assert_eq!(ok(l.db_file.clone()), Some(Part::Data));
    for no in [
        l.bin_dir.join("claude"),
        l.bin_dir.join("katnissd.bak.1"),
        l.units_dir.join("sshd.service"),
        l.safe_dir.join("rollback.sh"),
        l.safe_dir.join("blobs/ab/abc"),
        b.root.join("home/.config/hypr/hyprland.lua"),
        b.root.join("home/.bashrc"),
        l.config_dir.join("../hypr/x"),
        PathBuf::from("etc/passwd"),
        PathBuf::from("/etc/passwd"),
    ] {
        assert_eq!(ok(no.clone()), None, "{}", no.display());
    }
}

#[test]
fn drift_names_what_differs_from_a_snapshot() {
    let b = sandbox("drift");
    let m = snap(&b, "base", false, 1_800_000_000);
    assert!(snapshot::drift(&b.layout, &m).unwrap().none());
    put(&b.layout.bin_dir.join("katnissd"), "daemon v2", 0o755);
    std::fs::remove_file(b.layout.bin_dir.join("katniss")).unwrap();
    put(&b.layout.units_dir.join("katniss-x.service"), "new", 0o644);
    let d = snapshot::drift(&b.layout, &m).unwrap();
    assert_eq!(d.changed.len(), 1);
    assert_eq!(d.missing.len(), 1);
    assert_eq!(d.extra.len(), 1);
}

#[test]
fn pruning_keeps_the_newest_the_protected_and_the_young_and_frees_only_unshared_blobs() {
    let b = sandbox("prune");
    let a = snap(&b, "a", false, 1_000_000);
    put(&b.layout.bin_dir.join("katnissd"), "daemon v2", 0o755);
    let c = snap(&b, "c", false, 2_000_000);
    put(&b.layout.bin_dir.join("katnissd"), "daemon v3", 0o755);
    let d = snap(&b, "d", false, 3_000_000);
    put(&b.layout.bin_dir.join("katnissd"), "daemon v4", 0o755);
    let e = snap(&b, "e", false, 1_800_000_000);
    let before = blobs(&b);
    let keep = Keep {
        newest: 1,
        protect: vec![c.id.clone()],
        min_age: 86_400,
    };
    let r = snapshot::prune(&b.store, 1_800_000_100, &keep).unwrap();
    let mut gone = r.snapshots.clone();
    gone.sort();
    let mut want = vec![d.id.clone(), a.id.clone()];
    want.sort();
    assert_eq!(
        gone, want,
        "the old ones beyond the newest, not the protected one, not the young one"
    );
    let left: Vec<String> = snapshot::list(&b.store).into_iter().map(|m| m.id).collect();
    assert_eq!(
        left,
        vec![e.id.clone(), c.id.clone()],
        "the newest, and the protected one"
    );
    assert!(
        blobs(&b) < before && r.blobs >= 1,
        "the removed ones' own katnissd blobs went"
    );
    for m in snapshot::list(&b.store) {
        snapshot::verify(&b.store, &m).unwrap();
    }
}

#[test]
fn the_guard_refuses_the_machinery_and_others_places_and_notes_the_rules() {
    let v = guard::check_diff(&[
        "crates/katnissd/src/t3_ops.rs".into(),
        "ui/qml/Katniss/Island.qml".into(),
    ]);
    assert!(v.ok() && v.notices.is_empty());
    for bad in [
        "crates/katniss-safe/src/apply.rs",
        "docs/SELF-CARE.md",
        "crates/katnissd/src/selfcare.rs",
        "./crates/katniss-safe/Cargo.toml",
        "crates/katnissd/../katniss-safe/src/lib.rs",
        "../outside",
        "/etc/passwd",
        "home/u/.config/hypr/hyprland.lua",
        ".github/workflows/ci.yml",
    ] {
        assert!(!guard::check_diff(&[bad.into()]).ok(), "{bad}");
    }
    let v = guard::check_diff(&["Cargo.toml".into(), "CLAUDE.md".into(), "src/x.rs".into()]);
    assert!(v.ok());
    assert_eq!(v.notices.len(), 2);
}

#[test]
fn a_change_cannot_be_applied_until_it_is_checked_and_moves_only_along_its_states() {
    let b = sandbox("states");
    let mut c = Change::new(
        &new_id("Make the console flicker less!", 1_800_000_000),
        "console flicker",
        1_800_000_000,
    );
    assert!(
        c.id.starts_with("c-2027") && c.id.ends_with("-make-the-console-flicker"),
        "{}",
        c.id
    );
    assert_eq!(c.can_apply().unwrap_err().code(), "not_verified");
    assert!(
        c.advance(State::Applying, 1, "").is_err(),
        "no skipping the gate"
    );
    assert!(c.advance(State::Confirmed, 1, "").is_err());
    c.advance(State::Snapshotted, 1, "").unwrap();
    c.advance(State::Building, 2, "").unwrap();
    c.advance(State::Built, 3, "").unwrap();
    assert_eq!(c.can_apply().unwrap_err().code(), "not_verified");
    c.gate = vec![
        GateStep {
            name: "fmt".into(),
            ok: true,
            output: String::new(),
            secs: 0,
        },
        GateStep {
            name: "test".into(),
            ok: false,
            output: "1 failed".into(),
            secs: 0,
        },
    ];
    c.advance(State::Verified, 4, "").unwrap();
    assert!(
        c.can_apply().is_err(),
        "a failed step blocks it even if someone marks it verified"
    );
    c.gate[1].ok = true;
    assert!(c.can_apply().is_err(), "and nothing staged blocks it too");
    c.save(&b.store).unwrap();
    assert_eq!(Change::load(&b.store, &c.id).unwrap(), c);
    assert_eq!(Change::list(&b.store).len(), 1);
    let mut d = Change::new("c-2", "x", 5);
    d.advance(State::Abandoned, 6, "").unwrap();
    assert!(
        d.advance(State::Snapshotted, 7, "").is_err(),
        "a final state is final"
    );
}

/// A verified change that replaces the daemon with `new_daemon` and the QML card with a new one.
fn verified(b: &Box_, new_daemon: &str) -> Change {
    let mut c = Change::new("c-test", "calmer console", 1_800_000_000);
    c.advance(State::Snapshotted, 1, "").unwrap();
    let stage = b.store.staging_dir(&c.id);
    std::fs::create_dir_all(&stage).unwrap();
    put(&stage.join("katnissd"), new_daemon, 0o755);
    put(&stage.join("Card.qml"), "Card v2", 0o644);
    for (part, target, name) in [
        (Part::Bin, b.layout.bin_dir.join("katnissd"), "katnissd"),
        (
            Part::Ui,
            b.layout.ui_dirs[0].join("sub/Card.qml"),
            "Card.qml",
        ),
    ] {
        c.staged.push(StagedFile {
            part,
            target,
            stage: stage.join(name),
            sha256: hash_file(&stage.join(name)).unwrap(),
        });
    }
    c.gate = vec![GateStep {
        name: "fmt".into(),
        ok: true,
        output: String::new(),
        secs: 0,
    }];
    c.advance(State::Verified, 2, "").unwrap();
    c
}

fn quick() -> Config {
    Config {
        health_within: Duration::from_secs(1),
        probation: Duration::from_secs(30),
        poll: Duration::from_secs(5),
        fail_limit: 3,
    }
}

/// Healthy iff the daemon binary on disk isn't "broken" and the database is v1.
fn health_of(b: &Box_) -> Health {
    let (bin, db) = (b.layout.bin_dir.join("katnissd"), b.layout.db_file.clone());
    Box::new(move || {
        if read(&bin).contains("BROKEN") {
            return Err("the daemon crashed at start".into());
        }
        if read(&db) != "db v1" {
            return Err("the database is a version this daemon can't open".into());
        }
        Ok(())
    })
}

#[test]
fn a_good_update_is_snapshotted_applied_watched_and_then_trusted() {
    let b = sandbox("good");
    let host = Fake {
        health: health_of(&b),
        ..Fake::new(|| Ok(()))
    };
    let mut c = verified(&b, "daemon v2");
    let out = apply::apply(&ctx(&b, &host, &db_copy(&b.layout)), &mut c).unwrap();
    let Outcome::Confirmed {
        snapshot: pre,
        trusted,
    } = out
    else {
        panic!("{out:?}")
    };
    assert_eq!(read(&b.layout.bin_dir.join("katnissd")), "daemon v2");
    assert_eq!(read(&b.layout.ui_dirs[0].join("sub/Card.qml")), "Card v2");
    assert_eq!(c.state, State::Confirmed);
    assert_eq!(c.snapshot.as_deref(), Some(pre.as_str()));
    assert_eq!(b.store.last_good().as_deref(), Some(trusted.as_str()));
    // The snapshot taken before holds the old daemon and the database; the trusted one holds the new daemon.
    let before = snapshot::load(&b.store, &pre).unwrap();
    assert!(before.with_data);
    assert!(before.files.iter().any(|f| f.path.ends_with("/katnissd")
        && f.sha256 == hash_file(&b.store.blob(&f.sha256)).unwrap()));
    let after = snapshot::load(&b.store, &trusted).unwrap();
    assert_ne!(
        before
            .files
            .iter()
            .find(|f| f.path.ends_with("/katnissd"))
            .unwrap()
            .sha256,
        after
            .files
            .iter()
            .find(|f| f.path.ends_with("/katnissd"))
            .unwrap()
            .sha256
    );
    // Stop, swap, start; a notice at the end; no lock left behind; the journal says what happened.
    let said = host.said();
    assert_eq!(said[0], "stop katnissd.service,katniss-paneld.service");
    assert!(said[1].starts_with("start "));
    assert!(host
        .notified()
        .last()
        .unwrap()
        .contains("the update is good"));
    assert!(!apply::Lock::held(&b.store, host.now()));
    let events: Vec<String> = b
        .store
        .journal_tail(10)
        .iter()
        .map(|e| e["event"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(events, ["snapshot", "apply", "snapshot", "confirmed"]);
}

#[test]
fn an_update_that_wont_start_rolls_itself_back_and_says_so() {
    let b = sandbox("wontstart");
    let host = Fake {
        health: health_of(&b),
        ..Fake::new(|| Ok(()))
    };
    let mut c = verified(&b, "daemon BROKEN");
    let out = apply::apply(&ctx(&b, &host, &db_copy(&b.layout)), &mut c).unwrap();
    let Outcome::RolledBack {
        reason,
        data_restored,
        ..
    } = out
    else {
        panic!("{out:?}")
    };
    assert!(reason.contains("crashed at start"), "{reason}");
    assert!(!data_restored, "the code alone brought her back");
    assert_eq!(read(&b.layout.bin_dir.join("katnissd")), "daemon v1");
    assert_eq!(read(&b.layout.ui_dirs[0].join("sub/Card.qml")), "Card v1");
    assert_eq!(c.state, State::RolledBack);
    assert!(
        b.store.last_good().is_none(),
        "a rolled-back change is never trusted"
    );
    assert!(host.notified()[0].contains("rolled the update back"));
}

#[test]
fn an_update_that_fails_while_watched_is_rolled_back_but_a_blip_is_not() {
    // A blip: one bad check, then fine.
    let b = sandbox("blip");
    let n = std::sync::Arc::new(AtomicI64::new(0));
    let n2 = n.clone();
    let host = Fake::new(move || {
        // Call 1 is the start check; call 4 is one bad poll in probation.
        if n2.fetch_add(1, Ordering::SeqCst) == 3 {
            Err("one slow answer".into())
        } else {
            Ok(())
        }
    });
    let mut c = verified(&b, "daemon v2");
    let out = apply::apply(&ctx(&b, &host, &db_copy(&b.layout)), &mut c).unwrap();
    assert!(matches!(out, Outcome::Confirmed { .. }), "{out:?}");
    // The new daemon dies after starting fine: three bad checks in a row end it.
    let b = sandbox("dies");
    let n = std::sync::Arc::new(AtomicI64::new(0));
    let n2 = n.clone();
    let bin = b.layout.bin_dir.join("katnissd");
    let host = Fake::new(move || {
        let k = n2.fetch_add(1, Ordering::SeqCst);
        if read(&bin) == "daemon v2" && k >= 2 {
            Err("exited".into())
        } else {
            Ok(())
        }
    });
    let mut c = verified(&b, "daemon v2");
    let out = apply::apply(&ctx(&b, &host, &db_copy(&b.layout)), &mut c).unwrap();
    let Outcome::RolledBack { reason, .. } = out else {
        panic!("{out:?}")
    };
    assert!(reason.contains("while being watched"), "{reason}");
    assert_eq!(read(&b.layout.bin_dir.join("katnissd")), "daemon v1");
}

#[test]
fn a_build_that_migrated_the_database_takes_the_database_back_with_it() {
    let b = sandbox("migrated");
    let db = b.layout.db_file.clone();
    let bin = b.layout.bin_dir.join("katnissd");
    let host = Fake {
        health: health_of(&b),
        ..Fake::new(|| Ok(()))
    }
    .on_start(move || {
        // The new daemon migrates the schema forward the moment it starts.
        if read(&bin) == "daemon v2" {
            put(&db, "db v2", 0o600);
        }
    });
    let mut c = verified(&b, "daemon v2");
    // Make the new daemon "broken" only through the database it leaves: health requires db v1 and daemon not BROKEN.
    let out = apply::apply(&ctx(&b, &host, &db_copy(&b.layout)), &mut c).unwrap();
    let Outcome::RolledBack { data_restored, .. } = out else {
        panic!("{out:?}")
    };
    assert!(
        data_restored,
        "the old daemon couldn't open the migrated database, so it was put back"
    );
    assert_eq!(read(&b.layout.db_file), "db v1");
    assert_eq!(read(&b.layout.bin_dir.join("katnissd")), "daemon v1");
}

#[test]
fn if_even_the_restore_wont_start_it_says_where_the_shell_script_is() {
    let b = sandbox("restorefail");
    let host = Fake::new(|| Err("nothing comes up".into()));
    let mut c = verified(&b, "daemon v2");
    let out = apply::apply(&ctx(&b, &host, &db_copy(&b.layout)), &mut c).unwrap();
    assert!(matches!(out, Outcome::RestoreFailed { .. }), "{out:?}");
    assert_eq!(c.state, State::RestoreFailed);
    assert_eq!(
        read(&b.layout.bin_dir.join("katnissd")),
        "daemon v1",
        "the files are the old ones even if nothing starts"
    );
    assert!(
        host.notified()[0].contains("rollback.sh"),
        "{:?}",
        host.notified()
    );
}

#[test]
fn nothing_is_touched_when_the_stage_was_tampered_with_or_aims_outside_her_files() {
    let b = sandbox("tamper");
    let host = Fake::new(|| Ok(()));
    let mut c = verified(&b, "daemon v2");
    std::fs::write(&c.staged[0].stage, "something else").unwrap();
    let e = apply::apply(&ctx(&b, &host, &db_copy(&b.layout)), &mut c).unwrap_err();
    assert_eq!(e.code(), "not_verified", "{e}");
    assert_eq!(read(&b.layout.bin_dir.join("katnissd")), "daemon v1");
    assert!(
        host.said().is_empty() && snapshot::list(&b.store).is_empty(),
        "no snapshot, no stop"
    );
    let mut c = verified(&b, "daemon v2");
    c.staged[0].target = b.root.join("home/.bashrc");
    let e = apply::apply(&ctx(&b, &host, &db_copy(&b.layout)), &mut c).unwrap_err();
    assert_eq!(e.code(), "forbidden_path", "{e}");
    assert!(!b.root.join("home/.bashrc").exists());
    // Never the database as a staged file.
    let mut c = verified(&b, "daemon v2");
    c.staged[0].target = b.layout.db_file.clone();
    c.staged[0].part = Part::Data;
    assert_eq!(
        apply::apply(&ctx(&b, &host, &db_copy(&b.layout)), &mut c)
            .unwrap_err()
            .code(),
        "forbidden_path"
    );
}

#[test]
fn one_change_at_a_time() {
    let b = sandbox("lock");
    let host = Fake::new(|| Ok(()));
    let held = apply::Lock::take(&b.store, host.now(), "something else").unwrap();
    let mut c = verified(&b, "daemon v2");
    let e = apply::apply(&ctx(&b, &host, &db_copy(&b.layout)), &mut c).unwrap_err();
    assert!(
        e.to_string().contains("another change is in progress"),
        "{e}"
    );
    assert_eq!(
        apply::watch(&ctx(&b, &host, &db_copy(&b.layout))).unwrap(),
        Watch::Busy
    );
    drop(held);
    assert!(apply::Lock::take(&b.store, host.now(), "again").is_ok());
}

#[test]
fn a_lock_whose_process_died_is_stale_at_once_and_a_stuck_apply_can_be_freed() {
    let b = sandbox("deadlock");
    let host = Fake::new(|| Ok(()));
    let now = host.now();
    let busy = b.store.root.join("busy");
    // What the first live apply left: its process was killed, the file stayed.
    let mut c = verified(&b, "daemon v2");
    c.advance(State::Applying, now, "snapshot taken").unwrap();
    c.save(&b.store).unwrap();
    put(
        &busy,
        &format!("{now} pid=4294967290 applying {}", c.id),
        0o600,
    );
    assert!(!apply::Lock::held(&b.store, now), "no such process");
    // A live owner (this process) still holds it, and then the change can't be freed.
    put(
        &busy,
        &format!("{now} pid={} applying {}", std::process::id(), c.id),
        0o600,
    );
    assert!(apply::Lock::held(&b.store, now));
    assert!(apply::recover(&b.store, now, &mut c)
        .unwrap_err()
        .to_string()
        .contains("still running"));
    // An older lock without a pid is trusted for two hours only.
    put(&busy, &format!("{now} applying {}", c.id), 0o600);
    assert!(apply::Lock::held(&b.store, now + 3600));
    assert!(!apply::Lock::held(&b.store, now + 7201));
    // Dead owner: the change is freed, the stale lock goes, and the journal says so.
    put(
        &busy,
        &format!("{now} pid=4294967290 applying {}", c.id),
        0o600,
    );
    assert_eq!(apply::recover(&b.store, now, &mut c).unwrap(), 0);
    assert_eq!(c.state, State::Abandoned);
    assert!(!busy.exists());
    assert_eq!(
        Change::load(&b.store, &c.id).unwrap().state,
        State::Abandoned
    );
    assert!(b.store.journal_tail(1)[0]["event"] == "apply_interrupted");
    assert!(
        apply::recover(&b.store, now, &mut c).is_err(),
        "only a change that is applying"
    );
}

#[test]
fn going_back_on_request_keeps_a_way_to_go_forward_again() {
    let b = sandbox("goback");
    let old = snap(&b, "good", true, 1_800_000_000);
    put(&b.layout.bin_dir.join("katnissd"), "daemon v2", 0o755);
    put(&b.layout.db_file, "db v2", 0o600);
    let host = Fake::new(|| Ok(()));
    let r = apply::rollback(&ctx(&b, &host, &db_copy(&b.layout)), &old.id, false).unwrap();
    assert_eq!(read(&b.layout.bin_dir.join("katnissd")), "daemon v1");
    assert_eq!(
        read(&b.layout.db_file),
        "db v2",
        "the database stays unless asked"
    );
    assert!(!r.undone && !r.data_restored);
    // And the person can undo the rollback: the snapshot of "before" holds the v2 daemon.
    apply::rollback(
        &ctx(&b, &host, &db_copy(&b.layout)),
        &r.undo_snapshot,
        false,
    )
    .unwrap();
    assert_eq!(read(&b.layout.bin_dir.join("katnissd")), "daemon v2");
    // With the data: the louder yes.
    let r = apply::rollback(&ctx(&b, &host, &db_copy(&b.layout)), &old.id, true).unwrap();
    assert!(r.data_restored);
    assert_eq!(read(&b.layout.db_file), "db v1");
}

#[test]
fn a_rollback_that_doesnt_take_puts_things_as_they_were() {
    let b = sandbox("notake");
    let old = snap(&b, "bad-old", false, 1_800_000_000);
    put(&b.layout.bin_dir.join("katnissd"), "daemon v2", 0o755);
    let bin = b.layout.bin_dir.join("katnissd");
    // The old snapshot's daemon is the one that won't start.
    let host = Fake::new(move || {
        if read(&bin) == "daemon v1" {
            Err("won't start".into())
        } else {
            Ok(())
        }
    });
    let r = apply::rollback(&ctx(&b, &host, &db_copy(&b.layout)), &old.id, false).unwrap();
    assert!(r.undone);
    assert_eq!(read(&b.layout.bin_dir.join("katnissd")), "daemon v2");
    assert!(host.notified()[0].contains("didn't take"));
}

#[test]
fn the_watchdog_restores_last_good_only_when_she_is_down_and_files_differ() {
    let b = sandbox("watch");
    let good = snap(&b, "good", false, 1_800_000_000);
    b.store.set_last_good(&good.id).unwrap();
    let bin = b.layout.bin_dir.join("katnissd");
    let bin2 = bin.clone();
    let host = Fake::new(move || {
        if read(&bin2).contains("BROKEN") {
            Err("down".into())
        } else {
            Ok(())
        }
    });
    assert_eq!(
        apply::watch(&ctx(&b, &host, &db_copy(&b.layout))).unwrap(),
        Watch::Healthy
    );
    put(&bin, "daemon BROKEN", 0o755);
    // Two passes only wait: a restart or a blip must not trigger a restore.
    assert_eq!(
        apply::watch(&ctx(&b, &host, &db_copy(&b.layout))).unwrap(),
        Watch::Waiting { failures: 1 }
    );
    assert_eq!(
        apply::watch(&ctx(&b, &host, &db_copy(&b.layout))).unwrap(),
        Watch::Waiting { failures: 2 }
    );
    assert_eq!(read(&bin), "daemon BROKEN");
    let Watch::Restored { snapshot, changed } =
        apply::watch(&ctx(&b, &host, &db_copy(&b.layout))).unwrap()
    else {
        panic!()
    };
    assert_eq!(snapshot, good.id);
    assert_eq!(changed.len(), 1);
    assert_eq!(read(&bin), "daemon v1");
    assert!(host
        .notified()
        .last()
        .unwrap()
        .contains("last good version is back"));
    // Down while disk is last-good: only a restart; and with no last-good, only a word.
    let host = Fake::new(|| Err("down".into()));
    for _ in 0..2 {
        apply::watch(&ctx(&b, &host, &db_copy(&b.layout))).unwrap();
    }
    assert_eq!(
        apply::watch(&ctx(&b, &host, &db_copy(&b.layout))).unwrap(),
        Watch::Restarted
    );
    assert_eq!(read(&bin), "daemon v1");
    let b2 = sandbox("watch2");
    for _ in 0..2 {
        apply::watch(&ctx(&b2, &host, &db_copy(&b2.layout))).unwrap();
    }
    assert_eq!(
        apply::watch(&ctx(&b2, &host, &db_copy(&b2.layout))).unwrap(),
        Watch::NothingToRestore
    );
}

#[test]
fn rollback_sh_restores_with_nothing_but_the_shell() {
    let b = sandbox("shell");
    let m = snap(&b, "good", false, 1_800_000_000);
    put(&b.layout.bin_dir.join("katnissd"), "daemon BROKEN", 0o755);
    put(&b.layout.ui_dirs[0].join("sub/Card.qml"), "Card v2", 0o644);
    std::fs::remove_file(b.layout.bin_dir.join("katniss")).unwrap();
    let run = |args: &[&str]| {
        std::process::Command::new("sh")
            .arg(b.store.root.join("rollback.sh"))
            .args(args)
            .env("KATNISS_SAFE", &b.store.root)
            .env("KATNISS_NO_SYSTEMD", "1")
            .output()
            .unwrap()
    };
    // A damaged copy changes nothing and says so.
    let blob = b.store.blob(
        &m.files
            .iter()
            .find(|f| f.path.ends_with("settings.toml"))
            .unwrap()
            .sha256,
    );
    std::fs::set_permissions(&blob, std::fs::Permissions::from_mode(0o600)).unwrap();
    std::fs::write(&blob, "tampered").unwrap();
    let o = run(&[&m.id]);
    assert_eq!(
        o.status.code(),
        Some(3),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
    assert_eq!(read(&b.layout.bin_dir.join("katnissd")), "daemon BROKEN");
    std::fs::write(&blob, "voice = \"a\"").unwrap();
    // No id: last-good if there is one, else the newest.
    let o = run(&[]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(read(&b.layout.bin_dir.join("katnissd")), "daemon v1");
    assert_eq!(read(&b.layout.bin_dir.join("katniss")), "cli v1");
    assert_eq!(read(&b.layout.ui_dirs[0].join("sub/Card.qml")), "Card v1");
    assert_eq!(
        std::fs::metadata(b.layout.bin_dir.join("katnissd"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o755
    );
    assert_eq!(run(&["no-such-snapshot"]).status.code(), Some(2));
    // The same script sits in the snapshot's own folder.
    assert!(b.store.snapshot_dir(&m.id).join("rollback.sh").is_file());
}
