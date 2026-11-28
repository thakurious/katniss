//! Project keys (PLAN §1.5): the normalized `origin` URL, else `local:<repo root>`. Every clone and
//! worktree of one remote is one project.

use std::path::{Path, PathBuf};
use std::process::Command;

/// `github.com/owner/repo` from any common remote URL form, or `None` for a remote that is a local
/// path or isn't a URL at all. Credentials and ports are dropped; the result is lower-case.
pub fn normalize_remote(url: &str) -> Option<String> {
    let url = url.trim();
    if url.is_empty() {
        return None;
    }
    let (host, path) = if let Some((scheme, rest)) = url.split_once("://") {
        let scheme = scheme.to_ascii_lowercase();
        if !matches!(
            scheme.as_str(),
            "https" | "http" | "ssh" | "git" | "git+ssh" | "ssh+git"
        ) {
            return None; // file://, or something we don't know
        }
        let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
        let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
        // `ssh://git@host:22/…`, `https://host:443/…`; also tolerate `ssh://git@host:owner/repo`.
        let (host, path) = match host.split_once(':') {
            Some((h, port)) if port.bytes().all(|c| c.is_ascii_digit()) => (h, path.to_string()),
            Some((h, first)) => (h, format!("{first}/{path}")),
            None => (host, path.to_string()),
        };
        (host.to_string(), path)
    } else {
        // scp-like `user@host:path` or `host:path`. A path with a `/` before the colon is local.
        let (left, path) = url.split_once(':')?;
        if left.contains('/') || left.is_empty() || path.starts_with("//") {
            return None;
        }
        let host = left.rsplit_once('@').map_or(left, |(_, h)| h);
        (host.to_string(), path.to_string())
    };
    if host.is_empty() || !host.contains(|c: char| c.is_ascii_alphanumeric()) {
        return None;
    }
    let path = path
        .split(['?', '#'])
        .next()
        .unwrap_or("")
        .trim_matches('/');
    let path = path
        .strip_suffix(".git")
        .unwrap_or(path)
        .trim_end_matches('/');
    let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    if segments.is_empty() || segments.iter().any(|s| *s == "." || *s == "..") {
        return None;
    }
    Some(format!("{}/{}", host, segments.join("/")).to_ascii_lowercase())
}

/// The project key for a repo with `origin` remote `remote` whose root is `root`.
pub fn project_key(remote: Option<&str>, root: &Path) -> String {
    remote
        .and_then(normalize_remote)
        .unwrap_or_else(|| format!("local:{}", root.display()))
}

/// The display name: the last path segment of the key.
pub fn display_name(key: &str) -> String {
    let key = key.strip_prefix("local:").unwrap_or(key);
    key.trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or(key)
        .to_string()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repo {
    /// Working tree root (`--show-toplevel`).
    pub root: PathBuf,
    /// Shared git dir (`--git-common-dir`), the same for every worktree of one clone.
    pub common_dir: PathBuf,
    pub remote: Option<String>,
    pub key: String,
}

/// The repo containing `dir`, or `None` when `dir` isn't inside a work tree (an "Unfiled" session).
pub fn resolve_repo(dir: &Path) -> Option<Repo> {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["rev-parse", "--show-toplevel", "--git-common-dir"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8(out.stdout).ok()?;
    let mut lines = text.lines();
    let root = PathBuf::from(lines.next()?);
    let common = PathBuf::from(lines.next()?);
    let common_dir = if common.is_absolute() {
        common
    } else {
        dir.join(common)
    };
    let common_dir = common_dir.canonicalize().unwrap_or(common_dir);
    let remote = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["config", "--get", "remote.origin.url"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let key = project_key(remote.as_deref(), &root);
    Some(Repo {
        root,
        common_dir,
        remote,
        key,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "github.com/acme-co/acme-platform";

    #[test]
    fn twenty_url_forms_normalize() {
        let same = [
            "https://github.com/Acme-co/acme-platform.git",
            "https://github.com/Acme-co/acme-platform",
            "https://github.com/Acme-co/acme-platform/",
            "https://github.com/Acme-co/acme-platform.git/",
            "http://github.com/acme-co/acme-platform",
            "HTTPS://GitHub.com/ACME-CO/Acme-Platform.git",
            "https://alex@github.com/Acme-co/acme-platform.git",
            "https://x-access-token:ghs_abc123@github.com/Acme-co/acme-platform.git",
            "https://github.com:443/Acme-co/acme-platform.git",
            "git@github.com:Acme-co/acme-platform.git",
            "git@github.com:Acme-co/acme-platform",
            "github.com:Acme-co/acme-platform.git",
            "ssh://git@github.com/Acme-co/acme-platform.git",
            "ssh://git@github.com:22/Acme-co/acme-platform.git",
            "ssh://git@github.com:Acme-co/acme-platform.git",
            "git+ssh://git@github.com/Acme-co/acme-platform.git",
            "git://github.com/Acme-co/acme-platform.git",
            "  https://github.com/Acme-co/acme-platform.git\n",
        ];
        for url in same {
            assert_eq!(normalize_remote(url).as_deref(), Some(KEY), "{url:?}");
        }
        let other = [
            (
                "https://gitlab.com/Group/Sub/Repo.git",
                "gitlab.com/group/sub/repo",
            ),
            (
                "git@bitbucket.org:Owner/Repo.git",
                "bitbucket.org/owner/repo",
            ),
            (
                "https://dev.azure.com/org/proj/_git/repo",
                "dev.azure.com/org/proj/_git/repo",
            ),
            ("git@github-work:owner/repo.git", "github-work/owner/repo"),
        ];
        for (url, key) in other {
            assert_eq!(normalize_remote(url).as_deref(), Some(key), "{url:?}");
        }
        assert_eq!(same.len() + other.len(), 22);
    }

    #[test]
    fn local_and_junk_remotes_are_not_keys() {
        for url in [
            "",
            "/srv/git/repo.git",
            "../sibling",
            "./x",
            "file:///srv/git/repo.git",
            "https://github.com/",
            "git@github.com:",
            "https://github.com/../etc",
        ] {
            assert_eq!(normalize_remote(url), None, "{url:?}");
        }
    }

    #[test]
    fn credentials_never_reach_the_key() {
        let k = normalize_remote("https://user:hunter2-secret@github.com/a/b.git").unwrap();
        assert!(!k.contains("hunter2"));
        assert!(!k.contains("user"));
    }

    #[test]
    fn key_falls_back_to_the_local_root() {
        assert_eq!(project_key(None, Path::new("/home/u/x")), "local:/home/u/x");
        assert_eq!(
            project_key(Some("/srv/git/x.git"), Path::new("/home/u/x")),
            "local:/home/u/x"
        );
        assert_eq!(display_name(KEY), "acme-platform");
        assert_eq!(display_name("local:/home/u/scratch"), "scratch");
    }

    fn git(dir: &Path, args: &[&str]) {
        let ok = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .unwrap()
            .status
            .success();
        assert!(ok, "git {args:?}");
    }

    #[test]
    fn worktrees_of_one_clone_share_key_and_common_dir() {
        let base = std::env::temp_dir().join(format!("katniss-repo-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let main = base.join("main");
        std::fs::create_dir_all(&main).unwrap();
        git(&main, &["init", "-q", "-b", "main"]);
        git(
            &main,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "commit",
                "-q",
                "--allow-empty",
                "-m",
                "x",
            ],
        );
        git(
            &main,
            &["remote", "add", "origin", "git@github.com:Owner/Thing.git"],
        );
        git(&main, &["worktree", "add", "-q", "../wt", "-b", "feature"]);
        std::fs::create_dir_all(main.join("sub/dir")).unwrap();

        let a = resolve_repo(&main.join("sub/dir")).unwrap();
        let b = resolve_repo(&base.join("wt")).unwrap();
        assert_eq!(a.key, "github.com/owner/thing");
        assert_eq!(a.key, b.key);
        assert_eq!(a.common_dir, b.common_dir);
        assert_ne!(a.root, b.root);
        assert!(resolve_repo(&base).is_none(), "outside any repo");
        std::fs::remove_dir_all(&base).unwrap();
    }
}
