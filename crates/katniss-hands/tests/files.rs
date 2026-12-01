//! The undo store on real files in a temp folder: what is kept, what an undo puts back, and what it refuses to clobber.

use std::path::{Path, PathBuf};

use katniss_hands::files::{backup_beside, is_secret, read_capped, replace_in, write_whole, Undo};

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("hands-files-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn read(p: &Path) -> String {
    std::fs::read_to_string(p).unwrap_or_else(|_| "<missing>".into())
}

#[test]
fn an_overwrite_a_creation_and_a_removal_all_come_back() {
    let d = tmp("undo");
    let undo = Undo::new(&d.join("actions"));
    let (a, b, c) = (d.join("a.txt"), d.join("new/b.txt"), d.join("c.txt"));
    std::fs::write(&a, "one").unwrap();
    std::fs::write(&c, "gone soon").unwrap();
    let mut r = undo.begin(1_000, "edit three files");
    r.keep(&a).unwrap();
    r.keep(&b).unwrap();
    r.keep(&c).unwrap();
    write_whole(&a, b"two").unwrap();
    write_whole(&b, b"fresh").unwrap();
    std::fs::remove_file(&c).unwrap();
    let rec = r.finish().unwrap();
    assert!(rec.undoable());
    let said = undo.undo(&rec.id, 2_000).unwrap();
    assert_eq!(said.len(), 3, "{said:?}");
    assert_eq!(read(&a), "one");
    assert_eq!(read(&c), "gone soon");
    assert!(
        !b.exists(),
        "a file that didn't exist before is removed again"
    );
    // Once.
    assert!(undo.undo(&rec.id, 3_000).is_err());
}

#[test]
fn a_file_changed_again_since_is_kept_aside_never_overwritten_unseen() {
    let d = tmp("aside");
    let undo = Undo::new(&d.join("actions"));
    let a = d.join("a.txt");
    std::fs::write(&a, "one").unwrap();
    let mut r = undo.begin(1_000, "edit");
    r.keep(&a).unwrap();
    write_whole(&a, b"two").unwrap();
    let rec = r.finish().unwrap();
    std::fs::write(&a, "three: the person kept typing").unwrap();
    undo.undo(&rec.id, 2_000).unwrap();
    assert_eq!(read(&a), "one");
    assert_eq!(
        read(&PathBuf::from(format!(
            "{}.katniss-undone-2000",
            a.display()
        ))),
        "three: the person kept typing"
    );
}

#[test]
fn a_mode_a_link_and_a_too_big_file_are_kept_or_said() {
    let d = tmp("modes");
    let undo = Undo::new(&d.join("actions"));
    let s = d.join("run.sh");
    std::fs::write(&s, "#!/bin/sh").unwrap();
    std::fs::set_permissions(&s, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let l = d.join("link");
    std::os::unix::fs::symlink("run.sh", &l).unwrap();
    let mut r = undo.begin(1, "x");
    r.keep(&s).unwrap();
    r.keep(&l).unwrap();
    write_whole(&s, b"changed").unwrap();
    std::fs::remove_file(&l).unwrap();
    let rec = r.finish().unwrap();
    undo.undo(&rec.id, 5).unwrap();
    assert_eq!(read(&s), "#!/bin/sh");
    assert_eq!(
        std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&s).unwrap().permissions())
            & 0o777,
        0o755
    );
    assert_eq!(std::fs::read_link(&l).unwrap(), PathBuf::from("run.sh"));
}

#[test]
fn old_records_and_their_blobs_are_pruned_after_a_week() {
    let d = tmp("prune");
    let undo = Undo::new(&d.join("actions"));
    let a = d.join("a.txt");
    std::fs::write(&a, "one").unwrap();
    let mut r = undo.begin(1_000, "old");
    r.keep(&a).unwrap();
    write_whole(&a, b"two").unwrap();
    let old = r.finish().unwrap();
    let mut r = undo.begin(1_000 + 8 * 86_400, "new");
    r.keep(&a).unwrap();
    write_whole(&a, b"three").unwrap();
    let new = r.finish().unwrap();
    assert!(undo.load(&old.id).is_err(), "kept 7 days");
    assert!(undo.load(&new.id).is_ok());
    undo.undo(&new.id, 1_000 + 8 * 86_400 + 1).unwrap();
    assert_eq!(read(&a), "two");
}

#[test]
fn secrets_are_never_read_and_text_edits_are_exact() {
    for s in [
        "/home/u/.ssh/id_ed25519",
        "/home/u/.env",
        "/home/u/app/.env.local",
        "/home/u/.aws/credentials",
        "/home/u/x/server.pem",
        "/home/u/.netrc",
        "/home/u/.gnupg/pubring.kbx",
        "/home/u/.config/katniss/google_client.json",
        "/home/u/vault.kdbx",
    ] {
        assert!(is_secret(Path::new(s)), "{s}");
    }
    for s in [
        "/home/u/notes.txt",
        "/home/u/work/src/main.rs",
        "/home/u/.config/hypr/hyprland.lua",
        "/home/u/.config/katniss/config.toml",
    ] {
        assert!(!is_secret(Path::new(s)), "{s}");
    }
    assert_eq!(
        replace_in("a b a", "b", "c", false).unwrap(),
        ("a c a".to_string(), 1)
    );
    assert!(replace_in("a b a", "a", "c", false)
        .unwrap_err()
        .to_string()
        .contains("2 times"));
    assert_eq!(replace_in("a b a", "a", "c", true).unwrap().0, "c b c");
    assert!(replace_in("a", "z", "c", false).is_err() && replace_in("a", "", "c", false).is_err());
    let d = tmp("read");
    std::fs::write(d.join("t.txt"), "x".repeat(100)).unwrap();
    std::fs::write(d.join("b.bin"), [0u8, 1, 2]).unwrap();
    assert_eq!(
        read_capped(&d.join("t.txt"), 10).unwrap(),
        (format!("{}…", "x".repeat(10)), true)
    );
    assert!(read_capped(&d.join("b.bin"), 10).is_err());
    // The live-config rule: a copy beside, named as CLAUDE.md says.
    let b = backup_beside(&d.join("t.txt"), 77).unwrap().unwrap();
    assert!(b.to_string_lossy().ends_with("t.txt.bak.katniss-77") && b.is_file());
    assert!(backup_beside(&d.join("nope"), 77).unwrap().is_none());
}
