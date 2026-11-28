//! Copies that must not sit in clipboard history (PHASE11-PLAN 11.8, D38): payment card numbers,
//! credentials, and one-time codes. Pure functions, no dependencies, so other programs can use the
//! same rules (`trowel sensitive-check`).

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    /// A Luhn-valid card number in the usual groupings: never stored.
    Card,
    /// A token, key or password with a known shape: never stored.
    Secret,
    /// A one-time code: stored, then deleted after a short while.
    Otp,
}

impl Class {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Card => "card",
            Self::Secret => "secret",
            Self::Otp => "otp",
        }
    }
}

/// How long a one-time code stays in history.
pub const OTP_TTL_SECONDS: i64 = 120;

/// The class of `text`, or `None` for ordinary text. Secrets win over cards over codes.
pub fn classify(text: &str) -> Option<Class> {
    if has_secret(text) {
        return Some(Class::Secret);
    }
    if has_card(text) {
        return Some(Class::Card);
    }
    if is_otp(text) {
        return Some(Class::Otp);
    }
    None
}

// ---- cards

fn luhn(digits: &[u8]) -> bool {
    let mut sum = 0u32;
    for (i, d) in digits.iter().rev().enumerate() {
        let mut v = u32::from(*d);
        if !i.is_multiple_of(2) {
            v *= 2;
            if v > 9 {
                v -= 9;
            }
        }
        sum += v;
    }
    sum.is_multiple_of(10)
}

/// Issuer prefixes worth matching: Visa 4, Mastercard 2/5, Amex/Diners/JCB 3, Discover/RuPay 6,
/// RuPay 8 (81, 82) and 508.
fn plausible_issuer(digits: &[u8]) -> bool {
    match digits.first() {
        Some(2..=6) => true,
        Some(8) => matches!(digits.get(1), Some(1 | 2)),
        _ => false,
    }
}

/// Runs of digit groups separated by one space or dash. A card needs the usual grouping (4-4-4-4,
/// 4-6-5, 4-4-4-4-3) or, when it's the whole text, 13–19 digits in one run, so long numeric ids
/// inside prose don't count.
fn has_card(text: &str) -> bool {
    let trimmed = text.trim();
    let b = trimmed.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if !b[i].is_ascii_digit() || (i > 0 && (b[i - 1].is_ascii_alphanumeric())) {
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
            return true;
        }
    }
    false
}

// ---- secrets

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

fn token_char(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c == b'-'
}

fn has_secret(text: &str) -> bool {
    if text.contains("-----BEGIN") && text.contains("PRIVATE KEY") {
        return true;
    }
    let b = text.as_bytes();
    for (prefix, min) in PREFIXES {
        let mut from = 0;
        while let Some(at) = text[from..].find(prefix) {
            let start = from + at;
            let boundary = start == 0 || !token_char(b[start - 1]);
            let mut end = start + prefix.len();
            while end < b.len() && token_char(b[end]) {
                end += 1;
            }
            if boundary && end - start - prefix.len() >= *min {
                return true;
            }
            from = start + prefix.len();
        }
    }
    // "sk-" followed by a long opaque run (OpenAI-style keys without a project prefix).
    if long_after(text, "sk-", 40) {
        return true;
    }
    if aws_key(b) || jwt(text) || assigned_secret(text) {
        return true;
    }
    false
}

fn long_after(text: &str, prefix: &str, min: usize) -> bool {
    let b = text.as_bytes();
    text.match_indices(prefix).any(|(start, _)| {
        let boundary = start == 0 || !token_char(b[start - 1]);
        let mut end = start + prefix.len();
        while end < b.len() && (b[end].is_ascii_alphanumeric() || b[end] == b'_') {
            end += 1;
        }
        boundary && end - start - prefix.len() >= min
    })
}

/// `AKIA` / `ASIA` + 16 upper-case letters or digits.
fn aws_key(b: &[u8]) -> bool {
    b.windows(20).enumerate().any(|(i, w)| {
        (w.starts_with(b"AKIA") || w.starts_with(b"ASIA"))
            && (i == 0 || !b[i - 1].is_ascii_alphanumeric())
            && w[4..]
                .iter()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
            && b.get(i + 20).is_none_or(|c| !c.is_ascii_alphanumeric())
    })
}

/// Three base64url parts, the first two starting `eyJ` (a JSON object).
fn jwt(text: &str) -> bool {
    text.split(|c: char| c.is_whitespace() || c == '"' || c == '\'')
        .any(|word| {
            let parts: Vec<&str> = word.split('.').collect();
            parts.len() == 3
                && parts[0].starts_with("eyJ")
                && parts[1].starts_with("eyJ")
                && parts.iter().all(|p| {
                    p.len() >= 10
                        && p.bytes()
                            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
                })
        })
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

/// `password = hunter2-like-but-long`, `API_KEY: …`, `secret_token=…`: a credential-ish name, `=`
/// or `:`, then a value of 12+ characters that looks random.
fn assigned_secret(text: &str) -> bool {
    const NAMES: &[&str] = &[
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
    for line in text.lines() {
        let lower = line.to_ascii_lowercase();
        for sep in ['=', ':'] {
            let Some(at) = lower.find(sep) else { continue };
            let name = lower[..at].trim().trim_matches(|c| c == '"' || c == '\'');
            let name = name.rsplit([' ', '.', '$']).next().unwrap_or(name);
            if name.is_empty() || !NAMES.iter().any(|n| name.ends_with(n)) {
                continue;
            }
            let value = line[at + 1..]
                .trim()
                .trim_matches(|c| c == '"' || c == '\'' || c == ',' || c == ';');
            if value.len() >= 12 && !value.contains(' ') && entropy(value) >= 3.5 {
                return true;
            }
        }
    }
    false
}

// ---- one-time codes

/// A bare 6-digit code, or 4–8 digits next to words that say it's a code.
fn is_otp(text: &str) -> bool {
    let t = text.trim();
    if t.len() == 6 && t.bytes().all(|c| c.is_ascii_digit()) {
        return true;
    }
    if t.len() > 80 {
        return false;
    }
    let lower = t.to_ascii_lowercase();
    let said = [
        "otp",
        "code",
        "verification",
        "one-time",
        "one time",
        "passcode",
    ]
    .iter()
    .any(|w| lower.contains(w));
    if !said {
        return false;
    }
    lower
        .split(|c: char| !c.is_ascii_digit())
        .any(|run| (4..=8).contains(&run.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const CARDS: &[&str] = &[
        "4012-8888-8888-1881",
        "4111 1111 1111 1111",
        "4111111111111111",
        "5555 5555 5555 4444",
        "3782 822463 10005",
        "6011 1111 1111 1117",
        "pay with 4111 1111 1111 1111 exp 12/27",
        "2223 0031 2200 3222",
    ];
    const SECRETS: &[&str] = &[
        "ghp_abcdefghijklmnopqrstuvwxyz0123456789",
        "github_pat_11ABCDEFG0123456789_abcdefghijklmnopqrstuvwxyz",
        "sk-ant-api03-abcdefghijklmnopqrstuvwxyz0123456789",
        "export OPENAI_API_KEY=sk-proj-abcdefghijklmnopqrstuvwxyz012345",
        "AKIAIOSFODNN7EXAMPLE",
        "xoxb-1234567890-0987654321-AbCdEfGhIjKlMnOpQrSt",
        "-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjEAAAAA\n-----END OPENSSH PRIVATE KEY-----",
        "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8U",
        "password = Xk9#mQ2vL!pR7wZ4",
        "DB_PASSWORD: \"t7Gq!9zLw2#Rk5Pv\"",
        "glpat-abcdefghij0123456789",
        "AIzaSyA1234567890abcdefghijklmnopqrstuv",
    ];
    const OTPS: &[&str] = &[
        "482913",
        "Your OTP is 4821",
        "Use code 73920184 to sign in",
        "G-482913 is your Google verification code",
    ];
    const ORDINARY: &[&str] = &[
        "2026",
        "12345",
        "1234567",
        "+91 98765 43210",
        "98765 43210",
        "ca074fc",
        "ca074fc8e1d9a7c3b2f4e6d8a0b1c2d3e4f5a6b7",
        "6faa29e4c315a3a591de1b41bd78751bdf39588d",
        "550e8400-e29b-41d4-a716-446655440000",
        "INN2I2530040",
        "MB2C/2627/005762",
        "invoice-MB2C_2627_004401.pdf",
        "cmt10rpw000000ajmu7frqe2z",
        "order 4111111111111111111111",
        "Total: ₹1950.00 incl. GST 18%",
        "2026-11-18 16:58:12",
        "1795000722025",
        "https://acme.slack.com/archives/D0ABCDEF123/p1700000000000000",
        "https://github.com/Acme-co/acme-platform/pull/1398",
        "sk-learn is a library",
        "the token was revoked yesterday",
        "password: please ask Ronan",
        "api_key = YOUR_KEY_HERE",
        "secret: true",
        "Meeting at 15:30 in room 4021",
        "fn main() { println!(\"hello\"); }",
        "warp-cli connect",
        "CLAUDE_CONFIG_DIR=~/.claude_personal claude auth login",
        "4111-1111-1111-1112",
        "Catalog no: INN2I2530040, SKU 8905285301234",
        "#F2A22A",
        "1920×1200",
        "ghp_short",
        "eyJhbGciOi is a header",
    ];

    #[test]
    fn cards_are_caught() {
        for t in CARDS {
            assert_eq!(classify(t), Some(Class::Card), "{t}");
        }
    }

    #[test]
    fn secrets_are_caught() {
        for t in SECRETS {
            assert_eq!(classify(t), Some(Class::Secret), "{t}");
        }
    }

    #[test]
    fn codes_are_caught() {
        for t in OTPS {
            assert_eq!(classify(t), Some(Class::Otp), "{t}");
        }
    }

    #[test]
    fn ordinary_text_is_left_alone() {
        for t in ORDINARY {
            assert_eq!(classify(t), None, "{t}");
        }
    }

    #[test]
    fn luhn_matches_known_values() {
        assert!(luhn(&[7, 9, 9, 2, 7, 3, 9, 8, 7, 1, 3]));
        assert!(!luhn(&[7, 9, 9, 2, 7, 3, 9, 8, 7, 1, 4]));
    }
}
