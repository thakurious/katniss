//! Redaction (PLAN §1.6): runs on every text before it goes to an LLM, the vault or the index.
//!
//! The detectors follow Katniss's `katniss-panel-core/src/sensitive.rs` (cards, token prefixes, private keys,
//! JWTs, credential assignments), reworked to find spans instead of classifying a whole clipboard
//! entry, plus the session/code rules: `.env` lines, connection strings and `Authorization` headers.
//! Where a name tells us what a value is (`password = …`), only the value is replaced so the text
//! still reads.

use std::ops::Range;
use std::sync::LazyLock;

use regex::Regex;

pub const CARD: &str = "‹redacted:card›";
pub const SECRET: &str = "‹redacted:secret›";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Card,
    Secret,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Redacted {
    pub text: String,
    pub cards: usize,
    pub secrets: usize,
}

impl Redacted {
    pub fn changed(&self) -> bool {
        self.cards + self.secrets > 0
    }
}

static WATCHED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// A value the keeper delivered (D83): wherever it turns up in text bound for a model, a vault write or the index, it is
/// replaced, whatever it looks like. Only values of 6 characters or more (a shorter one would match ordinary words), the
/// newest 64, held in this process only.
pub fn watch(value: &str) {
    if value.chars().count() < 6 {
        return;
    }
    let mut w = WATCHED.lock().unwrap_or_else(|e| e.into_inner());
    w.retain(|v| v != value);
    w.push(value.to_string());
    if w.len() > 64 {
        w.remove(0);
    }
}

fn watched(text: &str, spans: &mut Vec<(Range<usize>, Kind)>) {
    let w = WATCHED.lock().unwrap_or_else(|e| e.into_inner());
    for v in w.iter() {
        for (at, m) in text.match_indices(v.as_str()) {
            spans.push((at..at + m.len(), Kind::Secret));
        }
    }
}

/// `text` with every card and secret replaced.
pub fn redact(text: &str) -> Redacted {
    let mut spans: Vec<(Range<usize>, Kind)> = Vec::new();
    watched(text, &mut spans);
    private_keys(text, &mut spans);
    prefixed_tokens(text, &mut spans);
    aws_keys(text, &mut spans);
    jwts(text, &mut spans);
    regex_values(text, &mut spans);
    assignments(text, &mut spans);
    cards(text, &mut spans);

    // Merge overlaps; a secret wins over a card when they overlap.
    spans.sort_by_key(|(r, _)| (r.start, std::cmp::Reverse(r.end)));
    let mut merged: Vec<(Range<usize>, Kind)> = Vec::new();
    for (r, k) in spans {
        if let Some((last, lk)) = merged.last_mut() {
            if r.start < last.end {
                last.end = last.end.max(r.end);
                if k == Kind::Secret {
                    *lk = Kind::Secret;
                }
                continue;
            }
        }
        merged.push((r, k));
    }
    let mut out = Redacted::default();
    let mut at = 0;
    for (r, k) in merged {
        out.text.push_str(&text[at..r.start]);
        match k {
            Kind::Card => {
                out.text.push_str(CARD);
                out.cards += 1;
            }
            Kind::Secret => {
                out.text.push_str(SECRET);
                out.secrets += 1;
            }
        }
        at = r.end;
    }
    out.text.push_str(&text[at..]);
    out
}

/// Files whose contents are never read, even when a session touched them; they're listed by name only.
pub fn is_secret_file(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
    name.starts_with(".env")
        || name.ends_with(".pem")
        || name.ends_with(".key")
        || name.starts_with("id_")
        || (name.starts_with("credentials") && name.ends_with(".json"))
        || name.starts_with("secrets.")
}

// ---- helpers

fn token_char(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c == b'-'
}

fn entropy(s: &str) -> f64 {
    let mut counts = [0u32; 256];
    for c in s.bytes() {
        counts[c as usize] += 1;
    }
    let n = s.len() as f64;
    counts
        .iter()
        .filter(|c| **c > 0)
        .map(|c| {
            let p = f64::from(*c) / n;
            -p * p.log2()
        })
        .sum()
}

/// Looks like a generated secret with no name to say so: long, high entropy, upper case, lower case
/// and digits all present (random base64/base62 almost always has all three; words, paths, version
/// strings and hex ids rarely do).
fn looks_random(v: &str) -> bool {
    let has = |f: fn(&u8) -> bool| v.as_bytes().iter().any(f);
    v.len() >= 16
        && has(u8::is_ascii_lowercase)
        && has(u8::is_ascii_uppercase)
        && has(u8::is_ascii_digit)
        && !v.starts_with('/')
        && !v.starts_with('~')
        && entropy(v) >= 3.5
}

/// A value that is code or a reference, not a literal: `parse_token(&x)`, `$TOKEN`, `${KEY}`, `&cfg.key`,
/// a path.
fn code_or_reference(v: &str) -> bool {
    static CALL: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^[&*]?[A-Za-z_][A-Za-z0-9_.:]*[(\[]").unwrap());
    v.starts_with(['$', '{', '/', '~']) || v.starts_with("./") || CALL.is_match(v)
}

// ---- secrets

fn private_keys(text: &str, out: &mut Vec<(Range<usize>, Kind)>) {
    let mut from = 0;
    while let Some(at) = text[from..].find("-----BEGIN") {
        let start = from + at;
        let header_end = text[start..].find('\n').map_or(text.len(), |i| start + i);
        if !text[start..header_end].contains("PRIVATE KEY") {
            from = start + 10;
            continue;
        }
        // To the matching END line, or the end of the text when it was cut off.
        let end = text[header_end..]
            .find("-----END")
            .map(|i| {
                let e = header_end + i;
                text[e + 8..]
                    .find("-----")
                    .map_or(text.len(), |j| e + 8 + j + 5)
            })
            .unwrap_or(text.len());
        out.push((start..end, Kind::Secret));
        from = end;
    }
}

const PREFIXES: &[(&str, usize)] = &[
    ("ghp_", 30),
    ("gho_", 30),
    ("ghu_", 30),
    ("ghs_", 30),
    ("ghr_", 30),
    ("github_pat_", 30),
    ("glpat-", 20),
    ("sk-ant-", 20),
    ("sk-proj-", 20),
    ("sk_live_", 16),
    ("rk_live_", 16),
    ("sk_test_", 16),
    ("xoxb-", 20),
    ("xoxp-", 20),
    ("xoxa-", 20),
    ("xoxr-", 20),
    ("xoxs-", 20),
    ("AIza", 35),
    ("npm_", 30),
    ("pypi-", 30),
    ("hf_", 30),
    ("dop_v1_", 40),
];

fn prefixed_tokens(text: &str, out: &mut Vec<(Range<usize>, Kind)>) {
    let b = text.as_bytes();
    let mut push = |prefix: &str, min: usize, ok: fn(u8) -> bool| {
        for (start, _) in text.match_indices(prefix) {
            if start > 0 && token_char(b[start - 1]) {
                continue;
            }
            let mut end = start + prefix.len();
            while end < b.len() && ok(b[end]) {
                end += 1;
            }
            if end - start - prefix.len() >= min {
                out.push((start..end, Kind::Secret));
            }
        }
    };
    for (prefix, min) in PREFIXES {
        push(prefix, *min, token_char);
    }
    // "sk-" followed by a long opaque run (OpenAI-style keys without a project prefix).
    push("sk-", 40, |c| c.is_ascii_alphanumeric() || c == b'_');
}

/// `AKIA` / `ASIA` + 16 upper-case letters or digits.
fn aws_keys(text: &str, out: &mut Vec<(Range<usize>, Kind)>) {
    let b = text.as_bytes();
    for (i, w) in b.windows(20).enumerate() {
        if (w.starts_with(b"AKIA") || w.starts_with(b"ASIA"))
            && (i == 0 || !b[i - 1].is_ascii_alphanumeric())
            && w[4..]
                .iter()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
            && b.get(i + 20).is_none_or(|c| !c.is_ascii_alphanumeric())
        {
            out.push((i..i + 20, Kind::Secret));
        }
    }
}

static JWT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\beyJ[A-Za-z0-9_-]{7,}\.eyJ[A-Za-z0-9_-]{7,}\.[A-Za-z0-9_-]{10,}").unwrap()
});

fn jwts(text: &str, out: &mut Vec<(Range<usize>, Kind)>) {
    out.extend(JWT.find_iter(text).map(|m| (m.range(), Kind::Secret)));
}

/// Connection-string passwords and `Authorization` header values: group 1 is replaced.
static VALUE_RULES: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    [
        // scheme://user:PASSWORD@host
        r"\b[a-zA-Z][a-zA-Z0-9+.-]*://[^\s:/@]+:([^\s@/]+)@",
        // Authorization: Bearer|Basic|Token VALUE (headers, curl -H, dict literals)
        r#"(?i)\bauthorization['"]?\s*[:=]\s*['"]?(?:bearer|basic|token)\s+([A-Za-z0-9._~+/=-]{8,})"#,
        // a bare bearer token of real length
        r"(?i)\bbearer\s+([A-Za-z0-9._~+/-]{20,}=*)",
    ]
    .iter()
    .map(|r| Regex::new(r).unwrap())
    .collect()
});

fn regex_values(text: &str, out: &mut Vec<(Range<usize>, Kind)>) {
    for re in VALUE_RULES.iter() {
        for c in re.captures_iter(text) {
            if let Some(m) = c.get(1) {
                out.push((m.range(), Kind::Secret));
            }
        }
    }
}

const CRED_NAMES: &[&str] = &[
    "password",
    "passwd",
    "pwd",
    "secret",
    "token",
    "api_key",
    "apikey",
    "api-key",
    "access_key",
    "private_key",
    "client_secret",
    "auth",
];

static ENV_LINE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*(?:export\s+)?[A-Z0-9_]{3,}=(\S{8,})\s*$").unwrap());

/// `password = …`, `API_KEY: …` (credential-ish name, then a random-looking value), and `.env`-style
/// `NAME=value` lines whose value looks random even without such a name.
fn assignments(text: &str, out: &mut Vec<(Range<usize>, Kind)>) {
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        let body = line.trim_end_matches(['\n', '\r']);
        let lower = body.to_ascii_lowercase();
        for sep in ['=', ':'] {
            let Some(at) = lower.find(sep) else { continue };
            let name = lower[..at].trim().trim_matches(|c| c == '"' || c == '\'');
            let name = name.rsplit([' ', '.', '$']).next().unwrap_or(name);
            if name.is_empty() || !CRED_NAMES.iter().any(|n| name.ends_with(n)) {
                continue;
            }
            if let Some(r) = value_span(body, at + 1) {
                // Katniss's rule: the name already says it's a credential, so length and entropy suffice.
                let v = &body[r.clone()];
                if v.len() >= 12 && entropy(v) >= 3.5 && !code_or_reference(v) {
                    out.push((offset + r.start..offset + r.end, Kind::Secret));
                }
            }
        }
        if let Some(c) = ENV_LINE.captures(body) {
            let m = c.get(1).expect("group");
            let v = m.as_str().trim_matches(|c| c == '"' || c == '\'');
            if looks_random(v) && !v.contains("://") {
                out.push((offset + m.start()..offset + m.end(), Kind::Secret));
            }
        }
        offset += line.len();
    }
}

/// The value after a separator: the quoted string, or else the first word.
fn value_span(line: &str, from: usize) -> Option<Range<usize>> {
    let rest = &line[from..];
    let start = from + (rest.len() - rest.trim_start().len());
    let b = line.as_bytes();
    let (start, end) = match b.get(start) {
        Some(&q) if q == b'"' || q == b'\'' => {
            let s = start + 1;
            let e = line[s..].find(q as char).map_or(line.len(), |i| s + i);
            (s, e)
        }
        _ => {
            let e = line[start..]
                .find(|c: char| c.is_whitespace() || c == ',' || c == ';')
                .map_or(line.len(), |i| start + i);
            (start, e)
        }
    };
    let v = &line[start..end];
    (!v.is_empty() && !v.contains(char::is_whitespace)).then_some(start..end)
}

// ---- cards

fn luhn(digits: &[u8]) -> bool {
    let mut sum = 0u32;
    for (i, d) in digits.iter().rev().enumerate() {
        let mut v = u32::from(*d);
        if i % 2 == 1 {
            v *= 2;
            if v > 9 {
                v -= 9;
            }
        }
        sum += v;
    }
    sum.is_multiple_of(10)
}

/// Visa 4, Mastercard 2/5, Amex/Diners/JCB 3, Discover/RuPay 6, RuPay 81/82 and 508.
fn plausible_issuer(digits: &[u8]) -> bool {
    match digits.first() {
        Some(2..=6) => true,
        Some(8) => matches!(digits.get(1), Some(1 | 2)),
        _ => false,
    }
}

/// Runs of digit groups separated by one space or dash. A card needs the usual grouping (4-4-4-4,
/// 4-6-5, …) or, when it is a whole line, 13–19 digits in one run, so long numeric ids inside prose
/// don't count (Katniss's rule, applied per line).
fn cards(text: &str, out: &mut Vec<(Range<usize>, Kind)>) {
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        let body = line.trim_end_matches(['\n', '\r']);
        let lead = body.len() - body.trim_start().len();
        let trimmed = body.trim();
        let b = trimmed.as_bytes();
        let mut i = 0;
        while i < b.len() {
            if !b[i].is_ascii_digit() || (i > 0 && b[i - 1].is_ascii_alphanumeric()) {
                i += 1;
                continue;
            }
            let start = i;
            let mut groups: Vec<usize> = Vec::new();
            let mut digits: Vec<u8> = Vec::new();
            let mut len = 0;
            loop {
                while i < b.len() && b[i].is_ascii_digit() {
                    digits.push(b[i] - b'0');
                    len += 1;
                    i += 1;
                }
                groups.push(len);
                len = 0;
                if i + 1 < b.len() && (b[i] == b' ' || b[i] == b'-') && b[i + 1].is_ascii_digit() {
                    i += 1;
                    continue;
                }
                break;
            }
            let followed_by_word = i < b.len() && b[i].is_ascii_alphanumeric();
            let whole = start == 0 && i == b.len();
            let grouped = matches!(
                groups.as_slice(),
                [4, 4, 4, 4] | [4, 6, 5] | [4, 6, 4] | [4, 4, 4, 4, 3] | [4, 4, 4, 1]
            );
            let single = groups.len() == 1 && (13..=19).contains(&groups[0]) && whole;
            if !followed_by_word
                && (grouped || single)
                && (13..=19).contains(&digits.len())
                && plausible_issuer(&digits)
                && luhn(&digits)
            {
                let base = offset + lead;
                out.push((base + start..base + i, Kind::Card));
            }
        }
        offset += line.len();
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_value_the_keeper_delivered_is_scrubbed_wherever_it_turns_up() {
        // A made-up value, long enough to count and nothing a pattern would catch.
        let v = "zebra-lantern-92-quartz";
        assert_eq!(
            redact(&format!("my login is {v}, ok")).text,
            format!("my login is {v}, ok"),
            "unwatched: untouched"
        );
        watch(v);
        let r = redact(&format!("it said {v} and again {v}."));
        assert!(!r.text.contains("zebra"), "{}", r.text);
        assert_eq!(r.secrets, 2);
        watch("abc");
        assert_eq!(
            redact("abc abc").text,
            "abc abc",
            "a short value would match ordinary words"
        );
    }

    use super::*;
    use serde::Deserialize;

    #[derive(Deserialize)]
    struct Positive {
        text: String,
        /// Substrings that must be gone after redaction.
        gone: Vec<String>,
        /// Substrings that must survive (context around the secret).
        #[serde(default)]
        kept: Vec<String>,
        class: String,
    }

    fn positives() -> Vec<Positive> {
        serde_json::from_str(include_str!("../tests/fixtures/sensitive/positives.json")).unwrap()
    }

    fn negatives() -> Vec<String> {
        serde_json::from_str(include_str!("../tests/fixtures/sensitive/negatives.json")).unwrap()
    }

    /// The §1.6 gate: 100 % of positives caught.
    #[test]
    fn gate_every_positive_is_redacted() {
        let mut misses = Vec::new();
        for p in positives() {
            let r = redact(&p.text);
            let marker = if p.class == "card" { CARD } else { SECRET };
            let leaked: Vec<&String> = p
                .gone
                .iter()
                .filter(|g| r.text.contains(g.as_str()))
                .collect();
            let lost: Vec<&String> = p
                .kept
                .iter()
                .filter(|k| !r.text.contains(k.as_str()))
                .collect();
            if !r.text.contains(marker) || !leaked.is_empty() || !lost.is_empty() {
                misses.push(format!(
                    "{:?} → {:?} (leaked {leaked:?}, lost {lost:?})",
                    p.text, r.text
                ));
            }
        }
        assert!(
            misses.is_empty(),
            "{} misses:\n{}",
            misses.len(),
            misses.join("\n")
        );
    }

    /// The §1.6 gate: 0 false positives on the negative corpus.
    #[test]
    fn gate_no_negative_is_touched() {
        let fps: Vec<String> = negatives()
            .into_iter()
            .filter_map(|n| {
                let r = redact(&n);
                r.changed().then(|| format!("{n:?} → {:?}", r.text))
            })
            .collect();
        assert!(
            fps.is_empty(),
            "{} false positives:\n{}",
            fps.len(),
            fps.join("\n")
        );
    }

    #[test]
    fn corpus_is_big_enough_to_mean_something() {
        assert!(positives().len() >= 30);
        assert!(negatives().len() >= 50);
    }

    #[test]
    fn redaction_is_idempotent() {
        for p in positives() {
            let once = redact(&p.text).text;
            assert_eq!(redact(&once).text, once, "{:?}", p.text);
        }
    }

    #[test]
    fn several_secrets_in_one_session_turn() {
        let t = "ran `curl -H 'Authorization: Bearer abcdefghijklmnop1234' https://api` then\n\
                 DATABASE_URL=postgres://app:S3cr3t-pass@db:5432/app and paid with 4111 1111 1111 1111.";
        let r = redact(t);
        assert_eq!((r.secrets, r.cards), (2, 1), "{}", r.text);
        assert!(r
            .text
            .contains("postgres://app:‹redacted:secret›@db:5432/app"));
        assert!(r
            .text
            .starts_with("ran `curl -H 'Authorization: Bearer ‹redacted:secret›'"));
    }

    #[test]
    fn secret_files_are_recognized_by_name() {
        for p in [
            ".env",
            ".env.local",
            "app/.env.production",
            "certs/server.pem",
            "tls.key",
            "/home/u/.ssh/id_ed25519",
            "credentials.json",
            "credentials-prod.json",
            "secrets.yaml",
        ] {
            assert!(is_secret_file(p), "{p}");
        }
        for p in [
            "src/env.rs",
            "keyboard.rs",
            "README.md",
            "credentials.md",
            "my_secrets.txt",
            "environment.ts",
        ] {
            assert!(!is_secret_file(p), "{p}");
        }
    }

    #[test]
    fn luhn_matches_known_values() {
        assert!(luhn(&[7, 9, 9, 2, 7, 3, 9, 8, 7, 1, 3]));
        assert!(!luhn(&[7, 9, 9, 2, 7, 3, 9, 8, 7, 1, 4]));
    }

    #[test]
    fn multibyte_text_around_spans_survives() {
        let t = "पासवर्ड: password = Xk9#mQ2vL!pR7wZ4 — ठीक है";
        let r = redact(t);
        assert_eq!(r.text, "पासवर्ड: password = ‹redacted:secret› — ठीक है");
    }
}
