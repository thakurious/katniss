//! Named secrets of the social connectors (A15): the LinkedIn app's client id and secret and the access token, kept
//! in the keyring as `service katniss key <name>` (the same entries `docs/SOCIAL-SETUP.md` and the A15.0 spike use),
//! or as 0600 files on a machine without a keyring (`social.secrets = "file"`, also what tests use). A value is read
//! when it is needed and never printed or logged.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub const LI_CLIENT_ID: &str = "social-linkedin-client-id";
pub const LI_CLIENT_SECRET: &str = "social-linkedin-client-secret";
pub const LI_TOKEN: &str = "social-linkedin-token";

pub trait Secrets: Send + Sync {
    fn get(&self, key: &str) -> Option<String>;
    fn put(&self, key: &str, label: &str, value: &str) -> Result<(), String>;
    fn clear(&self, key: &str);
}

/// The keyring through `secret-tool` (libsecret).
pub struct Keyring;

fn lookup(service: &str, key: &str) -> Option<String> {
    let o = Command::new("secret-tool")
        .args(["lookup", "service", service, "key", key])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    let t = String::from_utf8_lossy(&o.stdout).trim().to_string();
    (o.status.success() && !t.is_empty()).then_some(t)
}

impl Secrets for Keyring {
    fn get(&self, key: &str) -> Option<String> {
        if let Some(v) = lookup("katniss", key) {
            return Some(v);
        }
        // Stored before D47 under Almanac's name: copied to the new name once, the old entry left as it is.
        let v = lookup("almanac", key)?;
        let _ = self.put(key, &format!("Katniss {key}"), &v);
        Some(v)
    }

    fn put(&self, key: &str, label: &str, value: &str) -> Result<(), String> {
        let mut c = Command::new("secret-tool")
            .args(["store", "--label", label, "service", "katniss", "key", key])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("secret-tool: {e}"))?;
        c.stdin
            .take()
            .ok_or("secret-tool has no stdin")?
            .write_all(value.as_bytes())
            .map_err(|e| e.to_string())?;
        let out = c.wait_with_output().map_err(|e| e.to_string())?;
        if out.status.success() {
            Ok(())
        } else {
            Err(format!(
                "secret-tool: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ))
        }
    }

    fn clear(&self, key: &str) {
        let _ = Command::new("secret-tool")
            .args(["clear", "service", "katniss", "key", key])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

/// One 0600 file per secret in a 0700 folder.
pub struct Files(pub PathBuf);

impl Files {
    fn path(&self, key: &str) -> PathBuf {
        let safe: String = key
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        self.0.join(safe)
    }
}

impl Secrets for Files {
    fn get(&self, key: &str) -> Option<String> {
        std::fs::read_to_string(self.path(key))
            .ok()
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty())
    }

    fn put(&self, key: &str, _label: &str, value: &str) -> Result<(), String> {
        use std::os::unix::fs::OpenOptionsExt;
        katniss_core::paths::ensure_private_dir(&self.0).map_err(|e| e.to_string())?;
        let path = self.path(key);
        let tmp = path.with_extension("tmp");
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)
            .map_err(|e| format!("{}: {e}", tmp.display()))?;
        f.write_all(value.as_bytes()).map_err(|e| e.to_string())?;
        f.sync_all().map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &path).map_err(|e| e.to_string())
    }

    fn clear(&self, key: &str) {
        let _ = std::fs::remove_file(self.path(key));
    }
}

/// The store `social.secrets` names: `keyring`, or `file` under `<config_dir>/secrets/`.
pub fn from_config(kind: &str, config_dir: &Path) -> Box<dyn Secrets> {
    if kind == "file" {
        Box::new(Files(config_dir.join("secrets")))
    } else {
        Box::new(Keyring)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_private_atomic_and_cleared() {
        let dir = std::env::temp_dir().join(format!("katniss-secrets-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let s = Files(dir.clone());
        assert_eq!(s.get(LI_TOKEN), None);
        s.put(LI_TOKEN, "x", "{\"access_token\":\"t\"}\n").unwrap();
        assert_eq!(s.get(LI_TOKEN).as_deref(), Some("{\"access_token\":\"t\"}"));
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(dir.join(LI_TOKEN))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
        let dmode = std::fs::metadata(&dir).unwrap().permissions().mode();
        assert_eq!(dmode & 0o777, 0o700);
        s.clear(LI_TOKEN);
        assert_eq!(s.get(LI_TOKEN), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
