//! The sandbox (`docs/SELF-CARE.md` §10.4): a command that slips past the classifier still can't write her own binaries,
//! units, config, the safe store or the machinery's source, because they are mounted read-only under it. Enforcement, not
//! policy. Fails closed: with no working `bwrap`, nothing but a look runs.

use std::path::{Path, PathBuf};

use crate::exec::{Exec, Run};
use crate::shell::Protect;

/// Every protected path that exists now (a named prefix is expanded to the files that match it).
pub fn protected_paths(p: &Protect) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = p.under.iter().filter(|u| u.exists()).cloned().collect();
    for (dir, prefix) in &p.named {
        if dir.as_os_str().is_empty() {
            continue;
        }
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            if e.file_name().to_string_lossy().starts_with(prefix.as_str()) {
                out.push(e.path());
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

/// `bwrap … -- inner`: the whole filesystem as it is, the protected paths read-only, a new session (no terminal
/// injection), and gone when the daemon is.
pub fn wrap(p: &Protect, inner: &[String]) -> Vec<String> {
    let mut v: Vec<String> = [
        "bwrap",
        "--dev-bind",
        "/",
        "/",
        "--die-with-parent",
        "--new-session",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    for path in protected_paths(p) {
        let s = path.to_string_lossy().into_owned();
        v.push("--ro-bind".into());
        v.push(s.clone());
        v.push(s);
    }
    v.push("--".into());
    v.extend(inner.iter().cloned());
    v
}

/// Whether the sandbox works here (a user namespace can be made): checked by running it once.
pub fn works(exec: &dyn Exec) -> bool {
    exec.run(&Run {
        argv: ["bwrap", "--dev-bind", "/", "/", "--", "true"]
            .iter()
            .map(|s| s.to_string())
            .collect(),
        timeout: Some(std::time::Duration::from_secs(5)),
        ..Run::default()
    })
    .is_ok_and(|o| o.ok())
}

pub fn in_dir(p: &Path) -> bool {
    p.is_dir()
}
