//! Social publishing (PLAN A15; LinkedIn only for now, D26 amendment 2): posts, their per-platform texts, the media
//! the person picked and each platform's target with its publish state; the checks every text and file goes through
//! before the preview; LinkedIn's little-text escaping. Nothing here talks to a network: `almanac-connect` does.
//!
//! A post is sent only through a confirmed pending action (A12, D25): the action holds the post's [`digest`], and the
//! publish job refuses a post whose texts or files changed since that preview.

use std::collections::BTreeMap;

use regex::Regex;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::redact::redact;

pub const LINKEDIN: &str = "linkedin";
/// The platforms that can be posted to now.
pub const PLATFORMS: &[&str] = &[LINKEDIN];

/// LinkedIn's `commentary` limit: the Posts API publishes none, the legacy UGC API took 3 000 (API-NOTES §5).
pub const LI_MAX_CHARS: usize = 3000;
pub const LI_MAX_ALT: usize = 4086;
pub const LI_MAX_IMAGES: usize = 20;
/// Pixels per image (width × height) LinkedIn accepts, exclusive.
pub const LI_MAX_PIXELS: u64 = 36_152_320;
/// The safe range of the docs that disagree (API-NOTES §5): MP4, 3 s – 15 min, 75 KB – 500 MB.
pub const LI_VIDEO_MIN_MS: i64 = 3_000;
pub const LI_VIDEO_MAX_MS: i64 = 15 * 60_000;
pub const LI_VIDEO_MIN_BYTES: u64 = 75 * 1024;
pub const LI_VIDEO_MAX_BYTES: u64 = 500 * 1024 * 1024;

/// The characters LinkedIn's little-text format reserves; each is sent with a backslash in front.
const LI_RESERVED: &[char] = &[
    '|', '{', '}', '@', '[', ']', '(', ')', '<', '>', '#', '\\', '*', '_', '~',
];

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Invalid(String),
    #[error("no post {0}")]
    NotFound(i64),
    #[error(transparent)]
    Db(#[from] rusqlite::Error),
}

// ---- LinkedIn's text format ----------------------------------------------------------------------------------

/// `text` as LinkedIn's `commentary`: every reserved character escaped, so it shows exactly as written (unescaped,
/// a `(` is reported to cut the text silently). Mentions and hashtags therefore stay plain text.
pub fn li_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    for c in text.chars() {
        if LI_RESERVED.contains(&c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// The inverse of [`li_escape`], for tests and for reading back.
pub fn li_unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' {
            if let Some(&n) = chars.peek() {
                if LI_RESERVED.contains(&n) {
                    out.push(n);
                    chars.next();
                    continue;
                }
            }
        }
        out.push(c);
    }
    out
}

// ---- checks ---------------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Check {
    /// `block` stops the send; `warn` is shown and left to the person.
    pub level: String,
    pub code: String,
    pub message: String,
}

impl Check {
    fn block(code: &str, message: impl Into<String>) -> Self {
        Self {
            level: "block".into(),
            code: code.into(),
            message: message.into(),
        }
    }

    fn warn(code: &str, message: impl Into<String>) -> Self {
        Self {
            level: "warn".into(),
            code: code.into(),
            message: message.into(),
        }
    }

    pub fn blocks(&self) -> bool {
        self.level == "block"
    }
}

/// What the leak check looks for, read once per preview (PLAN A15.2).
#[derive(Debug, Clone, Default)]
pub struct LeakContext {
    /// Names of projects that are not marked public (D27) and not excluded.
    pub private_projects: Vec<String>,
    /// People Almanac knows (named in public only with the person's say-so).
    pub people: Vec<String>,
    /// The person's own names, never flagged.
    pub me: Vec<String>,
    /// Jira keys Almanac has read (`AD-2320`).
    pub jira_keys: Vec<String>,
    pub private_hosts: Vec<String>,
    /// `$HOME`, so paths under it are flagged.
    pub home: String,
}

fn word_re(word: &str) -> Option<Regex> {
    let w = word.trim();
    if w.chars().count() < 3 {
        return None;
    }
    Regex::new(&format!(
        r"(?i)(^|[^\p{{L}}\p{{N}}_]){}($|[^\p{{L}}\p{{N}}_])",
        regex::escape(w)
    ))
    .ok()
}

/// The checks every text goes through before its preview (PLAN A15.2): a secret **blocks**; the length over the
/// platform's limit blocks; the leak check warns and never changes the text.
pub fn check_text(platform: &str, text: &str, ctx: &LeakContext) -> Vec<Check> {
    let mut out = Vec::new();
    if text.trim().is_empty() {
        out.push(Check::block("empty", "There is no text to post"));
    }
    if redact(text).changed() {
        out.push(Check::block(
            "secret",
            "The text contains something that looks like a secret or a card number",
        ));
    }
    if platform == LINKEDIN {
        let n = text.chars().count();
        if n > LI_MAX_CHARS {
            out.push(Check::block(
                "length",
                format!("{n} characters: LinkedIn takes at most {LI_MAX_CHARS}"),
            ));
        }
    }
    let me: Vec<String> = ctx.me.iter().map(|m| m.to_lowercase()).collect();
    let mut named = |list: &[String], code: &str, what: &str| {
        let mut hits: Vec<&str> = list
            .iter()
            .filter(|n| !me.contains(&n.to_lowercase()))
            .filter(|n| word_re(n).is_some_and(|re| re.is_match(text)))
            .map(String::as_str)
            .collect();
        hits.sort_unstable();
        hits.dedup();
        if !hits.is_empty() {
            out.push(Check::warn(code, format!("{what}: {}", hits.join(", "))));
        }
    };
    named(
        &ctx.private_projects,
        "private_project",
        "Names a project that isn't public",
    );
    named(&ctx.people, "person", "Names someone");
    let keys: Vec<&str> = ctx
        .jira_keys
        .iter()
        .filter(|k| word_re(k).is_some_and(|re| re.is_match(text)))
        .map(String::as_str)
        .collect();
    if !keys.is_empty() {
        out.push(Check::warn(
            "jira_key",
            format!("Mentions a Jira issue: {}", keys.join(", ")),
        ));
    }
    let email = Regex::new(r"[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}").expect("email re");
    if let Some(m) = email.find(text) {
        out.push(Check::warn(
            "email",
            format!("Contains an email address: {}", m.as_str()),
        ));
    }
    let lower = text.to_lowercase();
    let hosts: Vec<&str> = ctx
        .private_hosts
        .iter()
        .filter(|h| !h.trim().is_empty() && lower.contains(&h.trim().to_lowercase()))
        .map(String::as_str)
        .collect();
    if !hosts.is_empty() {
        out.push(Check::warn(
            "private_host",
            format!("Mentions a private host: {}", hosts.join(", ")),
        ));
    }
    if (!ctx.home.is_empty() && ctx.home.len() > 1 && text.contains(&ctx.home))
        || text.contains("~/")
    {
        out.push(Check::warn("path", "Contains a path on this machine"));
    }
    out
}

// ---- media ------------------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaInfo {
    pub path: String,
    pub sha256: String,
    pub bytes: u64,
    /// `image` or `video`.
    pub kind: String,
    pub mime: String,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub duration_ms: Option<i64>,
    /// Video only: `h264`, `hevc`, …
    pub video_codec: Option<String>,
}

fn mb(bytes: u64) -> String {
    let m = bytes as f64 / (1024.0 * 1024.0);
    if m >= 10.0 {
        format!("{m:.0} MB")
    } else {
        format!("{m:.1} MB")
    }
}

fn length(ms: i64) -> String {
    let s = ms / 1000;
    if s >= 60 {
        format!("{} min {:02} s", s / 60, s % 60)
    } else {
        format!("{s} s")
    }
}

/// LinkedIn's rules for the picked files (PLAN A15.2 table; API-NOTES §5): images or one video, never both.
pub fn check_media_linkedin(media: &[MediaInfo], alts: &[Option<String>]) -> Vec<Check> {
    let mut out = Vec::new();
    let images: Vec<&MediaInfo> = media.iter().filter(|m| m.kind == "image").collect();
    let videos: Vec<&MediaInfo> = media.iter().filter(|m| m.kind == "video").collect();
    if !images.is_empty() && !videos.is_empty() {
        out.push(Check::block(
            "mixed_media",
            "LinkedIn takes images or one video in a post, not both",
        ));
    }
    if videos.len() > 1 {
        out.push(Check::block("videos", "LinkedIn takes one video per post"));
    }
    if images.len() > LI_MAX_IMAGES {
        out.push(Check::block(
            "images",
            format!(
                "{} images: LinkedIn takes at most {LI_MAX_IMAGES}",
                images.len()
            ),
        ));
    }
    for m in &images {
        let name = file_name(&m.path);
        if !["image/jpeg", "image/png", "image/gif"].contains(&m.mime.as_str()) {
            out.push(Check::block(
                "image_format",
                format!("{name}: LinkedIn takes JPG, PNG or GIF images"),
            ));
        }
        if let (Some(w), Some(h)) = (m.width, m.height) {
            if u64::from(w) * u64::from(h) >= LI_MAX_PIXELS {
                out.push(Check::block(
                    "image_size",
                    format!("{name}: {w}×{h} is more pixels than LinkedIn takes"),
                ));
            }
        }
    }
    for m in &videos {
        let name = file_name(&m.path);
        if m.mime != "video/mp4" {
            out.push(Check::block(
                "video_format",
                format!("{name}: LinkedIn takes MP4 video (Make compatible re-encodes it)"),
            ));
        }
        match m.duration_ms {
            Some(d) if d < LI_VIDEO_MIN_MS => out.push(Check::block(
                "video_length",
                format!("{name}: {} long; LinkedIn needs at least 3 s", length(d)),
            )),
            Some(d) if d > LI_VIDEO_MAX_MS => out.push(Check::block(
                "video_length",
                format!(
                    "{name}: {} long; at most 15 min is safe on LinkedIn",
                    length(d)
                ),
            )),
            None => out.push(Check::warn(
                "video_length",
                format!("{name}: its length couldn't be read"),
            )),
            _ => {}
        }
        if m.bytes < LI_VIDEO_MIN_BYTES {
            out.push(Check::block(
                "video_bytes",
                format!("{name}: {} is under LinkedIn's 75 KB minimum", mb(m.bytes)),
            ));
        }
        if m.bytes > LI_VIDEO_MAX_BYTES {
            out.push(Check::block(
                "video_bytes",
                format!(
                    "{name}: {}; at most 500 MB is safe on LinkedIn",
                    mb(m.bytes)
                ),
            ));
        }
        if let Some(c) = &m.video_codec {
            if c != "h264" {
                out.push(Check::warn(
                    "video_codec",
                    format!("{name}: {c} video; H.264 is the safe choice (Make compatible re-encodes it)"),
                ));
            }
        }
    }
    for a in alts.iter().flatten() {
        if a.chars().count() > LI_MAX_ALT {
            out.push(Check::block(
                "alt",
                format!("Alt text over {LI_MAX_ALT} characters"),
            ));
        }
    }
    out
}

pub fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

// ---- storage --------------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Post {
    pub id: i64,
    pub profile: String,
    pub created_by: String,
    pub mode: String,
    pub brief: Option<String>,
    pub source_ref: Option<String>,
    pub persona_version: Option<String>,
    pub state: String,
    pub action_id: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PostText {
    pub platform: String,
    pub draft: Option<String>,
    pub text: String,
    pub checks: Vec<Check>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Media {
    pub ord: i64,
    pub path: String,
    pub sha256: String,
    pub bytes: i64,
    pub kind: String,
    pub mime: String,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub duration_ms: Option<i64>,
    pub alt: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Target {
    pub platform: String,
    pub visibility: String,
    pub state: String,
    /// `{"<ord>": "<urn>"}` of what is already uploaded.
    pub remote_media: BTreeMap<String, String>,
    pub remote_id: Option<String>,
    pub url: Option<String>,
    pub generation: i64,
    pub sending_at: Option<i64>,
    pub posted_at: Option<i64>,
    pub error: Option<String>,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Full {
    pub post: Post,
    pub texts: Vec<PostText>,
    pub media: Vec<Media>,
    pub targets: Vec<Target>,
}

impl Full {
    pub fn text(&self, platform: &str) -> Option<&PostText> {
        self.texts.iter().find(|t| t.platform == platform)
    }

    pub fn target(&self, platform: &str) -> Option<&Target> {
        self.targets.iter().find(|t| t.platform == platform)
    }

    /// Every check of every text, plus the media checks stored on the first text.
    pub fn blocking(&self) -> Vec<&Check> {
        self.texts
            .iter()
            .flat_map(|t| t.checks.iter())
            .filter(|c| c.blocks())
            .collect()
    }

    pub fn to_json(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }
}

pub struct NewPost<'a> {
    pub profile: &'a str,
    pub created_by: &'a str,
    pub mode: &'a str,
    pub brief: Option<&'a str>,
    pub source_ref: Option<&'a str>,
    pub persona_version: Option<&'a str>,
    /// `(platform, model draft, text)`.
    pub texts: Vec<(String, Option<String>, String)>,
    pub media: Vec<(MediaInfo, Option<String>)>,
    /// `(platform, visibility)`.
    pub targets: Vec<(String, String)>,
}

pub const MODES: &[&str] = &["as_written", "polish", "prompt", "feature"];
pub const VISIBILITIES: &[&str] = &["PUBLIC", "CONNECTIONS"];

/// Stores a new post (state `waiting`) with its texts, media and targets. Checks are stored separately
/// ([`set_checks`]), because they need the leak context of the moment.
pub fn create(conn: &Connection, n: &NewPost<'_>, now: i64) -> Result<i64, Error> {
    if !MODES.contains(&n.mode) {
        return Err(Error::Invalid(format!("unknown mode {:?}", n.mode)));
    }
    if n.targets.is_empty() {
        return Err(Error::Invalid("pick at least one platform".into()));
    }
    for (p, v) in &n.targets {
        if !PLATFORMS.contains(&p.as_str()) {
            return Err(Error::Invalid(format!("{p} can't be posted to (yet)")));
        }
        if !VISIBILITIES.contains(&v.as_str()) {
            return Err(Error::Invalid(format!("unknown visibility {v:?}")));
        }
    }
    let tx = conn.unchecked_transaction()?;
    tx.execute(
        "INSERT INTO posts(profile, created_by, mode, brief, source_ref, persona_version, state, created_at, updated_at)
         VALUES(?1,?2,?3,?4,?5,?6,'waiting',?7,?7)",
        params![
            n.profile,
            n.created_by,
            n.mode,
            n.brief,
            n.source_ref,
            n.persona_version,
            now
        ],
    )?;
    let id = tx.last_insert_rowid();
    for (platform, draft, text) in &n.texts {
        tx.execute(
            "INSERT INTO post_texts(post_id, platform, draft, final) VALUES(?1,?2,?3,?4)",
            params![id, platform, draft, text],
        )?;
    }
    for (ord, (m, alt)) in n.media.iter().enumerate() {
        tx.execute(
            "INSERT INTO post_media(post_id, ord, path, sha256, bytes, kind, mime, width, height, duration_ms, alt)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
            params![
                id,
                ord as i64,
                m.path,
                m.sha256,
                m.bytes as i64,
                m.kind,
                m.mime,
                m.width,
                m.height,
                m.duration_ms,
                alt.as_deref().map(str::trim).filter(|a| !a.is_empty())
            ],
        )?;
    }
    for (platform, visibility) in &n.targets {
        tx.execute(
            "INSERT INTO post_targets(post_id, platform, visibility, state, updated_at) VALUES(?1,?2,?3,'draft',?4)",
            params![id, platform, visibility, now],
        )?;
    }
    tx.commit()?;
    Ok(id)
}

pub fn set_checks(
    conn: &Connection,
    id: i64,
    platform: &str,
    checks: &[Check],
) -> Result<(), Error> {
    conn.execute(
        "UPDATE post_texts SET checks=?3 WHERE post_id=?1 AND platform=?2",
        params![
            id,
            platform,
            serde_json::to_string(checks).unwrap_or_else(|_| "[]".into())
        ],
    )?;
    Ok(())
}

/// Replaces a waiting post's text for one platform (the person edited the preview).
pub fn set_text(
    conn: &Connection,
    id: i64,
    platform: &str,
    text: &str,
    now: i64,
) -> Result<(), Error> {
    let p = get(conn, id)?;
    if p.post.state != "waiting" {
        return Err(Error::Invalid(format!(
            "this post is {} and can't be edited",
            p.post.state
        )));
    }
    let n = conn.execute(
        "UPDATE post_texts SET final=?3 WHERE post_id=?1 AND platform=?2",
        params![id, platform, text],
    )?;
    if n == 0 {
        return Err(Error::Invalid(format!(
            "this post doesn't go to {platform}"
        )));
    }
    conn.execute(
        "UPDATE posts SET updated_at=?2 WHERE id=?1",
        params![id, now],
    )?;
    Ok(())
}

fn waiting(conn: &Connection, id: i64) -> Result<Full, Error> {
    let p = get(conn, id)?;
    if p.post.state != "waiting" {
        return Err(Error::Invalid(format!(
            "this post is {} and can't be changed",
            p.post.state
        )));
    }
    Ok(p)
}

/// Who sees a waiting post on one platform (`PUBLIC` or `CONNECTIONS`).
pub fn set_visibility(
    conn: &Connection,
    id: i64,
    platform: &str,
    visibility: &str,
    now: i64,
) -> Result<(), Error> {
    waiting(conn, id)?;
    if !VISIBILITIES.contains(&visibility) {
        return Err(Error::Invalid(format!("unknown visibility {visibility:?}")));
    }
    let n = conn.execute(
        "UPDATE post_targets SET visibility=?3, updated_at=?4 WHERE post_id=?1 AND platform=?2",
        params![id, platform, visibility, now],
    )?;
    if n == 0 {
        return Err(Error::Invalid(format!(
            "this post doesn't go to {platform}"
        )));
    }
    conn.execute(
        "UPDATE posts SET updated_at=?2 WHERE id=?1",
        params![id, now],
    )?;
    Ok(())
}

/// Replaces a waiting post's media (in order, each with its alt text).
pub fn set_media(
    conn: &Connection,
    id: i64,
    media: &[(MediaInfo, Option<String>)],
    now: i64,
) -> Result<(), Error> {
    waiting(conn, id)?;
    let tx = conn.unchecked_transaction()?;
    tx.execute("DELETE FROM post_media WHERE post_id=?1", params![id])?;
    for (ord, (m, alt)) in media.iter().enumerate() {
        tx.execute(
            "INSERT INTO post_media(post_id, ord, path, sha256, bytes, kind, mime, width, height, duration_ms, alt)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
            params![
                id,
                ord as i64,
                m.path,
                m.sha256,
                m.bytes as i64,
                m.kind,
                m.mime,
                m.width,
                m.height,
                m.duration_ms,
                alt.as_deref().map(str::trim).filter(|a| !a.is_empty())
            ],
        )?;
    }
    tx.execute(
        "UPDATE posts SET updated_at=?2 WHERE id=?1",
        params![id, now],
    )?;
    tx.commit()?;
    Ok(())
}

/// How many posts each scope of the Posts view holds.
pub fn counts(conn: &Connection) -> Result<Value, Error> {
    let n = |states: &str| -> Result<i64, Error> {
        Ok(conn.query_row(
            &format!("SELECT count(*) FROM posts WHERE state IN ({states})"),
            [],
            |r| r.get(0),
        )?)
    };
    Ok(json!({
        "waiting": n("'waiting'")?,
        "sent": n("'posted','sending','deleted'")?,
        "problems": n("'failed','partial','unknown'")?,
    }))
}

/// What a post carries, in words: "2 images", "a video", or `None` for text only.
pub fn media_words(media: &[Media]) -> Option<String> {
    let images = media.iter().filter(|m| m.kind == "image").count();
    if media.iter().any(|m| m.kind == "video") {
        Some("Video".into())
    } else if images == 1 {
        Some("1 image".into())
    } else if images > 1 {
        Some(format!("{images} images"))
    } else {
        None
    }
}

pub fn set_action(conn: &Connection, id: i64, action: i64) -> Result<(), Error> {
    conn.execute(
        "UPDATE posts SET action_id=?2 WHERE id=?1",
        params![id, action],
    )?;
    Ok(())
}

fn post_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Post> {
    Ok(Post {
        id: r.get(0)?,
        profile: r.get(1)?,
        created_by: r.get(2)?,
        mode: r.get(3)?,
        brief: r.get(4)?,
        source_ref: r.get(5)?,
        persona_version: r.get(6)?,
        state: r.get(7)?,
        action_id: r.get(8)?,
        created_at: r.get(9)?,
        updated_at: r.get(10)?,
    })
}

const POST_COLS: &str =
    "id, profile, created_by, mode, brief, source_ref, persona_version, state, action_id, created_at, updated_at";

pub fn get(conn: &Connection, id: i64) -> Result<Full, Error> {
    let post = conn
        .query_row(
            &format!("SELECT {POST_COLS} FROM posts WHERE id=?1"),
            [id],
            post_row,
        )
        .optional()?
        .ok_or(Error::NotFound(id))?;
    let mut s = conn.prepare(
        "SELECT platform, draft, final, checks FROM post_texts WHERE post_id=?1 ORDER BY platform",
    )?;
    let texts = s
        .query_map([id], |r| {
            let checks: String = r.get(3)?;
            Ok(PostText {
                platform: r.get(0)?,
                draft: r.get(1)?,
                text: r.get(2)?,
                checks: serde_json::from_str(&checks).unwrap_or_default(),
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let mut s = conn.prepare(
        "SELECT ord, path, sha256, bytes, kind, mime, width, height, duration_ms, alt FROM post_media
         WHERE post_id=?1 ORDER BY ord",
    )?;
    let media = s
        .query_map([id], |r| {
            Ok(Media {
                ord: r.get(0)?,
                path: r.get(1)?,
                sha256: r.get(2)?,
                bytes: r.get(3)?,
                kind: r.get(4)?,
                mime: r.get(5)?,
                width: r.get(6)?,
                height: r.get(7)?,
                duration_ms: r.get(8)?,
                alt: r.get(9)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let mut s = conn.prepare(
        "SELECT platform, visibility, state, remote_media, remote_id, url, generation, sending_at, posted_at, error,
                updated_at FROM post_targets WHERE post_id=?1 ORDER BY platform",
    )?;
    let targets = s
        .query_map([id], |r| {
            let rm: String = r.get(3)?;
            Ok(Target {
                platform: r.get(0)?,
                visibility: r.get(1)?,
                state: r.get(2)?,
                remote_media: serde_json::from_str(&rm).unwrap_or_default(),
                remote_id: r.get(4)?,
                url: r.get(5)?,
                generation: r.get(6)?,
                sending_at: r.get(7)?,
                posted_at: r.get(8)?,
                error: r.get(9)?,
                updated_at: r.get(10)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Full {
        post,
        texts,
        media,
        targets,
    })
}

/// Posts newest first; `states` empty means every state.
pub fn list(conn: &Connection, states: &[&str], limit: i64) -> Result<Vec<Full>, Error> {
    let mut s = conn.prepare("SELECT id, state FROM posts ORDER BY id DESC LIMIT ?1")?;
    let ids: Vec<(i64, String)> = s
        .query_map([limit.max(1) * 4], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    let mut out = Vec::new();
    for (id, state) in ids {
        if states.is_empty() || states.contains(&state.as_str()) {
            out.push(get(conn, id)?);
            if out.len() as i64 >= limit {
                break;
            }
        }
    }
    Ok(out)
}

/// What the preview showed, as one hash: each platform's text and visibility, and each file's sha256, size and alt
/// text. The pending action keeps it; the publish job refuses a post whose digest changed.
pub fn digest(p: &Full) -> String {
    let mut parts: Vec<String> = Vec::new();
    for t in &p.texts {
        parts.push(format!("text\u{1f}{}\u{1f}{}", t.platform, t.text));
    }
    for t in &p.targets {
        parts.push(format!("target\u{1f}{}\u{1f}{}", t.platform, t.visibility));
    }
    for m in &p.media {
        parts.push(format!(
            "media\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{}",
            m.ord,
            m.sha256,
            m.bytes,
            m.alt.as_deref().unwrap_or("")
        ));
    }
    fnv_hex(&parts.join("\u{1e}"))
}

/// A stable 128-bit FNV-1a hex digest (no hashing crate in core; this only detects change, it guards nothing secret).
fn fnv_hex(s: &str) -> String {
    let mut a: u64 = 0xcbf2_9ce4_8422_2325;
    let mut b: u64 = 0x8422_2325_cbf2_9ce4;
    for byte in s.bytes() {
        a ^= u64::from(byte);
        a = a.wrapping_mul(0x0000_0100_0000_01b3);
        b ^= u64::from(byte.rotate_left(3));
        b = b.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{a:016x}{b:016x}")
}

/// The person pressed ↵ on the preview: every target is queued (generation 0) and the post is `sending`.
pub fn queue(conn: &Connection, id: i64, now: i64) -> Result<Vec<(String, i64)>, Error> {
    let p = get(conn, id)?;
    if p.post.state != "waiting" {
        return Err(Error::Invalid(format!(
            "this post is already {}",
            p.post.state
        )));
    }
    conn.execute(
        "UPDATE post_targets SET state='queued', error=NULL, updated_at=?2 WHERE post_id=?1 AND state='draft'",
        params![id, now],
    )?;
    conn.execute(
        "UPDATE posts SET state='sending', updated_at=?2 WHERE id=?1",
        params![id, now],
    )?;
    Ok(p.targets
        .iter()
        .map(|t| (t.platform.clone(), t.generation))
        .collect())
}

pub fn discard(conn: &Connection, id: i64, now: i64) -> Result<(), Error> {
    let n = conn.execute(
        "UPDATE posts SET state='discarded', updated_at=?2 WHERE id=?1 AND state='waiting'",
        params![id, now],
    )?;
    if n == 0 {
        get(conn, id)?;
        return Err(Error::Invalid("this post isn't waiting any more".into()));
    }
    Ok(())
}

/// Moves a target to `state`, with the fields that come with it, and recomputes the post's state.
pub struct Move<'a> {
    pub state: &'a str,
    pub error: Option<&'a str>,
    pub remote_id: Option<&'a str>,
    pub url: Option<&'a str>,
}

pub fn move_target(
    conn: &Connection,
    id: i64,
    platform: &str,
    m: &Move<'_>,
    now: i64,
) -> Result<(), Error> {
    let sending_at = (m.state == "sending").then_some(now);
    let posted_at = (m.state == "posted").then_some(now);
    conn.execute(
        "UPDATE post_targets SET state=?3, error=?4, remote_id=COALESCE(?5, remote_id), url=COALESCE(?6, url),
            sending_at=COALESCE(?7, sending_at), posted_at=COALESCE(?8, posted_at), updated_at=?9
         WHERE post_id=?1 AND platform=?2",
        params![id, platform, m.state, m.error, m.remote_id, m.url, sending_at, posted_at, now],
    )?;
    refresh_state(conn, id, now)
}

pub fn set_remote_media(
    conn: &Connection,
    id: i64,
    platform: &str,
    ord: i64,
    urn: &str,
    now: i64,
) -> Result<(), Error> {
    let p = get(conn, id)?;
    let mut rm = p
        .target(platform)
        .map(|t| t.remote_media.clone())
        .unwrap_or_default();
    rm.insert(ord.to_string(), urn.to_string());
    conn.execute(
        "UPDATE post_targets SET remote_media=?3, updated_at=?4 WHERE post_id=?1 AND platform=?2",
        params![
            id,
            platform,
            serde_json::to_string(&rm).unwrap_or_else(|_| "{}".into()),
            now
        ],
    )?;
    Ok(())
}

/// Retry / Send again: a failed or unknown target goes back to the queue under a new generation (the job's key
/// carries it, so the earlier finished job doesn't stop the new one). Uploaded media are kept.
pub fn requeue(conn: &Connection, id: i64, platform: &str, now: i64) -> Result<i64, Error> {
    let p = get(conn, id)?;
    let t = p
        .target(platform)
        .ok_or_else(|| Error::Invalid(format!("this post doesn't go to {platform}")))?;
    if !["failed", "unknown"].contains(&t.state.as_str()) {
        return Err(Error::Invalid(format!(
            "{platform} is {}: nothing to retry",
            t.state
        )));
    }
    let generation = t.generation + 1;
    let state = if t.remote_media.len() == p.media.len() && !p.media.is_empty() {
        "media_ready"
    } else {
        "queued"
    };
    conn.execute(
        "UPDATE post_targets SET state=?3, generation=?4, error=NULL, sending_at=NULL, updated_at=?5
         WHERE post_id=?1 AND platform=?2",
        params![id, platform, state, generation, now],
    )?;
    refresh_state(conn, id, now)?;
    Ok(generation)
}

/// The post's state from its targets: all posted → `posted`; any unknown → `unknown`; failed and posted mixed →
/// `partial`; all failed → `failed`; any still moving → `sending`. A waiting, discarded or deleted post keeps its state.
fn refresh_state(conn: &Connection, id: i64, now: i64) -> Result<(), Error> {
    let current: String =
        conn.query_row("SELECT state FROM posts WHERE id=?1", [id], |r| r.get(0))?;
    if ["waiting", "discarded"].contains(&current.as_str()) {
        return Ok(());
    }
    let mut s = conn.prepare("SELECT state FROM post_targets WHERE post_id=?1")?;
    let states: Vec<String> = s.query_map([id], |r| r.get(0))?.collect::<Result<_, _>>()?;
    let all = |x: &str| states.iter().all(|s| s == x);
    let any = |x: &str| states.iter().any(|s| s == x);
    let state = if all("deleted") {
        "deleted"
    } else if states.iter().all(|s| s == "posted" || s == "deleted") {
        "posted"
    } else if any("unknown") {
        "unknown"
    } else if states
        .iter()
        .all(|s| s == "failed" || s == "posted" || s == "deleted")
    {
        if any("posted") {
            "partial"
        } else {
            "failed"
        }
    } else {
        "sending"
    };
    conn.execute(
        "UPDATE posts SET state=?2, updated_at=?3 WHERE id=?1",
        params![id, state, now],
    )?;
    Ok(())
}

// ---- accounts ---------------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Account {
    pub platform: String,
    pub profile: String,
    pub account_id: Option<String>,
    pub name: Option<String>,
    pub token_expires_at: Option<i64>,
    pub status: String,
    pub error: Option<String>,
    pub updated_at: i64,
}

pub fn save_account(conn: &Connection, a: &Account) -> Result<(), Error> {
    conn.execute(
        "INSERT INTO social_accounts(platform, profile, account_id, name, token_expires_at, status, error, updated_at)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8)
         ON CONFLICT(platform, profile) DO UPDATE SET account_id=?3, name=?4, token_expires_at=?5, status=?6, error=?7,
           updated_at=?8",
        params![
            a.platform,
            a.profile,
            a.account_id,
            a.name,
            a.token_expires_at,
            a.status,
            a.error,
            a.updated_at
        ],
    )?;
    Ok(())
}

pub fn account(conn: &Connection, platform: &str, profile: &str) -> Result<Option<Account>, Error> {
    Ok(conn
        .query_row(
            "SELECT platform, profile, account_id, name, token_expires_at, status, error, updated_at FROM social_accounts
             WHERE platform=?1 AND profile=?2",
            params![platform, profile],
            |r| {
                Ok(Account {
                    platform: r.get(0)?,
                    profile: r.get(1)?,
                    account_id: r.get(2)?,
                    name: r.get(3)?,
                    token_expires_at: r.get(4)?,
                    status: r.get(5)?,
                    error: r.get(6)?,
                    updated_at: r.get(7)?,
                })
            },
        )
        .optional()?)
}

pub fn set_account_status(
    conn: &Connection,
    platform: &str,
    profile: &str,
    status: &str,
    error: Option<&str>,
    now: i64,
) -> Result<(), Error> {
    conn.execute(
        "UPDATE social_accounts SET status=?3, error=?4, updated_at=?5 WHERE platform=?1 AND profile=?2",
        params![platform, profile, status, error, now],
    )?;
    Ok(())
}

pub fn forget_account(conn: &Connection, platform: &str, profile: &str) -> Result<bool, Error> {
    Ok(conn.execute(
        "DELETE FROM social_accounts WHERE platform=?1 AND profile=?2",
        params![platform, profile],
    )? > 0)
}

// ---- public projects (D27) -----------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ProjectChoice {
    pub id: i64,
    pub key: String,
    pub name: String,
    pub public: bool,
    /// The newest event of the project (sessions, commits, PRs), for "last active".
    pub last_ts: Option<i64>,
}

/// Every project that isn't excluded, with whether it is public, newest activity first.
pub fn projects(conn: &Connection) -> Result<Vec<ProjectChoice>, Error> {
    let mut s = conn.prepare(
        "SELECT p.id, p.key, p.name, p.public, (SELECT max(ts) FROM events e WHERE e.project_id=p.id)
         FROM projects p WHERE p.excluded=0 ORDER BY 5 DESC NULLS LAST, p.name",
    )?;
    let rows = s
        .query_map([], |r| {
            Ok(ProjectChoice {
                id: r.get(0)?,
                key: r.get(1)?,
                name: r.get(2)?,
                public: r.get::<_, i64>(3)? != 0,
                last_ts: r.get(4)?,
            })
        })?
        .collect::<Result<_, _>>()?;
    Ok(rows)
}

pub fn set_public(conn: &Connection, project: i64, public: bool) -> Result<(), Error> {
    let n = conn.execute(
        "UPDATE projects SET public=?2 WHERE id=?1",
        params![project, i64::from(public)],
    )?;
    if n == 0 {
        return Err(Error::Invalid(format!("no project {project}")));
    }
    Ok(())
}

/// The leak check's context from the database: non-public projects, people and Jira keys.
pub fn leak_context(
    conn: &Connection,
    me: Vec<String>,
    private_hosts: Vec<String>,
    home: String,
) -> Result<LeakContext, Error> {
    let strings = |sql: &str| -> Result<Vec<String>, Error> {
        let mut s = conn.prepare(sql)?;
        let v = s
            .query_map([], |r| r.get::<_, Option<String>>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(v.into_iter()
            .flatten()
            .filter(|x| !x.trim().is_empty())
            .collect())
    };
    let has_jira: bool = conn
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE type='table' AND name='jira_issues'",
            [],
            |r| r.get::<_, i64>(0),
        )
        .map(|n| n > 0)?;
    Ok(LeakContext {
        private_projects: strings("SELECT name FROM projects WHERE public=0 AND excluded=0")?,
        people: strings("SELECT name FROM people")?,
        me,
        jira_keys: if has_jira {
            strings("SELECT key FROM jira_issues")?
        } else {
            Vec::new()
        },
        private_hosts,
        home,
    })
}

/// The Markdown a post's preview shows (the pending action's `preview`): the text exactly as it will appear, then
/// the files, visibility and the checks. `who` is the account it goes out as.
pub fn preview_markdown(p: &Full, who: Option<&str>) -> String {
    let mut out = String::new();
    for t in &p.texts {
        let target = p.target(&t.platform);
        let vis = target.map_or("", |x| x.visibility.as_str());
        out.push_str(&format!(
            "**{}**{} · {}\n\n",
            platform_name(&t.platform),
            who.map(|w| format!(" as {w}")).unwrap_or_default(),
            if vis == "CONNECTIONS" {
                "Connections only"
            } else {
                "Anyone"
            }
        ));
        for line in t.text.lines() {
            out.push_str(&format!("> {line}\n"));
        }
        out.push('\n');
    }
    if !p.media.is_empty() {
        out.push_str("**Media**\n\n");
        for m in &p.media {
            out.push_str(&format!("- {}", file_name(&m.path)));
            if let (Some(w), Some(h)) = (m.width, m.height) {
                out.push_str(&format!(" · {w}×{h}"));
            }
            if let Some(d) = m.duration_ms {
                out.push_str(&format!(" · {}", length(d)));
            }
            out.push_str(&format!(" · {}", mb(m.bytes as u64)));
            if let Some(a) = &m.alt {
                out.push_str(&format!(" · alt: {a}"));
            }
            out.push('\n');
        }
        out.push('\n');
    }
    let checks: Vec<&Check> = p.texts.iter().flat_map(|t| t.checks.iter()).collect();
    for c in checks {
        out.push_str(&format!(
            "- {} {}\n",
            if c.blocks() { "**Blocks:**" } else { "Check:" },
            c.message
        ));
    }
    out.trim_end().to_string()
}

pub fn platform_name(p: &str) -> &'static str {
    match p {
        LINKEDIN => "LinkedIn",
        "x" => "X",
        _ => "Unknown",
    }
}

/// The post's public URL on LinkedIn.
pub fn li_post_url(urn: &str) -> String {
    format!("https://www.linkedin.com/feed/update/{urn}/")
}

/// A summary for lists and the CLI.
pub fn summary(p: &Full) -> Value {
    let text = p.texts.first().map(|t| t.text.as_str()).unwrap_or("");
    let first = text
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("")
        .trim();
    json!({
        "post": p.post.id, "state": p.post.state, "mode": p.post.mode, "first_line": first,
        "media": p.media.len(), "media_words": media_words(&p.media), "created_by": p.post.created_by,
        "created_at": p.post.created_at, "updated_at": p.post.updated_at,
        "blocked": !p.blocking().is_empty(),
        "action": p.post.action_id,
        "targets": p.targets.iter().map(|t| json!({"platform": t.platform, "state": t.state, "url": t.url,
            "error": t.error, "visibility": t.visibility, "posted_at": t.posted_at})).collect::<Vec<_>>(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conn() -> Connection {
        crate::db::open_in_memory().unwrap()
    }

    fn img(path: &str) -> MediaInfo {
        MediaInfo {
            path: path.into(),
            sha256: "ab".repeat(32),
            bytes: 2048,
            kind: "image".into(),
            mime: "image/png".into(),
            width: Some(1200),
            height: Some(630),
            duration_ms: None,
            video_codec: None,
        }
    }

    fn video(ms: i64, bytes: u64) -> MediaInfo {
        MediaInfo {
            path: "/v/demo.mp4".into(),
            sha256: "cd".repeat(32),
            bytes,
            kind: "video".into(),
            mime: "video/mp4".into(),
            width: Some(1280),
            height: Some(720),
            duration_ms: Some(ms),
            video_codec: Some("h264".into()),
        }
    }

    #[test]
    fn every_reserved_character_is_escaped_and_round_trips() {
        let raw = r"a|b{c}d@e[f]g(h)i<j>k#l\m*n_o~p";
        let esc = li_escape(raw);
        assert_eq!(esc, r"a\|b\{c\}d\@e\[f\]g\(h\)i\<j\>k\#l\\m\*n\_o\~p");
        assert_eq!(li_unescape(&esc), raw);
        // Plain text, URLs and emoji pass unchanged apart from the reserved ones.
        assert_eq!(
            li_escape("Shipped it 🚀 https://x.dev/a"),
            "Shipped it 🚀 https://x.dev/a"
        );
        assert_eq!(li_escape("#rust (finally) @me"), r"\#rust \(finally\) \@me");
        for s in ["", "\\", "\\\\(", "plain", "é ü 中文"] {
            assert_eq!(li_unescape(&li_escape(s)), s);
        }
    }

    #[test]
    fn a_secret_or_an_overlong_text_blocks_and_leaks_only_warn() {
        let ctx = LeakContext {
            private_projects: vec!["acme-platform".into(), "ui".into()],
            people: vec!["Jazer Ali".into(), "Alex Rivera".into()],
            me: vec!["Alex Rivera".into()],
            jira_keys: vec!["AD-2320".into()],
            private_hosts: vec!["litellm.internal.dev".into()],
            home: "/home/me".into(),
        };
        let ok = check_text(LINKEDIN, "Shipped a calmer meeting recorder today.", &ctx);
        assert!(ok.is_empty(), "{ok:?}");
        let c = check_text(
            LINKEDIN,
            "Fixed AD-2320 in acme-platform with Jazer Ali; ask a@b.co; see /home/me/x and litellm.internal.dev. I'm Alex Rivera. The ui got nicer.",
            &ctx,
        );
        let codes: Vec<&str> = c.iter().map(|c| c.code.as_str()).collect();
        assert_eq!(
            codes,
            [
                "private_project",
                "person",
                "jira_key",
                "email",
                "private_host",
                "path"
            ]
        );
        assert!(c.iter().all(|c| !c.blocks()));
        assert!(c[1].message.contains("Jazer Ali") && !c[1].message.contains("Alex"));
        // Two-letter names are too short to match safely; "ui" isn't flagged.
        assert!(!c[0].message.contains("ui"));
        let secret = check_text(
            LINKEDIN,
            "key: ghp_0123456789abcdefABCDEF0123456789abcd",
            &ctx,
        );
        assert!(secret.iter().any(|c| c.code == "secret" && c.blocks()));
        let long = check_text(LINKEDIN, &"a".repeat(LI_MAX_CHARS + 1), &ctx);
        assert!(long.iter().any(|c| c.code == "length" && c.blocks()));
        assert!(check_text(LINKEDIN, &"a".repeat(LI_MAX_CHARS), &ctx).is_empty());
        assert!(check_text(LINKEDIN, "  ", &ctx)
            .iter()
            .any(|c| c.code == "empty"));
        // A name inside a longer word is not a hit.
        let c = check_text(LINKEDIN, "acme-platformer and Jazer Alison", &ctx);
        assert!(c.is_empty(), "{c:?}");
    }

    #[test]
    fn linkedin_media_rules() {
        assert!(check_media_linkedin(&[img("/a.png"), img("/b.png")], &[None, None]).is_empty());
        let mixed = check_media_linkedin(&[img("/a.png"), video(10_000, 1 << 20)], &[None, None]);
        assert!(mixed.iter().any(|c| c.code == "mixed_media" && c.blocks()));
        let two = check_media_linkedin(&[video(10_000, 1 << 20), video(10_000, 1 << 20)], &[]);
        assert!(two.iter().any(|c| c.code == "videos"));
        let many: Vec<MediaInfo> = (0..21).map(|i| img(&format!("/{i}.png"))).collect();
        assert!(check_media_linkedin(&many, &[])
            .iter()
            .any(|c| c.code == "images"));
        let mut webp = img("/a.webp");
        webp.mime = "image/webp".into();
        assert!(check_media_linkedin(&[webp], &[])
            .iter()
            .any(|c| c.code == "image_format"));
        let mut huge = img("/huge.png");
        huge.width = Some(8000);
        huge.height = Some(5000);
        assert!(check_media_linkedin(&[huge], &[])
            .iter()
            .any(|c| c.code == "image_size"));
        assert!(check_media_linkedin(&[video(2_000, 1 << 20)], &[])
            .iter()
            .any(|c| c.code == "video_length" && c.message.contains("2 s")));
        assert!(check_media_linkedin(&[video(16 * 60_000, 1 << 20)], &[])
            .iter()
            .any(|c| c.code == "video_length"));
        assert!(check_media_linkedin(&[video(10_000, 10_000)], &[])
            .iter()
            .any(|c| c.code == "video_bytes"));
        let mut mov = video(10_000, 1 << 20);
        mov.mime = "video/quicktime".into();
        mov.video_codec = Some("hevc".into());
        let c = check_media_linkedin(&[mov], &[]);
        assert!(c.iter().any(|c| c.code == "video_format" && c.blocks()));
        assert!(c.iter().any(|c| c.code == "video_codec" && !c.blocks()));
        assert!(check_media_linkedin(&[video(4_010, 527_916)], &[]).is_empty());
        let long_alt = Some("a".repeat(LI_MAX_ALT + 1));
        assert!(check_media_linkedin(&[img("/a.png")], &[long_alt])
            .iter()
            .any(|c| c.code == "alt"));
    }

    fn new_post<'a>(text: &str, media: Vec<(MediaInfo, Option<String>)>) -> NewPost<'a> {
        NewPost {
            profile: "dev",
            created_by: "human",
            mode: "as_written",
            brief: None,
            source_ref: None,
            persona_version: None,
            texts: vec![(LINKEDIN.into(), None, text.into())],
            media,
            targets: vec![(LINKEDIN.into(), "CONNECTIONS".into())],
        }
    }

    #[test]
    fn a_post_waits_then_moves_through_its_states() {
        let c = conn();
        let id = create(
            &c,
            &new_post("Hello", vec![(img("/a.png"), Some("A chart".into()))]),
            10,
        )
        .unwrap();
        let p = get(&c, id).unwrap();
        assert_eq!(p.post.state, "waiting");
        assert_eq!(p.target(LINKEDIN).unwrap().state, "draft");
        assert_eq!(p.media[0].alt.as_deref(), Some("A chart"));
        let d0 = digest(&p);
        // Editing the text changes the digest; so would a different file.
        set_text(&c, id, LINKEDIN, "Hello there", 11).unwrap();
        let d1 = digest(&get(&c, id).unwrap());
        assert_ne!(d0, d1);
        assert_eq!(queue(&c, id, 12).unwrap(), vec![(LINKEDIN.to_string(), 0)]);
        assert!(queue(&c, id, 13).is_err(), "queued once");
        assert!(
            set_text(&c, id, LINKEDIN, "late", 13).is_err(),
            "no edits after ↵"
        );
        assert_eq!(get(&c, id).unwrap().post.state, "sending");
        set_remote_media(&c, id, LINKEDIN, 0, "urn:li:image:1", 14).unwrap();
        let mv = |state| Move {
            state,
            error: None,
            remote_id: None,
            url: None,
        };
        move_target(&c, id, LINKEDIN, &mv("media_ready"), 15).unwrap();
        move_target(&c, id, LINKEDIN, &mv("sending"), 16).unwrap();
        let t = get(&c, id).unwrap().targets[0].clone();
        assert_eq!((t.state.as_str(), t.sending_at), ("sending", Some(16)));
        assert_eq!(
            t.remote_media.get("0").map(String::as_str),
            Some("urn:li:image:1")
        );
        move_target(
            &c,
            id,
            LINKEDIN,
            &Move {
                state: "posted",
                error: None,
                remote_id: Some("urn:li:share:9"),
                url: Some(&li_post_url("urn:li:share:9")),
            },
            17,
        )
        .unwrap();
        let p = get(&c, id).unwrap();
        assert_eq!(p.post.state, "posted");
        assert_eq!(
            p.targets[0].url.as_deref(),
            Some("https://www.linkedin.com/feed/update/urn:li:share:9/")
        );
        assert!(
            requeue(&c, id, LINKEDIN, 18).is_err(),
            "a posted target isn't retried"
        );
    }

    #[test]
    fn failed_and_unknown_targets_requeue_under_a_new_generation() {
        let c = conn();
        let id = create(&c, &new_post("Hi", vec![]), 10).unwrap();
        queue(&c, id, 11).unwrap();
        move_target(
            &c,
            id,
            LINKEDIN,
            &Move {
                state: "unknown",
                error: Some("timed out while sending"),
                remote_id: None,
                url: None,
            },
            12,
        )
        .unwrap();
        assert_eq!(get(&c, id).unwrap().post.state, "unknown");
        assert_eq!(requeue(&c, id, LINKEDIN, 13).unwrap(), 1);
        let p = get(&c, id).unwrap();
        assert_eq!(
            (p.post.state.as_str(), p.targets[0].state.as_str()),
            ("sending", "queued")
        );
        assert_eq!(p.targets[0].error, None);
        move_target(
            &c,
            id,
            LINKEDIN,
            &Move {
                state: "failed",
                error: Some("LinkedIn answered 422"),
                remote_id: None,
                url: None,
            },
            14,
        )
        .unwrap();
        assert_eq!(get(&c, id).unwrap().post.state, "failed");
        assert_eq!(requeue(&c, id, LINKEDIN, 15).unwrap(), 2);
    }

    #[test]
    fn waiting_posts_can_be_discarded_once_and_lists_filter_by_state() {
        let c = conn();
        let a = create(&c, &new_post("one", vec![]), 1).unwrap();
        let b = create(&c, &new_post("two", vec![]), 2).unwrap();
        discard(&c, a, 3).unwrap();
        assert!(discard(&c, a, 4).is_err());
        let waiting = list(&c, &["waiting"], 10).unwrap();
        assert_eq!(
            waiting.iter().map(|p| p.post.id).collect::<Vec<_>>(),
            vec![b]
        );
        assert_eq!(list(&c, &[], 10).unwrap().len(), 2);
        assert_eq!(summary(&waiting[0])["first_line"], "two");
        assert!(create(
            &c,
            &NewPost {
                targets: vec![("x".into(), "PUBLIC".into())],
                ..new_post("t", vec![])
            },
            5
        )
        .is_err());
    }

    #[test]
    fn accounts_public_projects_and_the_leak_context() {
        let c = conn();
        c.execute_batch(
            "INSERT INTO projects(id, key, name, created_at) VALUES(1,'github.com/me/almanac','almanac',0),
               (2,'github.com/co/secret-app','secret-app',0), (3,'local:/x','hidden',0);
             UPDATE projects SET excluded=1 WHERE id=3;
             INSERT INTO people(name) VALUES('Jazer Ali');",
        )
        .unwrap();
        set_public(&c, 1, true).unwrap();
        assert!(set_public(&c, 99, true).is_err());
        let ps = projects(&c).unwrap();
        assert_eq!(
            ps.iter()
                .map(|p| (p.name.as_str(), p.public))
                .collect::<Vec<_>>(),
            [("almanac", true), ("secret-app", false)]
        );
        let ctx = leak_context(&c, vec!["Me".into()], vec![], "/home/me".into()).unwrap();
        assert_eq!(ctx.private_projects, ["secret-app"]);
        assert_eq!(ctx.people, ["Jazer Ali"]);
        let a = Account {
            platform: LINKEDIN.into(),
            profile: "dev".into(),
            account_id: Some("urn:li:person:abc".into()),
            name: Some("Me".into()),
            token_expires_at: Some(100),
            status: "connected".into(),
            error: None,
            updated_at: 1,
        };
        save_account(&c, &a).unwrap();
        save_account(&c, &a).unwrap();
        set_account_status(&c, LINKEDIN, "dev", "refused", Some("401"), 2).unwrap();
        let got = account(&c, LINKEDIN, "dev").unwrap().unwrap();
        assert_eq!(
            (got.status.as_str(), got.error.as_deref()),
            ("refused", Some("401"))
        );
        assert!(forget_account(&c, LINKEDIN, "dev").unwrap());
        assert!(account(&c, LINKEDIN, "dev").unwrap().is_none());
    }

    #[test]
    fn the_preview_shows_the_text_exactly_and_the_checks() {
        let c = conn();
        let id = create(
            &c,
            &new_post("Line one\nLine (two)", vec![(video(4_010, 527_916), None)]),
            1,
        )
        .unwrap();
        set_checks(
            &c,
            id,
            LINKEDIN,
            &[Check::warn("person", "Names someone: Jazer Ali")],
        )
        .unwrap();
        let md = preview_markdown(&get(&c, id).unwrap(), Some("Alex Rivera"));
        assert!(md.starts_with("**LinkedIn** as Alex Rivera · Connections only"));
        assert!(md.contains("> Line one\n> Line (two)"));
        assert!(md.contains("- demo.mp4 · 1280×720 · 4 s · 0.5 MB"));
        assert!(md.contains("Check: Names someone: Jazer Ali"));
    }
}
