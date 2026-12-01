//! The sandbox against the real `bwrap` (skipped where it can't run): a protected file can't be written under it, and
//! anything else can.

use katniss_hands::exec::{Exec, Real, Run};
use katniss_hands::sandbox::{protected_paths, works, wrap};
use katniss_hands::shell::Protect;

#[test]
fn her_files_are_read_only_under_the_sandbox_and_the_rest_is_not() {
    if !works(&Real::default()) {
        eprintln!("bwrap can't run here: skipped");
        return;
    }
    let root = std::env::temp_dir().join(format!("hands-sandbox-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let bin = root.join("home/.local/bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(bin.join("katnissd"), "daemon v1").unwrap();
    std::fs::write(bin.join("claude"), "other").unwrap();
    let safe = root.join("home/.local/share/katniss/safe");
    std::fs::create_dir_all(&safe).unwrap();
    std::fs::write(safe.join("last-good"), "x").unwrap();
    let p = Protect::standard(&root.join("home"), None);
    let paths = protected_paths(&p);
    assert!(
        paths.contains(&bin.join("katnissd"))
            && paths.contains(&safe)
            && !paths.contains(&bin.join("claude"))
    );
    let run = |cmd: &str| {
        Real::default()
            .run(&Run {
                argv: wrap(&p, &["sh".into(), "-c".into(), cmd.into()]),
                ..Run::default()
            })
            .unwrap()
    };
    // Her binary and the store: not writable, not removable, not replaceable.
    for cmd in [
        format!("echo x > {}", bin.join("katnissd").display()),
        format!("rm {}", bin.join("katnissd").display()),
        format!(
            "mv {} {}",
            bin.join("claude").display(),
            bin.join("katnissd").display()
        ),
        format!("echo x > {}", safe.join("last-good").display()),
        format!("touch {}", safe.join("new").display()),
    ] {
        let o = run(&cmd);
        assert!(!o.ok(), "{cmd} should have failed: {o:?}");
    }
    assert_eq!(
        std::fs::read_to_string(bin.join("katnissd")).unwrap(),
        "daemon v1"
    );
    assert_eq!(
        std::fs::read_to_string(safe.join("last-good")).unwrap(),
        "x"
    );
    assert!(!safe.join("new").exists());
    // Another program's file in the same folder is fine, and so is a new one.
    assert!(run(&format!("echo y > {}", bin.join("claude").display())).ok());
    assert!(run(&format!("echo z > {}", bin.join("mytool").display())).ok());
    assert_eq!(std::fs::read_to_string(bin.join("claude")).unwrap(), "y\n");
    // Reading works as ever.
    let o = run(&format!("cat {}", bin.join("katnissd").display()));
    assert_eq!(o.stdout, "daemon v1");
}
