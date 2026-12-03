//! Where Katniss keeps things (PLAN §1.2). Every path is derived from the environment once, so tests
//! can point a whole instance at a temporary directory.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paths {
    pub home: PathBuf,
    /// `~/.config/katniss`
    pub config_dir: PathBuf,
    /// `~/.local/share/katniss`
    pub data_dir: PathBuf,
    /// `~/.cache/katniss`
    pub cache_dir: PathBuf,
    /// `$XDG_RUNTIME_DIR/katniss`
    pub runtime_dir: PathBuf,
}

impl Paths {
    /// Paths from the XDG variables, falling back to the usual defaults under `$HOME`.
    pub fn from_env() -> Self {
        let var = |k: &str| {
            std::env::var_os(k)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        };
        let home = var("HOME").unwrap_or_else(|| PathBuf::from("/"));
        let config = var("XDG_CONFIG_HOME").unwrap_or_else(|| home.join(".config"));
        let data = var("XDG_DATA_HOME").unwrap_or_else(|| home.join(".local/share"));
        let cache = var("XDG_CACHE_HOME").unwrap_or_else(|| home.join(".cache"));
        // Without a runtime dir (a bare ssh session) the socket goes under the cache, still 0700.
        let runtime = var("XDG_RUNTIME_DIR").unwrap_or_else(|| cache.clone());
        Self {
            config_dir: config.join("katniss"),
            data_dir: data.join("katniss"),
            cache_dir: cache.join("katniss"),
            runtime_dir: runtime.join("katniss"),
            home,
        }
    }

    /// Everything under one root, for tests.
    pub fn under(root: &Path) -> Self {
        Self {
            home: root.join("home"),
            config_dir: root.join("config"),
            data_dir: root.join("data"),
            cache_dir: root.join("cache"),
            runtime_dir: root.join("run"),
        }
    }

    pub fn config_file(&self) -> PathBuf {
        self.config_dir.join("config.toml")
    }

    pub fn db_file(&self) -> PathBuf {
        self.data_dir.join("katniss.sqlite")
    }

    /// The secrets keeper's encrypted file (D83). Never read by her hands (`is_secret`).
    pub fn keep_file(&self) -> PathBuf {
        self.data_dir.join("keep.vault")
    }

    pub fn socket(&self) -> PathBuf {
        self.runtime_dir.join("katnissd.sock")
    }

    /// Working directory for `claude -p` runs; the Claude Code collector ignores it (§1.7).
    pub fn llm_runs_dir(&self) -> PathBuf {
        self.data_dir.join("llm-runs")
    }

    /// Expands a leading `~` or `~/` to the home directory; other paths are returned as given.
    pub fn expand(&self, path: &str) -> PathBuf {
        if path == "~" {
            self.home.clone()
        } else if let Some(rest) = path.strip_prefix("~/") {
            self.home.join(rest)
        } else {
            PathBuf::from(path)
        }
    }
}

/// Creates `dir` and its parents with mode `0700` on the directories it creates (§1.10).
pub fn ensure_private_dir(dir: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tilde_expands_only_at_the_start() {
        let p = Paths::under(Path::new("/r"));
        assert_eq!(p.expand("~"), PathBuf::from("/r/home"));
        assert_eq!(p.expand("~/Projects"), PathBuf::from("/r/home/Projects"));
        assert_eq!(p.expand("/abs/~x"), PathBuf::from("/abs/~x"));
        assert_eq!(p.expand("~other/x"), PathBuf::from("~other/x"));
    }
}

/// `obsidian://open?vault=<name>&file=<note without .md>`, percent-encoded: the link that opens a vault note in Obsidian.
/// `vault_path` is the vault's folder (its last part is the vault's name), `note_rel` the note's path inside it.
pub fn obsidian_url(vault_path: &str, note_rel: &str) -> String {
    let vault = Path::new(vault_path.trim_end_matches('/'))
        .file_name()
        .map_or(String::new(), |n| n.to_string_lossy().into_owned());
    let file = note_rel.strip_suffix(".md").unwrap_or(note_rel);
    format!(
        "obsidian://open?vault={}&file={}",
        url_enc(&vault),
        url_enc(file)
    )
}

fn url_enc(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                o.push(b as char)
            }
            _ => o.push_str(&format!("%{b:02X}")),
        }
    }
    o
}

#[cfg(test)]
mod obsidian_tests {
    #[test]
    fn an_obsidian_link_names_the_vault_folder_and_encodes_the_note() {
        assert_eq!(
            super::obsidian_url(
                "/home/u/Documents/Obsidian Vault/",
                "Katniss/Meetings/a b.md"
            ),
            "obsidian://open?vault=Obsidian%20Vault&file=Katniss%2FMeetings%2Fa%20b"
        );
    }
}
