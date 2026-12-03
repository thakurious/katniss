use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha1::{Digest, Sha1};
use thiserror::Error;
use zeroize::Zeroizing;

const MAGIC: &[u8] = b"KKEEP1";
const AAD: &[u8] = b"katniss-keep v1";

#[derive(Debug, Error)]
pub enum Error {
    #[error("{0}")]
    Io(String),
    #[error("{0}")]
    Key(String),
    #[error("{0}")]
    Crypto(String),
    #[error("{0}")]
    Invalid(String),
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e.to_string())
    }
}

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub struct Entry {
    pub id: String,
    /// The site as a person says it: its host without `www.` ("github.com").
    pub site: String,
    pub url: String,
    pub username: String,
    pub password: String,
    pub note: String,
    /// Where it came from ("chrome:Profile 1", "added by hand").
    pub source: String,
    pub created: i64,
    pub updated: i64,
}

// A value must never reach a log through `{:?}`.
impl std::fmt::Debug for Entry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Entry")
            .field("id", &self.id)
            .field("site", &self.site)
            .field("username", &self.username)
            .field("password", &"[hidden]")
            .finish()
    }
}

impl Entry {
    /// What anything that reaches a model may see: which login this is, never its value or its note.
    pub fn public(&self) -> Value {
        json!({"id": self.id, "site": self.site, "username": self.username})
    }
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct Vault {
    pub entries: Vec<Entry>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Added,
    Updated,
    Same,
}

/// "https://www.GitHub.com:443/login" → "github.com".
pub fn host_of(url: &str) -> String {
    let u = url.trim();
    let u = u.split("://").nth(1).unwrap_or(u);
    let u = u.split(['/', '?', '#']).next().unwrap_or(u);
    let u = u.rsplit('@').next().unwrap_or(u);
    let u = u.split(':').next().unwrap_or(u);
    u.to_lowercase().trim_start_matches("www.").to_string()
}

fn short_id(site: &str, username: &str) -> String {
    let h = Sha1::digest(format!("{site}\n{}", username.to_lowercase()).as_bytes());
    h[..5].iter().map(|b| format!("{b:02x}")).collect()
}

/// Words that mean "the password" and are not part of any site's name.
const FILLER: &[&str] = &[
    "password",
    "passwords",
    "login",
    "logins",
    "credentials",
    "credential",
    "for",
    "my",
    "the",
    "account",
    "of",
    "on",
    "to",
    "a",
    "an",
    "login's",
    "at",
    "from",
    "with",
    "and",
    "is",
    "what",
    "sign",
    "in",
];

fn words(s: &str) -> Vec<String> {
    s.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(String::from)
        .collect()
}

impl Vault {
    /// Adds a login, or updates the one for the same site and user; the same login again changes nothing.
    pub fn upsert(
        &mut self,
        url: &str,
        username: &str,
        password: &str,
        note: &str,
        source: &str,
        now: i64,
    ) -> Outcome {
        let site = host_of(url);
        let id = short_id(&site, username);
        if let Some(e) = self.entries.iter_mut().find(|e| e.id == id) {
            if e.password == password && (note.is_empty() || e.note == note) {
                return Outcome::Same;
            }
            e.password = password.to_string();
            if !note.is_empty() {
                e.note = note.to_string();
            }
            e.updated = now;
            return Outcome::Updated;
        }
        self.entries.push(Entry {
            id,
            site,
            url: url.to_string(),
            username: username.to_string(),
            password: password.to_string(),
            note: note.to_string(),
            source: source.to_string(),
            created: now,
            updated: now,
        });
        Outcome::Added
    }

    pub fn remove(&mut self, id: &str) -> bool {
        let before = self.entries.len();
        self.entries.retain(|e| e.id != id);
        self.entries.len() != before
    }

    pub fn get(&self, id: &str) -> Option<&Entry> {
        self.entries.iter().find(|e| e.id == id)
    }

    /// Logins by the words of a site or a user ("github", "my jira login", "alice at github"): every word must be in the
    /// site, the url or the username; the best match first (an exact site, then a site that starts with it).
    pub fn find(&self, query: &str, limit: usize) -> Vec<&Entry> {
        let want: Vec<String> = words(query)
            .into_iter()
            .filter(|w| !FILLER.contains(&w.as_str()))
            .collect();
        if want.is_empty() {
            return Vec::new();
        }
        let mut scored: Vec<(u32, &Entry)> = self
            .entries
            .iter()
            .filter_map(|e| {
                let site = words(&e.site);
                let hay = format!("{} {} {}", e.site, e.url, e.username).to_lowercase();
                let mut score = 0u32;
                for w in &want {
                    if site.iter().any(|s| s == w) {
                        score += 5;
                    } else if e.site.starts_with(w.as_str()) {
                        score += 4;
                    } else if hay.contains(w.as_str()) {
                        score += 1;
                    } else {
                        return None;
                    }
                }
                Some((score, e))
            })
            .collect();
        // The plainer site first ("github.com" before "gist.github.com"), then the newest.
        scored.sort_by(|a, b| {
            b.0.cmp(&a.0)
                .then(a.1.site.len().cmp(&b.1.site.len()))
                .then(b.1.updated.cmp(&a.1.updated))
                .then(a.1.id.cmp(&b.1.id))
        });
        scored.into_iter().take(limit).map(|(_, e)| e).collect()
    }
}

/// Where the key lives. The real one is the keyring; tests use a file.
pub trait KeyStore: Send + Sync {
    fn get(&self) -> Result<Option<Zeroizing<[u8; 32]>>>;
    fn put(&self, key: &[u8; 32]) -> Result<()>;
}

fn unhex(s: &str) -> Option<[u8; 32]> {
    let s = s.trim();
    if s.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// `secret-tool` (libsecret): `service katniss key keep-master`.
pub struct Keyring;

impl KeyStore for Keyring {
    fn get(&self) -> Result<Option<Zeroizing<[u8; 32]>>> {
        let o = Command::new("secret-tool")
            .args(["lookup", "service", "katniss", "key", "keep-master"])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .map_err(|e| Error::Key(format!("the keyring isn't reachable: {e}")))?;
        let text = Zeroizing::new(String::from_utf8_lossy(&o.stdout).to_string());
        if !o.status.success() || text.trim().is_empty() {
            return Ok(None);
        }
        unhex(&text)
            .map(|k| Some(Zeroizing::new(k)))
            .ok_or_else(|| Error::Key("the keeper's key in the keyring isn't valid".into()))
    }

    fn put(&self, key: &[u8; 32]) -> Result<()> {
        let mut c = Command::new("secret-tool")
            .args([
                "store",
                "--label",
                "Katniss keeper key",
                "service",
                "katniss",
                "key",
                "keep-master",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| Error::Key(format!("the keyring isn't reachable: {e}")))?;
        let line = Zeroizing::new(hex(key));
        c.stdin
            .take()
            .ok_or_else(|| Error::Key("no stdin".into()))?
            .write_all(line.as_bytes())?;
        let o = c.wait_with_output()?;
        if o.status.success() {
            Ok(())
        } else {
            Err(Error::Key("the keyring refused the keeper's key".into()))
        }
    }
}

/// The key in a 0600 file: for a machine with no keyring, and for tests.
pub struct FileKey(pub PathBuf);

impl KeyStore for FileKey {
    fn get(&self) -> Result<Option<Zeroizing<[u8; 32]>>> {
        match std::fs::read_to_string(&self.0) {
            Ok(t) => unhex(&t)
                .map(|k| Some(Zeroizing::new(k)))
                .ok_or_else(|| Error::Key("the key file isn't valid".into())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    fn put(&self, key: &[u8; 32]) -> Result<()> {
        write_private(&self.0, hex(key).as_bytes())
    }
}

fn random<const N: usize>() -> Result<[u8; N]> {
    use std::io::Read;
    let mut b = [0u8; N];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut b)?;
    Ok(b)
}

/// Writes a file readable by its owner only, through a temporary beside it, so a crash leaves the old one or the new one.
pub fn write_private(path: &Path, bytes: &[u8]) -> Result<()> {
    let tmp = path.with_extension("tmp");
    {
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

pub struct Keep {
    path: PathBuf,
    keys: Box<dyn KeyStore>,
}

impl Keep {
    pub fn new(path: PathBuf, keys: Box<dyn KeyStore>) -> Self {
        Self { path, keys }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn exists(&self) -> bool {
        self.path.is_file()
    }

    /// The whole vault, decrypted; an empty one when nothing has been kept yet.
    pub fn load(&self) -> Result<Vault> {
        let bytes = match std::fs::read(&self.path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vault::default()),
            Err(e) => return Err(e.into()),
        };
        let key = self.keys.get()?.ok_or_else(|| {
            Error::Key("the keeper's key isn't in the keyring, so I can't open what I kept".into())
        })?;
        if bytes.len() < MAGIC.len() + 24 + 16 || &bytes[..MAGIC.len()] != MAGIC {
            return Err(Error::Crypto("the keeper's file isn't one I wrote".into()));
        }
        let (nonce, ct) = bytes[MAGIC.len()..].split_at(24);
        let cipher = XChaCha20Poly1305::new(key.as_ref().into());
        let plain = Zeroizing::new(
            cipher
                .decrypt(XNonce::from_slice(nonce), Payload { msg: ct, aad: AAD })
                .map_err(|_| {
                    Error::Crypto(
                        "the keeper's file doesn't open with this key (changed or damaged)".into(),
                    )
                })?,
        );
        serde_json::from_slice(&plain)
            .map_err(|_| Error::Crypto("the keeper's file is damaged inside".into()))
    }

    pub fn save(&self, vault: &Vault) -> Result<()> {
        let key = match self.keys.get()? {
            Some(k) => k,
            None => {
                // A new key only when there is nothing it could orphan.
                if self.exists() {
                    return Err(Error::Key(
                        "the keeper's key is gone from the keyring; I won't overwrite what I kept"
                            .into(),
                    ));
                }
                let k = random::<32>()?;
                self.keys.put(&k)?;
                Zeroizing::new(k)
            }
        };
        let nonce = random::<24>()?;
        let plain =
            Zeroizing::new(serde_json::to_vec(vault).map_err(|e| Error::Crypto(e.to_string()))?);
        let ct = XChaCha20Poly1305::new(key.as_ref().into())
            .encrypt(
                XNonce::from_slice(&nonce),
                Payload {
                    msg: &plain,
                    aad: AAD,
                },
            )
            .map_err(|_| Error::Crypto("couldn't encrypt".into()))?;
        let mut out = Vec::with_capacity(MAGIC.len() + 24 + ct.len());
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&ct);
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        if self.path.is_file() {
            let _ = std::fs::copy(&self.path, self.path.with_extension("prev"));
        }
        write_private(&self.path, &out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keep(name: &str) -> (Keep, PathBuf) {
        let dir = std::env::temp_dir().join(format!("katniss-keep-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        (
            Keep::new(dir.join("keep.vault"), Box::new(FileKey(dir.join("key")))),
            dir,
        )
    }

    #[test]
    fn what_is_kept_comes_back_and_the_file_is_private_and_never_holds_a_value_in_the_clear() {
        let (k, dir) = keep("roundtrip");
        assert!(
            k.load().unwrap().entries.is_empty(),
            "nothing kept yet is an empty vault, not an error"
        );
        let mut v = Vault::default();
        v.upsert(
            "https://www.github.com/login",
            "alice",
            "correct horse battery",
            "",
            "test",
            10,
        );
        k.save(&v).unwrap();
        let raw = std::fs::read(k.path()).unwrap();
        assert!(
            !String::from_utf8_lossy(&raw).contains("correct horse"),
            "encrypted at rest"
        );
        assert!(
            !String::from_utf8_lossy(&raw).contains("github"),
            "even the site names"
        );
        assert_eq!(
            std::fs::metadata(k.path()).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(
            std::fs::metadata(dir.join("key"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
        let back = k.load().unwrap();
        assert_eq!(back.entries[0].password, "correct horse battery");
        assert_eq!(back.entries[0].site, "github.com");
        // A second save keeps the first as `.prev`, and the nonce differs each time.
        k.save(&back).unwrap();
        assert!(k.path().with_extension("prev").is_file());
        assert_ne!(raw, std::fs::read(k.path()).unwrap());
        // `{:?}` of an entry never shows a value.
        assert!(!format!("{:?}", back.entries[0]).contains("correct horse"));
        assert!(!back.entries[0]
            .public()
            .to_string()
            .contains("correct horse"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_wrong_key_a_damaged_file_and_a_lost_key_are_refused_without_overwriting() {
        let (k, dir) = keep("refuse");
        let mut v = Vault::default();
        v.upsert("example.com", "bob", "pw-1", "", "test", 1);
        k.save(&v).unwrap();
        // Damaged: one flipped byte.
        let mut raw = std::fs::read(k.path()).unwrap();
        let n = raw.len();
        raw[n - 3] ^= 0xff;
        std::fs::write(k.path(), &raw).unwrap();
        assert!(k.load().is_err());
        raw[n - 3] ^= 0xff;
        std::fs::write(k.path(), &raw).unwrap();
        assert!(k.load().is_ok());
        // Lost key: the file is kept, never replaced by a vault under a new key.
        std::fs::remove_file(dir.join("key")).unwrap();
        assert!(k.load().is_err());
        assert!(k.save(&Vault::default()).is_err());
        assert_eq!(std::fs::read(k.path()).unwrap(), raw, "untouched");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_same_login_twice_is_one_and_a_changed_password_updates_it() {
        let mut v = Vault::default();
        assert_eq!(
            v.upsert("https://github.com/a", "Alice", "p1", "", "x", 1),
            Outcome::Added
        );
        assert_eq!(
            v.upsert("https://www.github.com/b", "alice", "p1", "", "x", 2),
            Outcome::Same
        );
        assert_eq!(
            v.upsert("https://github.com", "alice", "p2", "", "x", 3),
            Outcome::Updated
        );
        assert_eq!(v.entries.len(), 1);
        assert_eq!(v.entries[0].password, "p2");
        assert_eq!(v.entries[0].created, 1);
        assert_eq!(v.entries[0].updated, 3);
    }

    #[test]
    fn logins_are_found_by_the_words_a_person_says_and_the_filler_is_ignored() {
        let mut v = Vault::default();
        v.upsert("https://github.com", "alice", "a", "", "x", 1);
        v.upsert("https://gist.github.com", "alice", "b", "", "x", 1);
        v.upsert("https://netflix.com", "alice@home", "c", "", "x", 1);
        v.upsert("https://acme.atlassian.net", "alex", "d", "", "x", 1);
        let sites = |q: &str| {
            v.find(q, 5)
                .iter()
                .map(|e| e.site.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(sites("my github password")[0], "github.com");
        assert_eq!(sites("github").len(), 2);
        assert_eq!(sites("netflix login"), vec!["netflix.com"]);
        assert_eq!(sites("alice at netflix"), vec!["netflix.com"]);
        assert_eq!(
            sites("jira atlassian"),
            Vec::<String>::new(),
            "every word must be somewhere"
        );
        assert_eq!(sites("atlassian"), vec!["acme.atlassian.net"]);
        assert!(
            sites("the password").is_empty(),
            "filler alone finds nothing"
        );
        assert_eq!(
            host_of("HTTPS://user:pw@WWW.Example.com:8443/x?y#z"),
            "example.com"
        );
    }
}
