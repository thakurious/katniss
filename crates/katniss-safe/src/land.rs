//! Landing: a change that has been applied and trusted is merged into the local `main`, so the next install of `main`
//! (by anyone) carries it instead of silently dropping it. Local only: nothing is ever pushed from here.
//!
//! Safe by construction: the change's branch already holds `main` (the gate merges it in before building), so landing is
//! a fast-forward of `main`; if `main` moved since, it is merged into the branch first and a conflict stops the landing
//! with the files named, leaving `main` untouched. A refusal is a result to retry later (the watchdog does), not a
//! failure of the change.

use std::path::{Path, PathBuf};

use crate::change::Change;
use crate::gate::Runner;
use crate::{Error, Result};

/// The branch changes land on.
pub const MAIN: &str = "main";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Landed {
    /// `main` now points here.
    pub head: String,
    /// `main` had moved, so it was merged into the branch first.
    pub merged_main: bool,
    /// It was in `main` already (the person merged it by hand).
    pub already: bool,
}

fn git(r: &dyn Runner, dir: &Path, args: &[&str]) -> (bool, String) {
    let mut cmd = vec!["git"];
    cmd.extend_from_slice(args);
    let (ok, out) = r.run(dir, &[], &cmd);
    (ok, out.trim().to_string())
}

fn first_lines(text: &str, n: usize) -> String {
    text.lines().take(n).collect::<Vec<_>>().join("; ")
}

/// The checkout that has `main` checked out, if one does (moving the branch under it would leave its files wrong).
fn main_checkout(r: &dyn Runner, dir: &Path) -> Option<PathBuf> {
    let (ok, out) = git(r, dir, &["worktree", "list", "--porcelain"]);
    if !ok {
        return None;
    }
    let mut path: Option<PathBuf> = None;
    for line in out.lines() {
        if let Some(p) = line.strip_prefix("worktree ") {
            path = Some(PathBuf::from(p));
        } else if line.strip_prefix("branch ") == Some(&format!("refs/heads/{MAIN}")) {
            return path;
        }
    }
    None
}

/// Applying a change copies its QML into the checkout that `main` is checked out in, so that checkout is dirty with
/// exactly the files about to arrive, and git refuses to fast-forward over them even when they are identical. A tracked
/// file whose content already equals the incoming version is reset to the checked-out one (the merge writes the same
/// bytes back); a file that differs is somebody's own work and stays, blocking the merge.
fn clear_what_is_already_there(r: &dyn Runner, dir: &Path, incoming: &str) {
    let (_, status) = git(r, dir, &["status", "--porcelain", "--untracked-files=no"]);
    for line in status.lines() {
        // `git()` trims the whole output, which can eat the first line's leading space: split on the status code instead.
        let Some((_, path)) = line.trim_start().split_once(' ') else {
            continue;
        };
        let path = path.trim();
        if path.contains(" -> ") || path.starts_with('"') {
            continue;
        }
        if git(r, dir, &["diff", "--quiet", incoming, "--", path]).0 {
            let _ = git(r, dir, &["checkout", "HEAD", "--", path]);
        }
    }
}

/// `a` is an ancestor of (or the same as) `b`.
pub fn is_ancestor(r: &dyn Runner, dir: &Path, a: &str, b: &str) -> bool {
    git(r, dir, &["merge-base", "--is-ancestor", a, b]).0
}

/// Whether `main` has commits the change's commit doesn't have: what was built is not what `main` is.
pub fn main_moved(r: &dyn Runner, worktree: &Path, commit: &str) -> bool {
    !is_ancestor(r, worktree, MAIN, commit)
}

/// Merges `main` into the worktree's branch. Ok(true) when something was merged, Ok(false) when `main` was already in.
/// A conflict is aborted and named: the branch is as it was.
pub fn bring_in_main(r: &dyn Runner, worktree: &Path) -> std::result::Result<bool, String> {
    if is_ancestor(r, worktree, MAIN, "HEAD") {
        return Ok(false);
    }
    let (ok, out) = git(r, worktree, &["merge", "--no-edit", MAIN]);
    if ok {
        return Ok(true);
    }
    let (_, files) = git(r, worktree, &["diff", "--name-only", "--diff-filter=U"]);
    let _ = git(r, worktree, &["merge", "--abort"]);
    let files = if files.is_empty() {
        first_lines(&out, 2)
    } else {
        first_lines(&files, 6)
    };
    Err(format!("it conflicts with main in: {files}"))
}

/// Merges the confirmed `change` into `main`, locally. Records it on the change. `repo` is any folder inside the
/// repository, used to say that a change is already in `main` when its worktree has been removed since.
pub fn land(r: &dyn Runner, change: &mut Change, repo: Option<&Path>, at: i64) -> Result<Landed> {
    let (Some(wt), Some(commit)) = (change.worktree.clone(), change.commit.clone()) else {
        return Err(Error::Invalid(
            "the change has no worktree or commit to merge".into(),
        ));
    };
    let wt = PathBuf::from(wt);
    if !wt.is_dir() {
        if let Some(dir) = repo.filter(|d| d.is_dir()) {
            if is_ancestor(r, dir, &commit, MAIN) {
                let (_, head) = git(r, dir, &["rev-parse", MAIN]);
                change.landed = Some(head.clone());
                change.note(at, "already in main (its worktree is gone)");
                return Ok(Landed {
                    head,
                    merged_main: false,
                    already: true,
                });
            }
        }
        return Err(Error::Invalid(format!(
            "its worktree {} is gone and it isn't in main",
            wt.display()
        )));
    }
    if let Some(head) = change.landed.clone() {
        return Ok(Landed {
            head,
            merged_main: false,
            already: true,
        });
    }
    if is_ancestor(r, &wt, &commit, MAIN) {
        let (_, head) = git(r, &wt, &["rev-parse", MAIN]);
        change.landed = Some(head.clone());
        change.note(at, "already in main");
        return Ok(Landed {
            head,
            merged_main: false,
            already: true,
        });
    }
    let (_, head) = git(r, &wt, &["rev-parse", "HEAD"]);
    if head != commit {
        return Err(Error::Invalid(
            "its branch has new commits since the checks; check it again".into(),
        ));
    }
    let (_, dirty) = git(r, &wt, &["status", "--porcelain", "--untracked-files=no"]);
    if !dirty.is_empty() {
        return Err(Error::Invalid(format!(
            "its worktree has uncommitted changes ({})",
            first_lines(&dirty, 3)
        )));
    }
    let merged_main = bring_in_main(r, &wt).map_err(Error::Invalid)?;
    let (_, new_head) = git(r, &wt, &["rev-parse", "HEAD"]);
    let (_, old_main) = git(r, &wt, &["rev-parse", MAIN]);
    let (ok, out) = match main_checkout(r, &wt) {
        // Main is checked out somewhere: move it there, so that checkout's files follow (and refuse, with the files
        // named, if someone's uncommitted work is in the way).
        Some(dir) => {
            clear_what_is_already_there(r, &dir, &new_head);
            git(r, &dir, &["merge", "--ff-only", &new_head])
        }
        None => git(
            r,
            &wt,
            &[
                "update-ref",
                &format!("refs/heads/{MAIN}"),
                &new_head,
                &old_main,
            ],
        ),
    };
    if !ok {
        return Err(Error::Invalid(format!(
            "main couldn't be moved: {}",
            first_lines(&out, 4)
        )));
    }
    change.landed = Some(new_head.clone());
    change.note(
        at,
        &format!(
            "merged into main ({}){}",
            &new_head[..new_head.len().min(10)],
            if merged_main {
                " after merging main in"
            } else {
                ""
            }
        ),
    );
    Ok(Landed {
        head: new_head,
        merged_main,
        already: false,
    })
}
