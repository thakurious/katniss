//! Web Push to the phone (PLAN A33.7): the message encryption of RFC 8291 (the `aes128gcm` content coding of RFC 8188),
//! VAPID (RFC 8292: an ES256 JWT that says who is pushing) and the delivery to the push service the phone's own subscription
//! names (RFC 8030; Apple's `web.push.apple.com` for an iPhone). All of it is `ring`, already in the lockfile; the one POST
//! goes through `katniss_connect::http` (no redirect is followed and the address is never part of an error).
//!
//! A subscription is the phone's secret (its endpoint is a capability to push to it, and its auth secret is a key): it is
//! stored in `phone_devices.push`, and it is never logged, traced or shown. What is pushed is a redacted line of at most
//! 90 characters and an id (`notify.rs` decides what and when); Apple's service sees only ciphertext, its size and timing.
//!
//! The VAPID key pair is made once, kept `0600` in the data directory (outside the folder the gateway serves) and never
//! printed; only its public half goes out, in `GET /v1/hello`, so the phone can subscribe to *this* server.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use base64::Engine;
use ring::rand::{SecureRandom, SystemRandom};
use ring::signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_FIXED_SIGNING};
use ring::{aead, agreement, hkdf};
use serde_json::{json, Value};

/// The record size the sender announces (RFC 8188 §2.1): one record, so a message is at most this much (Apple's limit is 4096).
pub const RECORD_SIZE: u32 = 4096;
/// Messages are padded to a multiple of this (RFC 8291 §4: the length of a message is visible to the push service).
pub const PAD_TO: usize = 256;
const AS_PUBLIC_LEN: usize = 65;
const AUTH_LEN: usize = 16;

// ---- the message encryption (RFC 8291) -----------------------------------------------------------------------------------

struct Len(usize);
impl hkdf::KeyType for Len {
    fn len(&self) -> usize {
        self.0
    }
}

fn hkdf(salt: &[u8], ikm: &[u8], info: &[u8], len: usize) -> Vec<u8> {
    let prk = hkdf::Salt::new(hkdf::HKDF_SHA256, salt).extract(ikm);
    let info = [info];
    let okm = prk
        .expand(&info, Len(len))
        .expect("HKDF-SHA256 gives up to 8160 bytes");
    let mut out = vec![0u8; len];
    okm.fill(&mut out).expect("the length was asked for");
    out
}

/// The content encryption key and nonce of §3.3 and §3.4, from the ECDH secret, the phone's authentication secret and both
/// public keys (uncompressed points) and the message's salt.
pub fn derive_keys(
    ecdh_secret: &[u8],
    auth_secret: &[u8],
    ua_public: &[u8],
    as_public: &[u8],
    salt: &[u8],
) -> ([u8; 16], [u8; 12]) {
    // key_info = "WebPush: info" || 0x00 || ua_public || as_public
    let mut key_info = b"WebPush: info\0".to_vec();
    key_info.extend_from_slice(ua_public);
    key_info.extend_from_slice(as_public);
    let ikm = hkdf(auth_secret, ecdh_secret, &key_info, 32);
    let cek = hkdf(salt, &ikm, b"Content-Encoding: aes128gcm\0", 16);
    let nonce = hkdf(salt, &ikm, b"Content-Encoding: nonce\0", 12);
    let mut c = [0u8; 16];
    c.copy_from_slice(&cek);
    let mut n = [0u8; 12];
    n.copy_from_slice(&nonce);
    (c, n)
}

/// The whole body of a push: RFC 8188's header (salt, record size, the sender's public key as the key id) and the one
/// encrypted record. `pad_to`: the data and its delimiter are padded with zeros to a multiple of it (0: no padding, which is
/// what RFC 8291 §5's example does).
pub fn seal_message(
    ecdh_secret: &[u8],
    auth_secret: &[u8],
    ua_public: &[u8],
    as_public: &[u8],
    salt: &[u8; 16],
    plaintext: &[u8],
    pad_to: usize,
) -> Result<Vec<u8>, String> {
    let (cek, nonce) = derive_keys(ecdh_secret, auth_secret, ua_public, as_public, salt);
    let mut record = plaintext.to_vec();
    record.push(0x02); // the delimiter of the last record
    if pad_to > 0 {
        while !record.len().is_multiple_of(pad_to) {
            record.push(0);
        }
    }
    if record.len() + 16 > RECORD_SIZE as usize {
        return Err("That message is too long to push.".into());
    }
    let key = aead::LessSafeKey::new(
        aead::UnboundKey::new(&aead::AES_128_GCM, &cek).map_err(|_| "no key")?,
    );
    key.seal_in_place_append_tag(
        aead::Nonce::assume_unique_for_key(nonce),
        aead::Aad::empty(),
        &mut record,
    )
    .map_err(|_| "couldn't encrypt")?;
    let mut out = Vec::with_capacity(21 + as_public.len() + record.len());
    out.extend_from_slice(salt);
    out.extend_from_slice(&RECORD_SIZE.to_be_bytes());
    out.push(u8::try_from(as_public.len()).map_err(|_| "key too long")?);
    out.extend_from_slice(as_public);
    out.extend_from_slice(&record);
    Ok(out)
}

/// Encrypts `plaintext` for a subscription with a fresh sender key and salt.
pub fn encrypt(sub: &Subscription, plaintext: &[u8]) -> Result<Vec<u8>, String> {
    let rng = SystemRandom::new();
    let sender = agreement::EphemeralPrivateKey::generate(&agreement::ECDH_P256, &rng)
        .map_err(|_| "no random source")?;
    let as_public = sender
        .compute_public_key()
        .map_err(|_| "no public key")?
        .as_ref()
        .to_vec();
    let mut salt = [0u8; 16];
    rng.fill(&mut salt).map_err(|_| "no random source")?;
    let peer = agreement::UnparsedPublicKey::new(&agreement::ECDH_P256, &sub.p256dh);
    let secret = agreement::agree_ephemeral(sender, &peer, |s| s.to_vec())
        .map_err(|_| "That phone's push key isn't a valid P-256 point.")?;
    seal_message(
        &secret,
        &sub.auth,
        &sub.p256dh,
        &as_public,
        &salt,
        plaintext,
        PAD_TO,
    )
}

// ---- VAPID (RFC 8292) ------------------------------------------------------------------------------------------------

/// This server's identity for push services: an ES256 key pair, made once.
pub struct Vapid {
    pair: EcdsaKeyPair,
    public: Vec<u8>,
}

impl Vapid {
    fn from_pkcs8(der: &[u8]) -> Result<Self, String> {
        let rng = SystemRandom::new();
        let pair = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, der, &rng)
            .map_err(|_| "the VAPID key is damaged")?;
        let public = pair.public_key().as_ref().to_vec();
        Ok(Self { pair, public })
    }

    /// The key kept at `path` (`0600`), made first if there is none. The private half is never returned or printed.
    pub fn load_or_create(path: &Path) -> Result<Self, String> {
        if let Ok(der) = std::fs::read(path) {
            return Self::from_pkcs8(&der);
        }
        let rng = SystemRandom::new();
        let doc = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng)
            .map_err(|_| "no random source")?;
        if let Some(dir) = path.parent() {
            katniss_core::paths::ensure_private_dir(dir).map_err(|e| e.to_string())?;
        }
        use std::os::unix::fs::OpenOptionsExt;
        // `create_new`: two starts at once can't each keep a different key (the loser reads the winner's).
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)
        {
            Ok(mut f) => f.write_all(doc.as_ref()).map_err(|e| e.to_string())?,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                let der = std::fs::read(path).map_err(|e| e.to_string())?;
                return Self::from_pkcs8(&der);
            }
            Err(e) => return Err(e.to_string()),
        }
        Self::from_pkcs8(doc.as_ref())
    }

    /// `applicationServerKey`: the public key, uncompressed, base64url (what `GET /v1/hello` serves as `vapid`).
    pub fn public_b64(&self) -> String {
        B64.encode(&self.public)
    }

    /// The `Authorization` header for a push to `endpoint` (RFC 8292 §3): `vapid t=<JWT>, k=<public key>`. The JWT names the
    /// push service's origin, ends within 12 hours and carries the contact (`sub`).
    pub fn authorization(&self, endpoint: &str, subject: &str, now: i64) -> Result<String, String> {
        let aud = origin_of(endpoint).ok_or("that push address has no origin")?;
        let head = B64.encode(br#"{"typ":"JWT","alg":"ES256"}"#);
        let claims = B64.encode(
            json!({"aud": aud, "exp": now + 12 * 3600, "sub": subject})
                .to_string()
                .as_bytes(),
        );
        let signing = format!("{head}.{claims}");
        let sig = self
            .pair
            .sign(&SystemRandom::new(), signing.as_bytes())
            .map_err(|_| "couldn't sign")?;
        Ok(format!(
            "vapid t={signing}.{}, k={}",
            B64.encode(sig.as_ref()),
            self.public_b64()
        ))
    }
}

/// Where the VAPID key lives: in a folder of its own, not the one the gateway serves (`<data>/phone` holds the web app).
pub fn vapid_path(data_dir: &Path) -> PathBuf {
    data_dir.join("phone-push").join("vapid.pkcs8")
}

/// The key of this laptop, loaded once. `None` (with the reason logged once, never the key) when it can't be made.
pub fn vapid(data_dir: &Path) -> Option<&'static Vapid> {
    static KEY: OnceLock<Option<Vapid>> = OnceLock::new();
    KEY.get_or_init(|| match Vapid::load_or_create(&vapid_path(data_dir)) {
        Ok(v) => Some(v),
        Err(e) => {
            eprintln!("katnissd: no VAPID key for push: {e}");
            None
        }
    })
    .as_ref()
}

// ---- a subscription -------------------------------------------------------------------------------------------------------

/// Push services a subscription may name (the endpoint is the phone's word: the daemon posts only to these, or to
/// `phone.push_hosts`).
const SERVICES: &[&str] = &[
    "push.apple.com",
    "fcm.googleapis.com",
    "push.services.mozilla.com",
    "notify.windows.com",
];

#[derive(Clone, PartialEq, Eq)]
pub struct Subscription {
    pub endpoint: String,
    /// The phone's ECDH public key, an uncompressed P-256 point (65 bytes).
    pub p256dh: Vec<u8>,
    /// The phone's authentication secret (16 bytes).
    pub auth: Vec<u8>,
}

// No `Debug` and no `Display`: a subscription never reaches a log line by accident.

/// `https://host[:port]` of an address, or `http://…` as given.
fn origin_of(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    (!authority.is_empty()).then(|| format!("{scheme}://{authority}"))
}

/// The host of `https://host[:port]/path`, lower case; `None` for anything that could hide another (userinfo, a backslash,
/// whitespace, a control character, an empty host).
fn host_of(url: &str) -> Option<String> {
    let (_, rest) = url.split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    if authority.is_empty()
        || authority.contains(['@', '\\', ' '])
        || authority.chars().any(char::is_control)
    {
        return None;
    }
    let host = match authority.strip_prefix('[') {
        Some(v6) => v6.split(']').next()?,
        None => authority.split(':').next()?,
    };
    (!host.is_empty()).then(|| host.to_ascii_lowercase())
}

fn host_allowed(host: &str, extra: &[String]) -> bool {
    let matches = |p: &str| {
        let p = p.trim().trim_start_matches('.').to_ascii_lowercase();
        !p.is_empty() && (host == p || host.ends_with(&format!(".{p}")))
    };
    SERVICES.iter().any(|s| matches(s)) || extra.iter().any(|s| matches(s))
}

impl Subscription {
    /// From what the browser's `PushSubscription.toJSON()` gives (`{endpoint, keys: {p256dh, auth}}`) or the form this
    /// stores (`{endpoint, p256dh, auth}`). `extra` is `phone.push_hosts`. The words of an error say nothing of the content.
    pub fn parse(v: &Value, extra: &[String]) -> Result<Self, String> {
        let endpoint = v["endpoint"].as_str().unwrap_or("").trim().to_string();
        let key = |name: &str| {
            v["keys"][name]
                .as_str()
                .or_else(|| v[name].as_str())
                .and_then(|s| B64.decode(s.trim_end_matches('=')).ok())
        };
        let (Some(p256dh), Some(auth)) = (key("p256dh"), key("auth")) else {
            return Err("That sign-up for notifications is missing its keys.".into());
        };
        if endpoint.is_empty() || endpoint.len() > 1024 {
            return Err("That sign-up for notifications has no usable address.".into());
        }
        let secure = endpoint.starts_with("https://");
        let host = host_of(&endpoint).ok_or("That notification address isn't one I can use.")?;
        // Plain http only for a loopback host the person listed (the tests' fake service), never for a real one.
        let loopback = matches!(host.as_str(), "127.0.0.1" | "localhost" | "::1");
        if !(secure || (endpoint.starts_with("http://") && loopback)) || !host_allowed(&host, extra)
        {
            return Err(
                "That notification address isn't a push service I send to (Apple's, Google's, Mozilla's or Microsoft's)."
                    .into(),
            );
        }
        if p256dh.len() != AS_PUBLIC_LEN || p256dh[0] != 0x04 || auth.len() != AUTH_LEN {
            return Err("That sign-up for notifications has keys of the wrong shape.".into());
        }
        Ok(Self {
            endpoint,
            p256dh,
            auth,
        })
    }

    /// What is kept in `phone_devices.push`.
    pub fn stored(&self) -> Value {
        json!({"endpoint": self.endpoint, "p256dh": B64.encode(&self.p256dh), "auth": B64.encode(&self.auth)})
    }

    /// A key for logs and the audit that says which service, nothing of the capability: `web.push.apple.com`.
    pub fn service(&self) -> String {
        host_of(&self.endpoint).unwrap_or_default()
    }
}

// ---- delivery (RFC 8030) -------------------------------------------------------------------------------------------------------

/// How a push ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// The push service took it (201/202/200).
    Sent,
    /// 404 or 410: the subscription is gone (the app was removed, or notifications were switched off in iOS): drop it.
    Gone,
    /// Any other answer, with its status (the cause is told in words, never the address).
    Refused(u16),
    /// The service couldn't be reached.
    Unreachable,
}

#[derive(Debug, Clone)]
pub struct Options {
    /// Seconds the service may hold it for a phone that is off (RFC 8030 `TTL`).
    pub ttl: u32,
    /// `high` for a question, `normal` otherwise (RFC 8030 §5.3).
    pub urgency: &'static str,
    /// Replaces an earlier message with the same topic (`[A-Za-z0-9_-]`, up to 32 characters; RFC 8030 §5.4).
    pub topic: Option<String>,
}

/// A topic the service accepts, made of an item's id.
pub fn topic_of(id: &str) -> Option<String> {
    let t: String = id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(32)
        .collect();
    (!t.is_empty()).then_some(t)
}

/// Encrypts `payload` for `sub` and posts it. Blocking: call it from a thread of its own (`spawn_blocking` or a plain
/// thread), never straight from an async task.
pub fn send(
    sub: &Subscription,
    payload: &[u8],
    opts: &Options,
    vapid: &Vapid,
    subject: &str,
    now: i64,
) -> Outcome {
    let Ok(body) = encrypt(sub, payload) else {
        return Outcome::Refused(0);
    };
    let Ok(auth) = vapid.authorization(&sub.endpoint, subject, now) else {
        return Outcome::Refused(0);
    };
    let mut headers = vec![
        ("Authorization", auth),
        ("Content-Encoding", "aes128gcm".to_string()),
        ("Content-Type", "application/octet-stream".to_string()),
        ("TTL", opts.ttl.to_string()),
        ("Urgency", opts.urgency.to_string()),
    ];
    if let Some(t) = &opts.topic {
        headers.push(("Topic", t.clone()));
    }
    match katniss_connect::http::post_bytes("the push service", &sub.endpoint, &headers, body, 15) {
        Ok((200..=202, _)) => Outcome::Sent,
        Ok((404 | 410, _)) => Outcome::Gone,
        Ok((status, _)) => Outcome::Refused(status),
        Err(_) => Outcome::Unreachable,
    }
}

// ---- the subscription of a device ------------------------------------------------------------------------------------------------

/// The subscription stored for a device, if it has one.
pub fn stored(conn: &rusqlite::Connection, device: &str) -> Option<Subscription> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT push FROM phone_devices WHERE id = ?1 AND revoked_at IS NULL",
            [device],
            |r| r.get(0),
        )
        .ok()?;
    let v: Value = serde_json::from_str(&raw?).ok()?;
    // What was stored was checked when it was stored; a changed `push_hosts` doesn't strand it.
    Subscription::parse(
        &v,
        &[host_of(v["endpoint"].as_str().unwrap_or("")).unwrap_or_default()],
    )
    .ok()
}

pub fn store(conn: &rusqlite::Connection, device: &str, sub: &Subscription) -> bool {
    conn.execute(
        "UPDATE phone_devices SET push = ?2 WHERE id = ?1 AND revoked_at IS NULL",
        rusqlite::params![device, sub.stored().to_string()],
    )
    .map(|n| n > 0)
    .unwrap_or(false)
}

pub fn clear(conn: &rusqlite::Connection, device: &str) -> bool {
    conn.execute(
        "UPDATE phone_devices SET push = NULL WHERE id = ?1 AND push IS NOT NULL",
        [device],
    )
    .map(|n| n > 0)
    .unwrap_or(false)
}

// ---- tests -----------------------------------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn b(s: &str) -> Vec<u8> {
        B64.decode(s.replace(char::is_whitespace, ""))
            .expect("base64url")
    }

    // RFC 8291 §5 and Appendix A.
    const UA_PUBLIC: &str =
        "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4";
    const AS_PUBLIC: &str =
        "BP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A8";
    const AUTH: &str = "BTBZMqHH6r4Tts7J_aSIgg";
    const SALT: &str = "DGv6ra1nlYgDCS1FRnbzlw";
    const ECDH_SECRET: &str = "kyrL1jIIOHEzg3sM2ZWRHDRB62YACZhhSlknJ672kSs";
    const MESSAGE: &str = "DGv6ra1nlYgDCS1FRnbzlwAAEABBBP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27ml\
                           mlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A_yl95bQpu6cVPT\
                           pK4Mqgkf1CXztLVBSt2Ks3oZwbuwXPXLWyouBWLVWGNWQexSgSxsj_Qulcy4a-fN";

    #[test]
    fn rfc_8291_section_5_reproduces_byte_for_byte() {
        let salt: [u8; 16] = b(SALT).try_into().unwrap();
        let body = seal_message(
            &b(ECDH_SECRET),
            &b(AUTH),
            &b(UA_PUBLIC),
            &b(AS_PUBLIC),
            &salt,
            b"When I grow up, I want to be a watermelon",
            0,
        )
        .unwrap();
        assert_eq!(body, b(MESSAGE));
        assert_eq!(B64.encode(&body), MESSAGE);
        // Appendix A's intermediate values, one by one.
        let (cek, nonce) = derive_keys(
            &b(ECDH_SECRET),
            &b(AUTH),
            &b(UA_PUBLIC),
            &b(AS_PUBLIC),
            &salt,
        );
        assert_eq!(B64.encode(cek), "oIhVW04MRdy2XN9CiKLxTg");
        assert_eq!(B64.encode(nonce), "4h_95klXJ5E_qnoN");
        assert_eq!(body.len(), 86 + 42 + 16); // the header, the data and its delimiter, the tag
    }

    /// What the phone does: ECDH with its own private key, the same derivation, then AES-GCM open.
    fn open(
        body: &[u8],
        ua_private: agreement::EphemeralPrivateKey,
        ua_public: &[u8],
        auth: &[u8],
    ) -> Vec<u8> {
        let salt = &body[..16];
        assert_eq!(
            u32::from_be_bytes(body[16..20].try_into().unwrap()),
            RECORD_SIZE
        );
        assert_eq!(body[20] as usize, AS_PUBLIC_LEN);
        let as_public = &body[21..21 + AS_PUBLIC_LEN];
        let secret = agreement::agree_ephemeral(
            ua_private,
            &agreement::UnparsedPublicKey::new(&agreement::ECDH_P256, as_public),
            |s| s.to_vec(),
        )
        .unwrap();
        let (cek, nonce) = derive_keys(&secret, auth, ua_public, as_public, salt);
        let key = aead::LessSafeKey::new(aead::UnboundKey::new(&aead::AES_128_GCM, &cek).unwrap());
        let mut ct = body[21 + AS_PUBLIC_LEN..].to_vec();
        let plain = key
            .open_in_place(
                aead::Nonce::assume_unique_for_key(nonce),
                aead::Aad::empty(),
                &mut ct,
            )
            .unwrap();
        let end = plain.iter().rposition(|x| *x != 0).unwrap();
        assert_eq!(plain[end], 0x02, "the delimiter of the last record");
        plain[..end].to_vec()
    }

    fn phone_keys() -> (agreement::EphemeralPrivateKey, Vec<u8>, Vec<u8>) {
        let rng = SystemRandom::new();
        let sk = agreement::EphemeralPrivateKey::generate(&agreement::ECDH_P256, &rng).unwrap();
        let pk = sk.compute_public_key().unwrap().as_ref().to_vec();
        let mut auth = [0u8; 16];
        rng.fill(&mut auth).unwrap();
        (sk, pk, auth.to_vec())
    }

    #[test]
    fn a_real_ecdh_round_trip_opens_to_the_line_and_pads_to_a_fixed_size() {
        // ring can't import the RFC's private keys (its key agreement takes only keys it generated), so the ECDH step is
        // proved the other way round: a phone with a key of its own opens what `encrypt` made.
        let (sk, pk, auth) = phone_keys();
        let sub = Subscription {
            endpoint: "https://web.push.apple.com/x".into(),
            p256dh: pk.clone(),
            auth: auth.clone(),
        };
        let short = encrypt(&sub, br#"{"id":"q1","line":"Hi"}"#).unwrap();
        let long = encrypt(
            &sub,
            json!({"id": "q2", "line": "x".repeat(90)})
                .to_string()
                .as_bytes(),
        )
        .unwrap();
        assert_eq!(
            short.len(),
            long.len(),
            "padded to one size, so the length says nothing"
        );
        assert_eq!(open(&short, sk, &pk, &auth), br#"{"id":"q1","line":"Hi"}"#);
        // A second message uses a fresh key and salt.
        let again = encrypt(&sub, br#"{"id":"q1","line":"Hi"}"#).unwrap();
        assert_ne!(&short[..16], &again[..16]);
        assert_ne!(&short[21..86], &again[21..86]);
    }

    #[test]
    fn a_message_too_long_for_one_record_is_refused() {
        let salt = [0u8; 16];
        let r = seal_message(
            &[1; 32],
            &[2; 16],
            &[4; 65],
            &[4; 65],
            &salt,
            &vec![b'a'; 5000],
            PAD_TO,
        );
        assert!(r.is_err());
    }

    #[test]
    fn the_vapid_key_is_made_once_kept_private_and_signs_a_jwt_that_verifies() {
        let dir = std::env::temp_dir().join(format!("katniss-vapid-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = vapid_path(&dir);
        let a = Vapid::load_or_create(&path).unwrap();
        let b2 = Vapid::load_or_create(&path).unwrap();
        assert_eq!(
            a.public_b64(),
            b2.public_b64(),
            "the same key the second time"
        );
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(
            std::fs::metadata(path.parent().unwrap())
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
        // 65 bytes, uncompressed: what the browser's applicationServerKey takes.
        assert_eq!(B64.decode(a.public_b64()).unwrap().len(), 65);
        let auth = a
            .authorization(
                "https://web.push.apple.com/abc?x=1",
                "mailto:a@example.com",
                1_000,
            )
            .unwrap();
        let rest = auth.strip_prefix("vapid t=").unwrap();
        let (jwt, k) = rest.split_once(", k=").unwrap();
        assert_eq!(k, a.public_b64());
        let parts: Vec<&str> = jwt.split('.').collect();
        assert_eq!(parts.len(), 3);
        let claims: Value = serde_json::from_slice(&b(parts[1])).unwrap();
        assert_eq!(claims["aud"], "https://web.push.apple.com");
        assert_eq!(claims["exp"], 1_000 + 12 * 3600);
        assert_eq!(claims["sub"], "mailto:a@example.com");
        assert_eq!(
            serde_json::from_slice::<Value>(&b(parts[0])).unwrap(),
            json!({"typ":"JWT","alg":"ES256"})
        );
        let sig = b(parts[2]);
        assert_eq!(sig.len(), 64, "r || s, as RFC 7518 §3.4 wants it");
        ring::signature::UnparsedPublicKey::new(
            &ring::signature::ECDSA_P256_SHA256_FIXED,
            &a.public,
        )
        .verify(format!("{}.{}", parts[0], parts[1]).as_bytes(), &sig)
        .expect("the signature verifies against the public key the phone was given");
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn sub_json(endpoint: &str) -> Value {
        let (_, pk, auth) = phone_keys();
        json!({"endpoint": endpoint, "expirationTime": null, "keys": {"p256dh": B64.encode(pk), "auth": B64.encode(auth)}})
    }

    #[test]
    fn a_subscription_may_name_only_a_push_service() {
        let ok = |e: &str| Subscription::parse(&sub_json(e), &[]);
        assert!(ok("https://web.push.apple.com/abc").is_ok());
        assert!(ok("https://fcm.googleapis.com/fcm/send/x").is_ok());
        assert!(ok("https://updates.push.services.mozilla.com/wpush/v2/x").is_ok());
        assert!(ok("https://wns2-par02p.notify.windows.com/w/?token=x").is_ok());
        for bad in [
            "http://web.push.apple.com/abc",
            "https://evil.example.com/abc",
            "https://web.push.apple.com.evil.example/abc",
            "https://evilpush.apple.com@evil.example/abc",
            "https://web.push.apple.com@evil.example/abc",
            "https://web.push.apple.com\\@evil.example/abc",
            "https://127.0.0.1/abc",
            "https://169.254.169.254/latest",
            "http://127.0.0.1:9/abc",
            "ftp://web.push.apple.com/abc",
            "",
        ] {
            assert!(ok(bad).is_err(), "{bad}");
        }
        // The tests' fake service: loopback over http, only when the config lists it.
        let fake = Subscription::parse(&sub_json("http://127.0.0.1:9/abc"), &["127.0.0.1".into()]);
        assert!(fake.is_ok());
        assert!(
            Subscription::parse(&sub_json("http://example.org/abc"), &["example.org".into()])
                .is_err()
        );
        // The shape of the keys.
        let mut v = sub_json("https://web.push.apple.com/abc");
        v["keys"]["auth"] = json!(B64.encode([1u8; 8]));
        assert!(Subscription::parse(&v, &[]).is_err());
        let mut v = sub_json("https://web.push.apple.com/abc");
        v["keys"] = json!({});
        assert!(Subscription::parse(&v, &[]).is_err());
    }

    #[test]
    fn a_subscription_never_prints() {
        let s = Subscription::parse(
            &sub_json("https://web.push.apple.com/secret-capability"),
            &[],
        )
        .unwrap();
        assert_eq!(s.service(), "web.push.apple.com");
        // No Debug/Display exist; the stored form round-trips.
        let again = Subscription::parse(&s.stored(), &[]).unwrap();
        assert!(again == s);
    }

    #[test]
    fn a_topic_is_32_url_safe_characters() {
        assert_eq!(topic_of("q12").as_deref(), Some("q12"));
        assert_eq!(topic_of("a b/c?d").as_deref(), Some("abcd"));
        assert_eq!(topic_of(&"x".repeat(80)).unwrap().len(), 32);
        assert_eq!(topic_of("///"), None);
    }
}
