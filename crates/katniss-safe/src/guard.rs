//! What a change may not touch (`docs/SELF-CARE.md` §3, the *never* row), checked by path against every diff before a
//! change can be verified. The restore side has its own list: [`crate::layout::Layout::allows`].

/// The safe machinery and the rules about it. A change that touches one is refused, not previewed.
pub const PROTECTED: &[&str] = &[
    "crates/katniss-safe/",
    "crates/katniss-hands/",
    "crates/katniss-root/",
    "crates/katnissd/src/hands",
    "docs/SELF-CARE.md",
    "crates/katnissd/src/selfcare",
    "crates/katniss/src/heal",
    "crates/katniss/src/hands",
    "scripts/rollback",
    ".github/",
];

/// Other programs' and the person's own places: never a change's business, whatever path form it is written in.
pub const OUTSIDE: &[&str] = &[
    ".config/hypr",
    ".config/omarchy",
    ".ssh/",
    ".gnupg/",
    ".bashrc",
    ".zshrc",
    ".profile",
    ".local/share/katniss/safe",
    "etc/",
    "usr/",
    "boot/",
];

/// Touched, allowed, and said in the preview because they change what the project promises.
pub const NOTICE: &[(&str, &str)] = &[
    (
        "Cargo.toml",
        "changes the project's dependencies or members",
    ),
    ("Cargo.lock", "changes the locked dependencies"),
    ("CLAUDE.md", "changes the project's rules"),
    ("docs/DECISIONS.md", "changes a recorded decision"),
    ("docs/VOICE.md", "changes the voice rules"),
    ("scripts/ds-lint.py", "changes a gate (the design lint)"),
];

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Verdict {
    /// `(path, why)`: any one of these ends the change.
    pub forbidden: Vec<(String, &'static str)>,
    /// `(path, what it means)`: said in the apply preview.
    pub notices: Vec<(String, &'static str)>,
}

impl Verdict {
    pub fn ok(&self) -> bool {
        self.forbidden.is_empty()
    }
}

fn clean(p: &str) -> Option<String> {
    let p = p.trim().trim_start_matches("./");
    if p.is_empty() || p.contains('\\') || p.contains('\0') {
        return None;
    }
    let mut parts = Vec::new();
    for seg in p.split('/') {
        match seg {
            "" | "." => {}
            ".." => return None,
            s => parts.push(s),
        }
    }
    Some(parts.join("/"))
}

/// Checks the paths a diff touches (relative to the repository; both sides of a rename).
pub fn check_diff(paths: &[String]) -> Verdict {
    let mut v = Verdict::default();
    for raw in paths {
        let Some(p) = clean(raw) else {
            v.forbidden
                .push((raw.clone(), "a path that leaves the repository"));
            continue;
        };
        if raw.trim_start().starts_with('/') {
            v.forbidden.push((raw.clone(), "an absolute path"));
            continue;
        }
        if PROTECTED
            .iter()
            .any(|x| p.starts_with(*x) || p == x.trim_end_matches('/'))
        {
            v.forbidden
                .push((p, "it is the machinery that takes her back"));
            continue;
        }
        if OUTSIDE.iter().any(|x| p.contains(x)) {
            v.forbidden.push((p, "it isn't hers to change"));
            continue;
        }
        if let Some((_, why)) = NOTICE.iter().find(|(n, _)| *n == p) {
            v.notices.push((p, why));
        }
    }
    v
}
