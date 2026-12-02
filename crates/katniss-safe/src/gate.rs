//! The gate (`docs/SELF-CARE.md` §4): what a change must pass before it can be offered. Run in the change's own
//! worktree, never in the person's checkout. Its steps are a constant here, in the protected crate, so a change cannot
//! quietly shorten them.

use std::path::{Path, PathBuf};

use crate::change::{Change, GateStep, StagedFile, State};
use crate::guard;
use crate::land;
use crate::layout::{Layout, Part};
use crate::store::{hash_file, Store};
use crate::{Error, Result};

/// Runs a command in `dir` with `env` and says whether it passed and the end of its output.
pub trait Runner {
    fn run(&self, dir: &Path, env: &[(String, String)], cmd: &[&str]) -> (bool, String);
}

/// The real thing: `std::process::Command`.
pub struct Shell;

impl Runner for Shell {
    fn run(&self, dir: &Path, env: &[(String, String)], cmd: &[&str]) -> (bool, String) {
        let Some((prog, args)) = cmd.split_first() else {
            return (false, "no command".into());
        };
        match std::process::Command::new(prog)
            .args(args)
            .current_dir(dir)
            .envs(env.iter().cloned())
            .output()
        {
            Ok(o) => {
                let mut text = String::from_utf8_lossy(&o.stdout).into_owned();
                text.push_str(&String::from_utf8_lossy(&o.stderr));
                (o.status.success(), text)
            }
            Err(e) => (false, format!("{prog}: {e}")),
        }
    }
}

/// The binaries the gate builds and, if they changed, stages.
pub const BINARIES: &[&str] = &["katnissd", "katniss", "katniss-paneld"];

/// `(name, command)`: every step, in order. A failed step ends the gate. `packages` are the crates the change touched
/// (`None`: the whole workspace, when a workspace-level file changed): the lint and the tests cover those, the release
/// build compiles every binary and so everything that depends on them.
pub fn steps(
    touches_rust: bool,
    packages: Option<&[String]>,
    qml: &[String],
) -> Vec<(String, Vec<String>)> {
    let mut v: Vec<(String, Vec<String>)> = Vec::new();
    let c = |s: &[&str]| s.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    if touches_rust {
        let mut scope: Vec<String> = Vec::new();
        match packages {
            Some(p) if !p.is_empty() => {
                for name in p {
                    scope.push("-p".into());
                    scope.push(name.clone());
                }
            }
            _ => scope.push("--workspace".into()),
        }
        v.push(("format".into(), c(&["cargo", "fmt", "--check"])));
        let mut lint = c(&["cargo", "clippy"]);
        lint.extend(scope.iter().cloned());
        lint.extend(c(&["--all-targets", "--", "-D", "warnings"]));
        v.push(("lint".into(), lint));
        let mut tests = c(&["cargo", "test"]);
        tests.extend(scope);
        v.push(("tests".into(), tests));
        let mut b = c(&["cargo", "build", "--release"]);
        for bin in BINARIES {
            b.push("-p".into());
            b.push((*bin).into());
        }
        v.push(("build".into(), b));
    }
    if !qml.is_empty() {
        let mut q = c(&["qmllint"]);
        q.extend(qml.iter().cloned());
        v.push(("qml".into(), q));
    }
    v
}

/// The crates a change touched, by package name; `None` when a file outside any one crate (the workspace manifest, a
/// loose `.rs`) changed and so the whole workspace is in scope.
pub fn touched_packages(worktree: &Path, paths: &[String]) -> Option<Vec<String>> {
    let mut names: Vec<String> = Vec::new();
    for p in paths {
        let rust_related = p.ends_with(".rs")
            || p.ends_with("Cargo.toml")
            || p.ends_with("Cargo.lock")
            || p.starts_with(".cargo/")
            || p.starts_with("rust-toolchain");
        if !rust_related {
            continue;
        }
        if p == "Cargo.lock" {
            // The lock follows a crate's manifest; on its own it changes nothing a crate's tests could see.
            continue;
        }
        let rest = p.strip_prefix("crates/")?;
        let dir = rest.split('/').next().unwrap_or("");
        let manifest = worktree.join("crates").join(dir).join("Cargo.toml");
        let Some(name) = package_name(&manifest) else {
            // A crate that was deleted or renamed: let the whole workspace say whether it still stands.
            return None;
        };
        if !names.contains(&name) {
            names.push(name);
        }
    }
    (!names.is_empty()).then_some(names)
}

fn package_name(manifest: &Path) -> Option<String> {
    let text = std::fs::read_to_string(manifest).ok()?;
    let mut in_package = false;
    for line in text.lines() {
        let l = line.trim();
        if l.starts_with('[') {
            in_package = l == "[package]";
        } else if in_package {
            if let Some(rest) = l.strip_prefix("name") {
                let v = rest.trim_start().strip_prefix('=')?.trim();
                return Some(v.trim_matches('"').to_string());
            }
        }
    }
    None
}

/// Names of the tests a `cargo test` run reported as failed.
fn failed_tests(out: &str) -> Vec<String> {
    out.lines()
        .filter_map(|l| l.strip_prefix("test "))
        .filter_map(|l| l.strip_suffix(" ... FAILED"))
        .map(|n| n.trim().to_string())
        .collect()
}

fn tail(text: &str, lines: usize) -> String {
    let all: Vec<&str> = text.lines().collect();
    all[all.len().saturating_sub(lines)..].join("\n")
}

/// Files the worktree changed against `base` (committed and not), both sides of a rename; deleted files too.
pub fn changed_paths(
    runner: &dyn Runner,
    worktree: &Path,
    base: &str,
) -> std::result::Result<Vec<String>, String> {
    let (ok, committed) = runner.run(
        worktree,
        &[],
        &["git", "diff", "--name-only", &format!("{base}...HEAD")],
    );
    if !ok {
        return Err(format!("git diff failed: {}", tail(&committed, 3)));
    }
    let (ok, dirty) = runner.run(
        worktree,
        &[],
        &["git", "status", "--porcelain", "--untracked-files=all"],
    );
    if !ok {
        return Err(format!("git status failed: {}", tail(&dirty, 3)));
    }
    let mut out: Vec<String> = committed
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect();
    for l in dirty.lines() {
        // `XY path` or `XY old -> new`
        let rest = l.get(3..).unwrap_or("").trim();
        for p in rest.split(" -> ") {
            let p = p.trim().trim_matches('"');
            if !p.is_empty() {
                out.push(p.to_string());
            }
        }
    }
    out.sort();
    out.dedup();
    Ok(out)
}

pub struct Gate<'a> {
    pub store: &'a Store,
    pub layout: &'a Layout,
    pub runner: &'a dyn Runner,
    pub worktree: &'a Path,
    /// `main`: what the change is measured against.
    pub base: &'a str,
    /// Cargo's target folder for the gate's build (the disk is full: one shared, reused folder).
    pub target_dir: &'a Path,
    /// Where tests may put temporary files.
    pub tmp_dir: &'a Path,
    pub at: i64,
}

/// Runs the gate on `change`, recording each step, and stages what passed. Ends `verified` or `failed`; an error is for
/// the machinery (a record that can't be saved), not for a failing step.
pub fn verify(g: &Gate<'_>, change: &mut Change, on_step: &mut dyn FnMut(&GateStep)) -> Result<()> {
    if !matches!(
        change.state,
        State::Snapshotted | State::Building | State::Built | State::Verified | State::Failed
    ) {
        return Err(Error::Invalid(format!(
            "a change that is {} can't be checked",
            change.state.word()
        )));
    }
    if change.state != State::Building {
        change.advance(State::Building, g.at, "checking")?;
    }
    change.gate.clear();
    change.staged.clear();
    let fail =
        |change: &mut Change, step: GateStep, on_step: &mut dyn FnMut(&GateStep)| -> Result<()> {
            on_step(&step);
            let why = format!("{} failed", step.name);
            change.gate.push(step);
            change.advance(State::Failed, g.at, &why)?;
            change.save(g.store)
        };
    let pass =
        |change: &mut Change, name: &str, output: String, on_step: &mut dyn FnMut(&GateStep)| {
            let s = GateStep {
                name: name.into(),
                ok: true,
                output,
                secs: 0,
            };
            on_step(&s);
            change.gate.push(s);
        };

    // 0. What is checked is what is committed, on top of today's main: an uncommitted file would be built but never
    // merged, and a build that lacks main's newer work would, once installed, take that work off the machine.
    let (_, dirty) = g.runner.run(
        g.worktree,
        &[],
        &["git", "status", "--porcelain", "--untracked-files=no"],
    );
    if !dirty.trim().is_empty() {
        let files = dirty.lines().take(5).collect::<Vec<_>>().join("\n");
        return fail(
            change,
            GateStep {
                name: "tree".into(),
                ok: false,
                output: format!("commit your work on the branch first; uncommitted:\n{files}"),
                secs: 0,
            },
            on_step,
        );
    }
    let started = std::time::Instant::now();
    match land::bring_in_main(g.runner, g.worktree) {
        Ok(merged) => pass(
            change,
            "main",
            if merged {
                "merged today's main into the branch".into()
            } else {
                "the branch already has today's main".into()
            },
            on_step,
        ),
        Err(why) => {
            return fail(
                change,
                GateStep {
                    name: "main".into(),
                    ok: false,
                    output: format!("{why}. Resolve it on the branch, commit, and check again."),
                    secs: started.elapsed().as_secs(),
                },
                on_step,
            )
        }
    }

    // 1. The path guard: the one step a change can never get past by being clever.
    let paths = match changed_paths(g.runner, g.worktree, g.base) {
        Ok(p) => p,
        Err(e) => {
            return fail(
                change,
                GateStep {
                    name: "paths".into(),
                    ok: false,
                    output: e,
                    secs: 0,
                },
                on_step,
            )
        }
    };
    if paths.is_empty() {
        return fail(
            change,
            GateStep {
                name: "paths".into(),
                ok: false,
                output: "the worktree has no changes".into(),
                secs: 0,
            },
            on_step,
        );
    }
    let verdict = guard::check_diff(&paths);
    if !verdict.ok() {
        let out = verdict
            .forbidden
            .iter()
            .map(|(p, why)| format!("{p}: {why}"))
            .collect::<Vec<_>>()
            .join("\n");
        return fail(
            change,
            GateStep {
                name: "paths".into(),
                ok: false,
                output: out,
                secs: 0,
            },
            on_step,
        );
    }
    change.notices = verdict
        .notices
        .iter()
        .map(|(p, why)| format!("{p} {why}"))
        .collect();
    let (_, stat) = g.runner.run(
        g.worktree,
        &[],
        &["git", "diff", "--shortstat", &format!("{}...HEAD", g.base)],
    );
    change.diffstat = format!("{} files; {}", paths.len(), stat.trim());
    pass(
        change,
        "paths",
        format!("{} files, none of them off limits", paths.len()),
        on_step,
    );

    // 2. The checks and the build.
    let touches_rust = paths
        .iter()
        .any(|p| p.ends_with(".rs") || p.ends_with("Cargo.toml") || p.ends_with("Cargo.lock"));
    let qml: Vec<String> = paths
        .iter()
        .filter(|p| {
            (p.starts_with("ui/qml/") || p.starts_with("ui/omarchy-plugin/"))
                && p.ends_with(".qml")
                && g.worktree.join(p).is_file()
        })
        .cloned()
        .collect();
    let env = vec![
        (
            "CARGO_TARGET_DIR".to_string(),
            g.target_dir.to_string_lossy().into_owned(),
        ),
        (
            "TMPDIR".to_string(),
            g.tmp_dir.to_string_lossy().into_owned(),
        ),
    ];
    let packages = touched_packages(g.worktree, &paths);
    for (name, cmd) in steps(touches_rust, packages.as_deref(), &qml) {
        let cmd: Vec<&str> = cmd.iter().map(String::as_str).collect();
        let t0 = std::time::Instant::now();
        let (mut ok, mut out) = g.runner.run(g.worktree, &env, &cmd);
        let mut note = String::new();
        // Load-sensitive tests: the failed ones run once more, alone (CLAUDE.md: re-run only the failures). A test that
        // passes then is named in the record; one that still fails ends the gate.
        if !ok && name == "tests" {
            let failed = failed_tests(&out);
            if !failed.is_empty() && failed.len() <= 3 {
                let mut again: Vec<&str> = cmd.clone();
                again.push("--");
                again.extend(failed.iter().map(String::as_str));
                again.push("--exact");
                let (ok2, out2) = g.runner.run(g.worktree, &env, &again);
                if ok2 {
                    ok = true;
                    note = format!(
                        "passed on a second run, alone (slow machine?): {}\n",
                        failed.join(", ")
                    );
                } else {
                    out = out2;
                }
            }
        }
        let step = GateStep {
            name: name.clone(),
            ok,
            output: format!("{note}{}", tail(&out, 40)),
            secs: t0.elapsed().as_secs(),
        };
        if !ok {
            return fail(change, step, on_step);
        }
        on_step(&step);
        change.gate.push(step);
    }
    if !touches_rust && qml.is_empty() {
        return fail(
            change,
            GateStep {
                name: "scope".into(),
                ok: false,
                output: "the change touches neither Rust nor QML; there is nothing here to apply"
                    .into(),
                secs: 0,
            },
            on_step,
        );
    }

    // 3. Stage what will be put in place: built binaries that differ from the installed ones, changed QML files.
    let stage = g.store.staging_dir(&change.id);
    let _ = std::fs::remove_dir_all(&stage);
    std::fs::create_dir_all(&stage).map_err(|e| Error::Io(format!("{}: {e}", stage.display())))?;
    let mut staged: Vec<StagedFile> = Vec::new();
    let mut add = |part: Part, built: PathBuf, target: PathBuf, name: &str| -> Result<()> {
        let dest = stage.join(format!("{}-{name}", staged.len()));
        std::fs::copy(&built, &dest).map_err(|e| Error::Io(format!("{}: {e}", built.display())))?;
        let mode = std::os::unix::fs::PermissionsExt::mode(
            &std::fs::metadata(&built)
                .map_err(|e| Error::Io(e.to_string()))?
                .permissions(),
        ) & 0o7777;
        std::fs::set_permissions(&dest, std::os::unix::fs::PermissionsExt::from_mode(mode))
            .map_err(|e| Error::Io(e.to_string()))?;
        let sha = hash_file(&dest)?;
        if hash_file(&target).is_ok_and(|h| h == sha) {
            let _ = std::fs::remove_file(&dest);
            return Ok(());
        }
        staged.push(StagedFile {
            part,
            target,
            stage: dest,
            sha256: sha,
        });
        Ok(())
    };
    if touches_rust {
        for bin in BINARIES {
            let built = g.target_dir.join("release").join(bin);
            if built.is_file() {
                add(Part::Bin, built, g.layout.bin_dir.join(bin), bin)?;
            }
        }
    }
    for p in &qml {
        let rel = p
            .strip_prefix("ui/qml/")
            .map(|r| (0usize, r))
            .or_else(|| p.strip_prefix("ui/omarchy-plugin/").map(|r| (1usize, r)));
        if let Some((i, rel)) = rel {
            if let Some(dir) = g.layout.ui_dirs.get(i) {
                add(
                    Part::Ui,
                    g.worktree.join(p),
                    dir.join(rel),
                    rel.rsplit('/').next().unwrap_or(rel),
                )?;
            }
        }
    }
    if staged.is_empty() {
        return fail(
            change,
            GateStep {
                name: "stage".into(),
                ok: false,
                output: "the build produced nothing that differs from what is installed".into(),
                secs: 0,
            },
            on_step,
        );
    }
    for f in &staged {
        if g.layout.allows(&f.target) != Some(f.part) {
            return Err(Error::Forbidden(f.target.display().to_string()));
        }
    }
    let n = staged.len();
    change.staged = staged;
    pass(change, "stage", format!("{n} file(s) staged"), on_step);
    change.commit = {
        let (ok, sha) = g.runner.run(g.worktree, &[], &["git", "rev-parse", "HEAD"]);
        ok.then(|| sha.trim().to_string())
    };
    change.advance(State::Built, g.at, "built")?;
    change.advance(State::Verified, g.at, "every step passed")?;
    change.save(g.store)
}
