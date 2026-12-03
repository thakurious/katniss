//! The Chrome-family import (D83). On Linux the browser encrypts each saved password with AES-128-CBC; the key comes from
//! the password stored in the keyring as "<Browser> Safe Storage" (`v11`), or from the fixed word "peanuts" when there was
//! no keyring (`v10`): PBKDF2-HMAC-SHA1 with the salt "saltysalt", one round, 16 bytes; the IV is sixteen spaces. This reads
//! a copy of each profile's `Login Data` (the browser keeps the original open) and returns the logins; it never writes to
//! the browser's files, and nothing here prints a value.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use aes::Aes128;
use cbc::cipher::{block_padding::Pkcs7, BlockDecryptMut, KeyIvInit};
use zeroize::Zeroizing;

use crate::store::{Error, Outcome, Result, Vault};

type Decryptor = cbc::Decryptor<Aes128>;

/// (what the person calls it, its folder under `~/.config`, the keyring's `application` attribute)
pub const BROWSERS: &[(&str, &str, &str)] = &[
    ("chrome", "google-chrome", "chrome"),
    ("chromium", "chromium", "chromium"),
    ("brave", "BraveSoftware/Brave-Browser", "brave"),
];

pub struct Profile {
    /// "Default", "Profile 1", …
    pub name: String,
    pub login_data: PathBuf,
}

/// The profiles of a browser that have saved logins on disk.
pub fn profiles(config_root: &Path, browser: &str) -> Result<Vec<Profile>> {
    let (_, folder, _) = BROWSERS
        .iter()
        .find(|b| b.0 == browser)
        .ok_or_else(|| Error::Invalid(format!("{browser:?} isn't chrome, chromium or brave")))?;
    let dir = config_root.join(folder);
    let mut out: Vec<Profile> = std::fs::read_dir(&dir)
        .map_err(|e| Error::Io(format!("{}: {e}", dir.display())))?
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            let login_data = e.path().join("Login Data");
            ((name == "Default" || name.starts_with("Profile ")) && login_data.is_file())
                .then_some(Profile { name, login_data })
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

/// The keyring's "Safe Storage" password for a browser (`secret-tool lookup application chrome`), if there is one.
pub fn safe_storage_password(browser: &str) -> Option<Zeroizing<String>> {
    let (_, _, app) = BROWSERS.iter().find(|b| b.0 == browser)?;
    let o = Command::new("secret-tool")
        .args(["lookup", "application", app])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    let t = Zeroizing::new(String::from_utf8_lossy(&o.stdout).trim().to_string());
    (o.status.success() && !t.is_empty()).then_some(t)
}

pub fn derive_key(password: &str) -> Zeroizing<[u8; 16]> {
    let mut k = Zeroizing::new([0u8; 16]);
    pbkdf2::pbkdf2_hmac::<sha1::Sha1>(password.as_bytes(), b"saltysalt", 1, k.as_mut());
    k
}

/// A saved password: `v10`/`v11` and the CBC ciphertext. Anything else (an empty value, another scheme) is `None`.
pub fn decrypt(blob: &[u8], v11: Option<&[u8; 16]>, v10: &[u8; 16]) -> Option<String> {
    let (key, body) = match blob.get(..3)? {
        b"v11" => (v11?, &blob[3..]),
        b"v10" => (v10, &blob[3..]),
        _ => return None,
    };
    if body.is_empty() || body.len() % 16 != 0 {
        return None;
    }
    let plain = Decryptor::new(key.into(), &[b' '; 16].into())
        .decrypt_padded_vec_mut::<Pkcs7>(body)
        .ok()?;
    String::from_utf8(plain).ok()
}

pub struct Login {
    pub origin: String,
    pub username: String,
    pub password: Zeroizing<String>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Report {
    pub rows: usize,
    pub added: usize,
    pub updated: usize,
    pub same: usize,
    /// Rows with no username and password, never saved ("never for this site"), or a value that wouldn't decrypt.
    pub skipped: usize,
    pub undecryptable: usize,
}

/// Reads one profile's logins from a copy of its `Login Data`.
pub fn read_logins(
    db: &Path,
    v11: Option<&[u8; 16]>,
    v10: &[u8; 16],
) -> Result<(Vec<Login>, Report)> {
    let tmp = std::env::temp_dir().join(format!(
        "katniss-keep-import-{}-{}",
        std::process::id(),
        db.display().to_string().len()
    ));
    std::fs::copy(db, &tmp).map_err(|e| Error::Io(format!("{}: {e}", db.display())))?;
    let result = (|| {
        let conn =
            rusqlite::Connection::open_with_flags(&tmp, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
                .map_err(|e| Error::Io(e.to_string()))?;
        let mut stmt = conn
            .prepare("SELECT origin_url, username_value, password_value FROM logins")
            .map_err(|e| Error::Io(e.to_string()))?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Vec<u8>>(2)?,
                ))
            })
            .map_err(|e| Error::Io(e.to_string()))?;
        let mut report = Report::default();
        let mut out = Vec::new();
        for row in rows.flatten() {
            report.rows += 1;
            let (origin, username, blob) = row;
            if blob.is_empty() || username.is_empty() {
                report.skipped += 1;
                continue;
            }
            match decrypt(&blob, v11, v10) {
                Some(p) if !p.is_empty() => out.push(Login {
                    origin,
                    username,
                    password: Zeroizing::new(p),
                }),
                _ => report.undecryptable += 1,
            }
        }
        Ok((out, report))
    })();
    let _ = std::fs::remove_file(&tmp);
    result
}

/// Merges logins into the vault; the same login again changes nothing.
pub fn merge(vault: &mut Vault, logins: &[Login], source: &str, now: i64, report: &mut Report) {
    for l in logins {
        match vault.upsert(&l.origin, &l.username, &l.password, "", source, now) {
            Outcome::Added => report.added += 1,
            Outcome::Updated => report.updated += 1,
            Outcome::Same => report.same += 1,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cbc::cipher::BlockEncryptMut;

    fn encrypt(plain: &str, key: &[u8; 16], prefix: &[u8]) -> Vec<u8> {
        let mut out = prefix.to_vec();
        let ct = cbc::Encryptor::<Aes128>::new(key.into(), &[b' '; 16].into())
            .encrypt_padded_vec_mut::<Pkcs7>(plain.as_bytes());
        out.extend(ct);
        out
    }

    #[test]
    fn the_browsers_scheme_is_followed_for_both_key_sources() {
        let v10 = derive_key("peanuts");
        let v11 = derive_key("some keyring password");
        assert_eq!(
            decrypt(&encrypt("hunter2!", &v11, b"v11"), Some(&v11), &v10).as_deref(),
            Some("hunter2!")
        );
        assert_eq!(
            decrypt(&encrypt("older one", &v10, b"v10"), Some(&v11), &v10).as_deref(),
            Some("older one")
        );
        // No keyring password: a v11 value can't be read, and says so by returning nothing.
        assert!(decrypt(&encrypt("x", &v11, b"v11"), None, &v10).is_none());
        // A wrong key, a short blob and another scheme are nothing, never garbage.
        assert!(decrypt(&encrypt("x", &v11, b"v11"), Some(&v10), &v10).is_none());
        assert!(decrypt(b"v11", Some(&v11), &v10).is_none());
        assert!(decrypt(b"v20abcdefghijklmnop", Some(&v11), &v10).is_none());
        assert!(decrypt(b"", Some(&v11), &v10).is_none());
        // The known answer for the fixed key ("peanuts", "saltysalt", 1 round, SHA-1): Chrome's own v10 key.
        assert_eq!(
            derive_key("peanuts")
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>(),
            "fd621fe5a2b402539dfa147ca9272778"
        );
    }

    #[test]
    fn a_profiles_logins_are_read_from_a_copy_and_importing_twice_changes_nothing() {
        let dir = std::env::temp_dir().join(format!("katniss-keep-chrome-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("google-chrome/Profile 1")).unwrap();
        std::fs::create_dir_all(dir.join("google-chrome/Default")).unwrap();
        std::fs::create_dir_all(dir.join("google-chrome/System Profile")).unwrap();
        let v11 = derive_key("keyring pw");
        let v10 = derive_key("peanuts");
        let db = dir.join("google-chrome/Profile 1/Login Data");
        {
            let c = rusqlite::Connection::open(&db).unwrap();
            c.execute_batch("CREATE TABLE logins (origin_url TEXT, username_value TEXT, password_value BLOB, blacklisted_by_user INTEGER);").unwrap();
            let add = |url: &str, user: &str, blob: Vec<u8>| {
                c.execute(
                    "INSERT INTO logins VALUES (?1, ?2, ?3, 0)",
                    rusqlite::params![url, user, blob],
                )
                .unwrap();
            };
            add(
                "https://github.com/login",
                "alice",
                encrypt("gh-secret", &v11, b"v11"),
            );
            add(
                "https://www.netflix.com/",
                "alice@home",
                encrypt("nf-secret", &v10, b"v10"),
            );
            add("https://never.example/", "", Vec::new());
            add(
                "https://odd.example/",
                "bob",
                b"v20garbagegarbage!".to_vec(),
            );
        }
        std::fs::write(
            dir.join("google-chrome/Default/Login Data"),
            b"not a database",
        )
        .unwrap();
        let ps = profiles(&dir, "chrome").unwrap();
        assert_eq!(
            ps.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(),
            vec!["Default", "Profile 1"],
            "System Profile has no logins"
        );
        assert!(profiles(&dir, "firefox").is_err());
        let (logins, mut rep) = read_logins(&db, Some(&v11), &v10).unwrap();
        assert_eq!(
            (rep.rows, logins.len(), rep.skipped, rep.undecryptable),
            (4, 2, 1, 1)
        );
        assert!(
            read_logins(&ps[0].login_data, Some(&v11), &v10).is_err(),
            "a file that isn't a database is an error"
        );
        let mut vault = Vault::default();
        merge(&mut vault, &logins, "chrome:Profile 1", 100, &mut rep);
        assert_eq!((rep.added, rep.updated, rep.same), (2, 0, 0));
        // Again: the same result, nothing added, nothing changed (idempotence).
        let (again, _) = read_logins(&db, Some(&v11), &v10).unwrap();
        let mut rep2 = Report::default();
        merge(&mut vault, &again, "chrome:Profile 1", 200, &mut rep2);
        assert_eq!((rep2.added, rep2.updated, rep2.same), (0, 0, 2));
        assert_eq!(vault.entries.len(), 2);
        assert_eq!(vault.find("netflix", 3)[0].password, "nf-secret");
        assert_eq!(
            vault.find("netflix", 3)[0].updated,
            100,
            "untouched by the second import"
        );
        let _ = std::fs::remove_dir_all(dir);
    }
}
