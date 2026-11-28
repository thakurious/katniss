//! Sending a confirmed post to one platform (PLAN A15.2 *Publish*): the target moves through persisted states
//! `queued → uploading → media_ready → sending → posted | failed | unknown`, so a crash, sleep or lost network resumes
//! where it stopped instead of repeating. Uploaded media are kept and never uploaded twice. `sending` is written
//! before the post request: a run that finds a target already `sending` can't know whether the post went out, and
//! LinkedIn gives a self-serve app no way to list the member's posts, so the target becomes `unknown` and the Inbox
//! asks the person ("Did it post?") instead of risking a second post.
//!
//! Only the publish job calls this, and the job exists only after the person's ↵ on the exact preview.

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use katniss_core::social::{self, Move, LINKEDIN};
use rusqlite::{params, Connection};

use crate::http::Error;
use crate::linkedin::{self, Content, LinkedIn, SendError};
use crate::secrets::Secrets;

/// What the job does next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Finished (posted, failed or unknown): the job is done.
    Done,
    /// Waiting on the platform (a video being processed): run again after this many seconds.
    Again(i64),
    /// A passing problem (network, rate limit, server error before sending): the job's backoff retries.
    Retry(String),
}

pub struct Ctx<'a> {
    pub secrets: &'a dyn Secrets,
    pub api_base: &'a str,
    pub version: &'a str,
    /// The last attempt the job's backoff allows: a passing problem now fails the target instead.
    pub last_attempt: bool,
}

/// The page where the member sees their own posts (no API lists them for this app).
pub const LI_ACTIVITY: &str = "https://www.linkedin.com/in/me/recent-activity/all/";

/// An Inbox item for this post (made again only after the last one was answered).
pub fn inbox(
    conn: &Connection,
    kind: &str,
    key: &str,
    title: &str,
    body: &str,
    actions: &[&str],
    now: i64,
) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO inbox(kind, key, title, body, actions, state, created_at) VALUES(?1,?2,?3,?4,?5,'open',?6)
         ON CONFLICT(key) DO UPDATE SET title=?3, body=?4, actions=?5, state='open', created_at=?6, resolved_at=NULL
         WHERE state <> 'open'",
        params![
            kind,
            key,
            title,
            body,
            serde_json::to_string(actions).unwrap_or_else(|_| "[]".into()),
            now
        ],
    )?;
    Ok(())
}

fn first_line(p: &social::Full, platform: &str) -> String {
    let t = p.text(platform).map(|t| t.text.as_str()).unwrap_or("");
    let line = t
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("")
        .trim();
    let short: String = line.chars().take(80).collect();
    if line.chars().count() > 80 {
        format!("{short}…")
    } else {
        short
    }
}

fn fail(conn: &Connection, p: &social::Full, platform: &str, why: &str, now: i64) -> Step {
    let _ = social::move_target(
        conn,
        p.post.id,
        platform,
        &Move {
            state: "failed",
            error: Some(why),
            remote_id: None,
            url: None,
        },
        now,
    );
    let _ = inbox(
        conn,
        "social_failed",
        &format!("post:{}:{platform}:failed", p.post.id),
        &format!("Your {} post wasn't sent", social::platform_name(platform)),
        &format!(
            "**{}**\n\n{why}\n\nNothing was posted. Retry sends it again as it was previewed.",
            first_line(p, platform)
        ),
        &["retry", "dismiss"],
        now,
    );
    Step::Done
}

fn unknown(conn: &Connection, p: &social::Full, platform: &str, why: &str, now: i64) -> Step {
    let _ = social::move_target(
        conn,
        p.post.id,
        platform,
        &Move {
            state: "unknown",
            error: Some(why),
            remote_id: None,
            url: None,
        },
        now,
    );
    let generation = p.target(platform).map_or(0, |t| t.generation);
    let _ = inbox(
        conn,
        "social_unknown",
        &format!("post:{}:{platform}:unknown:{generation}", p.post.id),
        &format!("Did your {} post go out?", social::platform_name(platform)),
        &format!(
            "**{}**\n\nThe send was interrupted ({why}), so Katniss can't tell whether LinkedIn posted it, and sending it \
             blindly could post it twice. Look at [your recent activity]({LI_ACTIVITY}), then answer: **It posted** or \
             **Send again**.",
            first_line(p, platform)
        ),
        &["posted", "send_again"],
        now,
    );
    Step::Done
}

/// A sign-in problem: the target fails and the account is marked, so Settings says "Reconnect".
fn reconnect(conn: &Connection, p: &social::Full, platform: &str, e: &Error, now: i64) -> Step {
    let expired = e.to_string().contains("expired");
    let _ = social::set_account_status(
        conn,
        platform,
        &p.post.profile,
        if expired { "expired" } else { "refused" },
        Some(&e.to_string()),
        now,
    );
    fail(
        conn,
        p,
        platform,
        &format!("{e}. Reconnect LinkedIn (`katniss social connect linkedin`), then Retry."),
        now,
    )
}

/// A passing problem: retried by the job, or failed on its last attempt.
fn passing(
    conn: &Connection,
    ctx: &Ctx<'_>,
    p: &social::Full,
    platform: &str,
    back_to: &str,
    why: String,
    now: i64,
) -> Step {
    if ctx.last_attempt {
        return fail(
            conn,
            p,
            platform,
            &format!("{why} (gave up after several tries)"),
            now,
        );
    }
    let _ = social::move_target(
        conn,
        p.post.id,
        platform,
        &Move {
            state: back_to,
            error: Some(&why),
            remote_id: None,
            url: None,
        },
        now,
    );
    Step::Retry(why)
}

fn is_passing(e: &Error) -> bool {
    match e {
        Error::Network(..) => true,
        Error::Status(_, s, _) => *s == 429 || *s >= 500,
        _ => false,
    }
}

/// The author URN of a profile's LinkedIn account, read once from LinkedIn and kept.
pub fn li_author(
    conn: &Connection,
    li: &LinkedIn,
    profile: &str,
    expires_at: i64,
    now: i64,
) -> Result<String, Error> {
    if let Ok(Some(a)) = social::account(conn, LINKEDIN, profile) {
        if let Some(id) = a.account_id.filter(|i| !i.is_empty()) {
            return Ok(id);
        }
    }
    let (urn, name) = li.me()?;
    social::save_account(
        conn,
        &social::Account {
            platform: LINKEDIN.into(),
            profile: profile.into(),
            account_id: Some(urn.clone()),
            name: Some(name),
            token_expires_at: Some(expires_at),
            status: "connected".into(),
            error: None,
            updated_at: now,
        },
    )
    .map_err(|e| Error::Other(e.to_string()))?;
    Ok(urn)
}

fn read_range(path: &Path, first: u64, last: u64) -> Result<Vec<u8>, String> {
    let mut f = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    f.seek(SeekFrom::Start(first)).map_err(|e| e.to_string())?;
    let mut buf = vec![0u8; (last - first + 1) as usize];
    f.read_exact(&mut buf).map_err(|e| e.to_string())?;
    Ok(buf)
}

/// One run of the publish job for `(post, platform)`.
pub fn run(conn: &Connection, ctx: &Ctx<'_>, post_id: i64, platform: &str, now: i64) -> Step {
    let p = match social::get(conn, post_id) {
        Ok(p) => p,
        Err(_) => return Step::Done,
    };
    let Some(target) = p.target(platform).cloned() else {
        return Step::Done;
    };
    match target.state.as_str() {
        "queued" | "uploading" | "media_ready" => {}
        "sending" => {
            return unknown(conn, &p, platform, "Katniss stopped while sending", now);
        }
        _ => return Step::Done, // posted, failed, unknown, deleted, or never confirmed (draft)
    }
    if platform != LINKEDIN {
        return fail(
            conn,
            &p,
            platform,
            "this platform can't be posted to yet",
            now,
        );
    }
    let token = match linkedin::usable_token(ctx.secrets, now) {
        Ok(t) => t,
        Err(e) => return reconnect(conn, &p, platform, &e, now),
    };
    let li = LinkedIn::new(ctx.api_base, ctx.version, &token.access_token);
    let author = match li_author(conn, &li, &p.post.profile, token.expires_at, now) {
        Ok(a) => a,
        Err(e) if e.is_auth() => return reconnect(conn, &p, platform, &e, now),
        Err(e) if is_passing(&e) => {
            return passing(conn, ctx, &p, platform, &target.state, e.to_string(), now)
        }
        Err(e) => return fail(conn, &p, platform, &e.to_string(), now),
    };
    // What was previewed is what is sent: a file changed since the preview stops the send.
    for m in &p.media {
        if target.remote_media.contains_key(&m.ord.to_string()) {
            continue;
        }
        match crate::media::sha256_file(Path::new(&m.path)) {
            Ok((sha, bytes)) if sha == m.sha256 && bytes as i64 == m.bytes => {}
            Ok(_) => {
                return fail(
                    conn,
                    &p,
                    platform,
                    &format!(
                        "{} changed since the preview: make the post again to send the new file",
                        social::file_name(&m.path)
                    ),
                    now,
                )
            }
            Err(e) => {
                return fail(
                    conn,
                    &p,
                    platform,
                    &format!("can't read the file: {e}"),
                    now,
                )
            }
        }
    }
    // Uploads, each once.
    let mut remote = target.remote_media.clone();
    if remote.len() < p.media.len() && target.state != "uploading" {
        let _ = social::move_target(
            conn,
            post_id,
            platform,
            &Move {
                state: "uploading",
                error: None,
                remote_id: None,
                url: None,
            },
            now,
        );
    }
    for m in &p.media {
        let key = m.ord.to_string();
        if remote.contains_key(&key) {
            continue;
        }
        let path = Path::new(&m.path);
        let uploaded: Result<String, Error> = if m.kind == "image" {
            std::fs::read(path)
                .map_err(|e| Error::Other(format!("{}: {e}", m.path)))
                .and_then(|bytes| li.upload_image(&author, bytes))
        } else {
            (|| {
                let v = li.init_video(&author, m.bytes as u64)?;
                let mut etags = Vec::new();
                for part in &v.parts {
                    let bytes = read_range(path, part.first, part.last).map_err(Error::Other)?;
                    etags.push(li.put_part(&part.url, bytes)?);
                }
                li.finalize_video(&v, &etags)?;
                Ok(v.urn)
            })()
        };
        match uploaded {
            Ok(urn) => {
                let _ = social::set_remote_media(conn, post_id, platform, m.ord, &urn, now);
                remote.insert(key, urn);
            }
            Err(e) if e.is_auth() => return reconnect(conn, &p, platform, &e, now),
            Err(e) if is_passing(&e) => {
                return passing(conn, ctx, &p, platform, "uploading", e.to_string(), now)
            }
            Err(e) => {
                return fail(
                    conn,
                    &p,
                    platform,
                    &format!("uploading {}: {e}", social::file_name(&m.path)),
                    now,
                )
            }
        }
    }
    // A video is posted only once LinkedIn has processed it.
    if let Some(v) = p.media.iter().find(|m| m.kind == "video") {
        let urn = remote.get(&v.ord.to_string()).cloned().unwrap_or_default();
        match li.video_status(&urn).as_deref() {
            Ok("AVAILABLE") => {}
            Ok("PROCESSING_FAILED") => {
                return fail(
                    conn,
                    &p,
                    platform,
                    "LinkedIn couldn't process the video (Make compatible re-encodes it)",
                    now,
                )
            }
            Ok(_) => {
                let _ = social::move_target(
                    conn,
                    post_id,
                    platform,
                    &Move {
                        state: "uploading",
                        error: None,
                        remote_id: None,
                        url: None,
                    },
                    now,
                );
                return Step::Again(10);
            }
            Err(e) if e.is_auth() => return reconnect(conn, &p, platform, e, now),
            Err(e) => return passing(conn, ctx, &p, platform, "uploading", e.to_string(), now),
        }
    }
    let _ = social::move_target(
        conn,
        post_id,
        platform,
        &Move {
            state: "media_ready",
            error: None,
            remote_id: None,
            url: None,
        },
        now,
    );
    let content = if let Some(v) = p.media.iter().find(|m| m.kind == "video") {
        Content::Video(remote.get(&v.ord.to_string()).cloned().unwrap_or_default())
    } else if p.media.is_empty() {
        Content::None
    } else {
        Content::Images(
            p.media
                .iter()
                .map(|m| {
                    (
                        remote.get(&m.ord.to_string()).cloned().unwrap_or_default(),
                        m.alt.clone(),
                    )
                })
                .collect(),
        )
    };
    let text = p.text(platform).map(|t| t.text.clone()).unwrap_or_default();
    // Written before the request: if Katniss dies now, the next run knows it may have posted.
    if social::move_target(
        conn,
        post_id,
        platform,
        &Move {
            state: "sending",
            error: None,
            remote_id: None,
            url: None,
        },
        now,
    )
    .is_err()
    {
        return Step::Retry("couldn't record the send".into());
    }
    match li.create_post(
        &author,
        &social::li_escape(&text),
        &target.visibility,
        &content,
    ) {
        Ok(urn) => {
            let url = social::li_post_url(&urn);
            let _ = social::move_target(
                conn,
                post_id,
                platform,
                &Move {
                    state: "posted",
                    error: None,
                    remote_id: Some(&urn),
                    url: Some(&url),
                },
                now,
            );
            Step::Done
        }
        Err(SendError::Refused(e)) if e.is_auth() => reconnect(conn, &p, platform, &e, now),
        Err(SendError::Refused(e)) => {
            let msg = e.to_string();
            let lower = msg.to_lowercase();
            // Media not ready yet: nothing was created; try again shortly.
            if is_passing(&e) || lower.contains("waiting_upload") || lower.contains("processing") {
                passing(conn, ctx, &p, platform, "media_ready", msg, now)
            } else {
                fail(conn, &p, platform, &msg, now)
            }
        }
        Err(SendError::Unclear(e)) => unknown(conn, &p, platform, &e.to_string(), now),
    }
}

/// The person answered the "Did it post?" question: `posted` (optionally with the post's URL) or `send_again`.
pub fn resolve_unknown(
    conn: &Connection,
    post_id: i64,
    platform: &str,
    answer: &str,
    url: Option<&str>,
    now: i64,
) -> Result<Option<i64>, String> {
    let p = social::get(conn, post_id).map_err(|e| e.to_string())?;
    let t = p.target(platform).ok_or("this post doesn't go there")?;
    if t.state != "unknown" {
        return Err(format!(
            "{} is {} now",
            social::platform_name(platform),
            t.state
        ));
    }
    match answer {
        "posted" => {
            let urn = url
                .and_then(|u| u.split("/feed/update/").nth(1))
                .map(|u| u.trim_end_matches('/'));
            social::move_target(
                conn,
                post_id,
                platform,
                &Move {
                    state: "posted",
                    error: None,
                    remote_id: urn,
                    url,
                },
                now,
            )
            .map_err(|e| e.to_string())?;
            Ok(None)
        }
        "send_again" => social::requeue(conn, post_id, platform, now)
            .map(Some)
            .map_err(|e| e.to_string()),
        other => Err(format!("{other:?} isn't an answer here")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::{Reply, Server};
    use crate::linkedin::Token;
    use crate::secrets::Files;
    use katniss_core::social::{MediaInfo, NewPost};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    struct Env {
        conn: Connection,
        secrets: Files,
        dir: std::path::PathBuf,
    }

    fn env(name: &str) -> Env {
        let dir =
            std::env::temp_dir().join(format!("katniss-publish-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let secrets = Files(dir.join("secrets"));
        linkedin::store_token(
            &secrets,
            &Token {
                access_token: "tok".into(),
                expires_at: 10_000,
            },
        )
        .unwrap();
        Env {
            conn: katniss_core::db::open_in_memory().unwrap(),
            secrets,
            dir,
        }
    }

    fn ctx<'a>(e: &'a Env, base: &'a str) -> Ctx<'a> {
        Ctx {
            secrets: &e.secrets,
            api_base: base,
            version: "202611",
            last_attempt: false,
        }
    }

    fn file(e: &Env, name: &str, bytes: &[u8]) -> MediaInfo {
        let p = e.dir.join(name);
        std::fs::write(&p, bytes).unwrap();
        crate::media::inspect(&p).unwrap_or_else(|_| {
            let (sha, n) = crate::media::sha256_file(&p).unwrap();
            MediaInfo {
                path: p.display().to_string(),
                sha256: sha,
                bytes: n,
                kind: "video".into(),
                mime: "video/mp4".into(),
                width: None,
                height: None,
                duration_ms: Some(4000),
                video_codec: None,
            }
        })
    }

    fn png() -> Vec<u8> {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        png.extend_from_slice(&64u32.to_be_bytes());
        png.extend_from_slice(&32u32.to_be_bytes());
        png
    }

    fn confirmed(e: &Env, text: &str, media: Vec<MediaInfo>) -> i64 {
        let id = social::create(
            &e.conn,
            &NewPost {
                profile: "dev",
                created_by: "human",
                mode: "as_written",
                brief: None,
                source_ref: None,
                persona_version: None,
                texts: vec![(LINKEDIN.into(), None, text.into())],
                media: media
                    .into_iter()
                    .map(|m| (m, Some("alt".to_string())))
                    .collect(),
                targets: vec![(LINKEDIN.into(), "CONNECTIONS".into())],
            },
            1,
        )
        .unwrap();
        social::queue(&e.conn, id, 2).unwrap();
        id
    }

    /// A LinkedIn fake whose post endpoint answers with `post` and counts its calls.
    fn fake(
        post: impl Fn(usize) -> Reply + Send + Sync + 'static,
        video_status: Arc<Mutex<&'static str>>,
    ) -> (Server, Arc<AtomicUsize>) {
        let posts = Arc::new(AtomicUsize::new(0));
        let n = posts.clone();
        let s = Server::start_full(move |m, path, _| {
            let ok = |b: &str| Reply {
                status: 200,
                body: b.into(),
                headers: vec![],
            };
            let route = path.split('?').next().unwrap_or("");
            match (m, route) {
                ("GET", "/v2/userinfo") => ok(r#"{"sub":"P1","name":"Test Person"}"#),
                ("POST", "/rest/images") => {
                    ok(r#"{"value":{"uploadUrl":"up/img","image":"urn:li:image:I1"}}"#)
                }
                ("PUT", "/up/img") => ok(""),
                ("POST", "/rest/videos") if path.contains("initializeUpload") => ok(
                    r#"{"value":{"video":"urn:li:video:V1","uploadToken":"","uploadInstructions":[
                        {"firstByte":0,"lastByte":3,"uploadUrl":"up/v0"},{"firstByte":4,"lastByte":9,"uploadUrl":"up/v1"}]}}"#,
                ),
                ("PUT", p) if p.starts_with("/up/v") => Reply {
                    status: 200,
                    body: String::new(),
                    headers: vec![("ETag".into(), format!("e{}", &p[5..]))],
                },
                ("POST", "/rest/videos") => ok(""),
                ("GET", p) if p.starts_with("/rest/videos/") => ok(&format!(
                    r#"{{"status":"{}"}}"#,
                    video_status.lock().unwrap()
                )),
                ("POST", "/rest/posts") => post(n.fetch_add(1, Ordering::SeqCst)),
                _ => Reply {
                    status: 404,
                    body: "{}".into(),
                    headers: vec![],
                },
            }
        });
        (s, posts)
    }

    fn created(urn: &str) -> Reply {
        Reply {
            status: 201,
            body: String::new(),
            headers: vec![("x-restli-id".into(), urn.into())],
        }
    }

    fn state(e: &Env, id: i64) -> (String, String) {
        let p = social::get(&e.conn, id).unwrap();
        (p.post.state, p.targets[0].state.clone())
    }

    fn inbox_kinds(e: &Env) -> Vec<String> {
        let mut s = e
            .conn
            .prepare("SELECT kind FROM inbox WHERE state='open' ORDER BY id")
            .unwrap();
        s.query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    #[test]
    fn a_text_post_is_sent_once_with_the_escaped_text() {
        let e = env("text");
        let (s, posts) = fake(
            |_| created("urn:li:share:1"),
            Arc::new(Mutex::new("AVAILABLE")),
        );
        let id = confirmed(&e, "Shipped (finally) #rust", vec![]);
        assert_eq!(run(&e.conn, &ctx(&e, &s.base), id, LINKEDIN, 3), Step::Done);
        assert_eq!(state(&e, id), ("posted".into(), "posted".into()));
        let p = social::get(&e.conn, id).unwrap();
        assert_eq!(
            p.targets[0].url.as_deref(),
            Some("https://www.linkedin.com/feed/update/urn:li:share:1/")
        );
        // Run twice: one post.
        assert_eq!(run(&e.conn, &ctx(&e, &s.base), id, LINKEDIN, 4), Step::Done);
        assert_eq!(posts.load(Ordering::SeqCst), 1);
        let body: serde_json::Value = serde_json::from_str(
            &s.requests()
                .iter()
                .find(|r| r.line == "POST /rest/posts")
                .unwrap()
                .body,
        )
        .unwrap();
        assert_eq!(body["commentary"], r"Shipped \(finally\) \#rust");
        assert_eq!(body["author"], "urn:li:person:P1");
        assert_eq!(body["visibility"], "CONNECTIONS");
        // The account was read once and kept.
        assert_eq!(
            social::account(&e.conn, LINKEDIN, "dev")
                .unwrap()
                .unwrap()
                .name
                .as_deref(),
            Some("Test Person")
        );
        assert_eq!(s.count("GET /v2/userinfo"), 1);
    }

    #[test]
    fn a_video_uploads_in_order_waits_for_processing_and_resumes_without_uploading_again() {
        let e = env("video");
        let status = Arc::new(Mutex::new("PROCESSING"));
        let (s, posts) = fake(|_| created("urn:li:share:2"), status.clone());
        let v = file(&e, "demo.mp4", b"0123456789");
        let id = confirmed(&e, "Demo", vec![v]);
        assert_eq!(
            run(&e.conn, &ctx(&e, &s.base), id, LINKEDIN, 3),
            Step::Again(10)
        );
        assert_eq!(state(&e, id).1, "uploading");
        let puts: Vec<(String, usize)> = s
            .requests()
            .iter()
            .filter(|r| r.line.starts_with("PUT"))
            .map(|r| (r.line.clone(), r.len))
            .collect();
        assert_eq!(
            puts,
            [("PUT /up/v0".to_string(), 4), ("PUT /up/v1".to_string(), 6)]
        );
        let fin = s
            .requests()
            .into_iter()
            .find(|r| r.line.contains("finalizeUpload"))
            .unwrap();
        assert!(
            fin.body.contains(r#""uploadedPartIds":["e0","e1"]"#),
            "{}",
            fin.body
        );
        *status.lock().unwrap() = "AVAILABLE";
        assert_eq!(run(&e.conn, &ctx(&e, &s.base), id, LINKEDIN, 4), Step::Done);
        assert_eq!(state(&e, id).0, "posted");
        assert_eq!(
            s.count("POST /rest/videos?action=initializeUpload"),
            1,
            "uploaded once"
        );
        assert_eq!(posts.load(Ordering::SeqCst), 1);
        let body = s
            .requests()
            .into_iter()
            .find(|r| r.line == "POST /rest/posts")
            .unwrap()
            .body;
        assert!(
            body.contains(r#""media":{"id":"urn:li:video:V1"}"#),
            "{body}"
        );
    }

    #[test]
    fn images_are_uploaded_once_even_when_the_post_is_retried() {
        let e = env("images");
        let (s, posts) = fake(
            |n| {
                if n == 0 {
                    Reply {
                        status: 503,
                        body: "{}".into(),
                        headers: vec![],
                    }
                } else {
                    created("urn:li:share:3")
                }
            },
            Arc::new(Mutex::new("AVAILABLE")),
        );
        let a = file(&e, "a.png", &png());
        let id = confirmed(&e, "Two charts", vec![a.clone(), file(&e, "b.png", &png())]);
        // A 503 on the post itself: it may have posted, so nothing is retried blindly.
        assert_eq!(run(&e.conn, &ctx(&e, &s.base), id, LINKEDIN, 3), Step::Done);
        assert_eq!(state(&e, id), ("unknown".into(), "unknown".into()));
        assert_eq!(inbox_kinds(&e), ["social_unknown"]);
        // The person says "Send again": the uploaded images are reused.
        assert_eq!(
            resolve_unknown(&e.conn, id, LINKEDIN, "send_again", None, 5).unwrap(),
            Some(1)
        );
        assert_eq!(state(&e, id).1, "media_ready");
        assert_eq!(run(&e.conn, &ctx(&e, &s.base), id, LINKEDIN, 6), Step::Done);
        assert_eq!(state(&e, id).0, "posted");
        assert_eq!(
            s.count("POST /rest/images"),
            2,
            "two images, each uploaded once"
        );
        assert_eq!(posts.load(Ordering::SeqCst), 2);
        let body: serde_json::Value = serde_json::from_str(
            &s.requests()
                .into_iter()
                .rfind(|r| r.line == "POST /rest/posts")
                .unwrap()
                .body,
        )
        .unwrap();
        assert_eq!(
            body["content"]["multiImage"]["images"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        assert_eq!(body["content"]["multiImage"]["images"][0]["altText"], "alt");
    }

    #[test]
    fn a_crash_after_sending_was_written_asks_instead_of_posting_again() {
        let e = env("crash");
        let (s, posts) = fake(
            |_| created("urn:li:share:4"),
            Arc::new(Mutex::new("AVAILABLE")),
        );
        let id = confirmed(&e, "Hi", vec![]);
        social::move_target(
            &e.conn,
            id,
            LINKEDIN,
            &Move {
                state: "sending",
                error: None,
                remote_id: None,
                url: None,
            },
            3,
        )
        .unwrap();
        assert_eq!(run(&e.conn, &ctx(&e, &s.base), id, LINKEDIN, 4), Step::Done);
        assert_eq!(state(&e, id).1, "unknown");
        assert_eq!(posts.load(Ordering::SeqCst), 0);
        // "It posted", with the URL the person pasted.
        resolve_unknown(
            &e.conn,
            id,
            LINKEDIN,
            "posted",
            Some("https://www.linkedin.com/feed/update/urn:li:share:99/"),
            5,
        )
        .unwrap();
        let p = social::get(&e.conn, id).unwrap();
        assert_eq!(
            (p.post.state.as_str(), p.targets[0].remote_id.as_deref()),
            ("posted", Some("urn:li:share:99"))
        );
        assert!(resolve_unknown(&e.conn, id, LINKEDIN, "posted", None, 6).is_err());
    }

    #[test]
    fn refusals_fail_with_the_reason_and_passing_problems_are_retried() {
        let e = env("errors");
        let (s, _) = fake(
            |n| match n {
                0 => Reply {
                    status: 429,
                    body: r#"{"message":"slow down"}"#.into(),
                    headers: vec![],
                },
                _ => Reply {
                    status: 422,
                    body: r#"{"message":"Content is a duplicate of urn:li:share:5"}"#.into(),
                    headers: vec![],
                },
            },
            Arc::new(Mutex::new("AVAILABLE")),
        );
        let id = confirmed(&e, "Again", vec![]);
        match run(&e.conn, &ctx(&e, &s.base), id, LINKEDIN, 3) {
            Step::Retry(m) => assert!(m.contains("429")),
            other => panic!("{other:?}"),
        }
        assert_eq!(state(&e, id).1, "media_ready", "a rate limit isn't a send");
        assert_eq!(run(&e.conn, &ctx(&e, &s.base), id, LINKEDIN, 4), Step::Done);
        let p = social::get(&e.conn, id).unwrap();
        assert_eq!(p.targets[0].state, "failed");
        assert!(p.targets[0].error.as_deref().unwrap().contains("duplicate"));
        assert_eq!(inbox_kinds(&e), ["social_failed"]);
        // On the last attempt a passing problem fails instead of retrying.
        let e2 = env("last");
        let (s2, _) = fake(
            |_| Reply {
                status: 429,
                body: "{}".into(),
                headers: vec![],
            },
            Arc::new(Mutex::new("AVAILABLE")),
        );
        let id2 = confirmed(&e2, "x", vec![]);
        let last = Ctx {
            last_attempt: true,
            ..ctx(&e2, &s2.base)
        };
        assert_eq!(run(&e2.conn, &last, id2, LINKEDIN, 3), Step::Done);
        assert_eq!(state(&e2, id2).1, "failed");
    }

    #[test]
    fn an_expired_sign_in_or_a_changed_file_stops_before_anything_is_sent() {
        let e = env("expired");
        let (s, posts) = fake(
            |_| created("urn:li:share:6"),
            Arc::new(Mutex::new("AVAILABLE")),
        );
        let id = confirmed(&e, "Hi", vec![]);
        assert_eq!(
            run(&e.conn, &ctx(&e, &s.base), id, LINKEDIN, 20_000),
            Step::Done
        );
        let p = social::get(&e.conn, id).unwrap();
        assert_eq!(p.targets[0].state, "failed");
        assert!(p.targets[0].error.as_deref().unwrap().contains("Reconnect"));
        let e2 = env("changed");
        let a = file(&e2, "a.png", &png());
        let id2 = confirmed(&e2, "chart", vec![a.clone()]);
        let mut changed = png();
        changed.push(0);
        std::fs::write(&a.path, changed).unwrap();
        assert_eq!(
            run(&e2.conn, &ctx(&e2, &s.base), id2, LINKEDIN, 3),
            Step::Done
        );
        let p = social::get(&e2.conn, id2).unwrap();
        assert!(p.targets[0]
            .error
            .as_deref()
            .unwrap()
            .contains("changed since the preview"));
        assert_eq!(posts.load(Ordering::SeqCst), 0);
        assert_eq!(s.count("POST /rest/images"), 0);
        // A post nobody confirmed is never sent.
        let draft = social::create(
            &e2.conn,
            &NewPost {
                profile: "dev",
                created_by: "agent:x",
                mode: "as_written",
                brief: None,
                source_ref: None,
                persona_version: None,
                texts: vec![(LINKEDIN.into(), None, "no".into())],
                media: vec![],
                targets: vec![(LINKEDIN.into(), "PUBLIC".into())],
            },
            1,
        )
        .unwrap();
        assert_eq!(
            run(&e2.conn, &ctx(&e2, &s.base), draft, LINKEDIN, 3),
            Step::Done
        );
        assert_eq!(posts.load(Ordering::SeqCst), 0);
    }
}
