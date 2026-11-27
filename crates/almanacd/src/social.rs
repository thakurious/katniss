//! Social publishing inside the daemon (A15; LinkedIn only for now, D26 amendment 2): connecting the account, writing
//! a post as a pending action (A12) that shows exactly what will go out, the publish job that runs after the
//! person's ↵, the answers to "Did it post?", and the reminder before LinkedIn's 60-day sign-in ends.
//!
//! Nothing here posts by itself: a post leaves only through `connectors::confirm` on its pending action (the person's
//! ↵ or typed yes), which checks the action's digest against the post and queues one job per platform. Agents can't
//! call any of these ops (`agent.rs`).

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use almanac_connect::linkedin::{self, LinkedIn};
use almanac_connect::publish::{self, Ctx, Step};
use almanac_connect::secrets::{self, Secrets};
use almanac_connect::Error as ConnectError;
use almanac_core::config::Config;
use almanac_core::integrations as integ;
use almanac_core::jobs::{self, Lane, Needs, NewJob};
use almanac_core::paths::Paths;
use almanac_core::proto::Code;
use almanac_core::settings;
use almanac_core::social::{self, LINKEDIN};
use rusqlite::{params, Connection};
use serde_json::{json, Map, Value};

use crate::ops::OpResult;
use crate::runner::{Handler, Outcome, RunCtx};
use crate::state::{now, Daemon};

pub const JOB_KIND: &str = "social-publish";
/// The Inbox reminds about LinkedIn's sign-in this long before it ends.
const EXPIRY_WARN_SECS: i64 = 7 * 86_400;

fn internal(e: impl std::fmt::Display) -> (Code, String) {
    (Code::Internal, e.to_string())
}

fn bad(m: impl Into<String>) -> (Code, String) {
    (Code::BadRequest, m.into())
}

fn config(d: &Daemon) -> Config {
    settings::load(&d.paths).unwrap_or_else(|_| d.live_config())
}

fn open_db(d: &Daemon) -> Result<Connection, (Code, String)> {
    almanac_core::db::open(&d.paths.db_file()).map_err(internal)
}

pub fn secrets_of(d: &Daemon, cfg: &Config) -> Box<dyn Secrets> {
    secrets_at(&d.paths, cfg)
}

fn secrets_at(paths: &Paths, cfg: &Config) -> Box<dyn Secrets> {
    secrets::from_config(&cfg.social.secrets, &paths.config_dir)
}

fn str_of<'a>(p: &'a Map<String, Value>, k: &str) -> Option<&'a str> {
    p.get(k)
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
}

fn platform_of(p: &Map<String, Value>) -> Result<String, (Code, String)> {
    let pl = str_of(p, "platform").unwrap_or(LINKEDIN).to_lowercase();
    if !social::PLATFORMS.contains(&pl.as_str()) {
        return Err(bad(format!(
            "{pl} isn't supported yet: LinkedIn only for now"
        )));
    }
    Ok(pl)
}

fn post_id(p: &Map<String, Value>) -> Result<i64, (Code, String)> {
    p.get("post")
        .and_then(Value::as_i64)
        .ok_or_else(|| bad("\"post\" is required"))
}

// ---- the account ----------------------------------------------------------------------------------------------

fn account_json(d: &Daemon, conn: &Connection, cfg: &Config, platform: &str) -> Value {
    let s = secrets_of(d, cfg);
    let profile = &cfg.social.default_profile;
    let app = linkedin::load_app(s.as_ref()).is_ok();
    let token = linkedin::load_token(s.as_ref());
    let acc = social::account(conn, platform, profile).ok().flatten();
    let t = now();
    let expires_at = token.as_ref().map(|t| t.expires_at);
    let state = match (&token, &acc) {
        (None, _) if !app => "needs_app",
        (None, _) => "not_connected",
        (Some(tok), _) if tok.expires_at <= t => "expired",
        (Some(_), Some(a)) if a.status != "connected" => a.status.as_str(),
        (Some(_), _) => "connected",
    };
    json!({
        "platform": platform, "name": social::platform_name(platform), "profile": profile,
        "state": state, "app_stored": app,
        "account": acc.as_ref().and_then(|a| a.name.clone()),
        "account_id": acc.as_ref().and_then(|a| a.account_id.clone()),
        "expires_at": expires_at,
        "days_left": expires_at.map(|e| (e - t).max(0) / 86_400),
        "error": acc.as_ref().and_then(|a| a.error.clone()),
        "redirect": linkedin::redirect_uri(cfg.social.oauth_port),
        "version": cfg.social.linkedin.version,
    })
}

/// `social_status {}`: each platform's account, the posts waiting and with problems, the public projects.
pub fn status(d: &Daemon) -> OpResult {
    let cfg = config(d);
    let conn = d.db();
    let count = |sql: &str| -> i64 { conn.query_row(sql, [], |r| r.get(0)).unwrap_or(0) };
    Ok(json!({
        "profile": cfg.social.default_profile,
        "accounts": social::PLATFORMS.iter().map(|p| account_json(d, &conn, &cfg, p)).collect::<Vec<_>>(),
        "waiting": count("SELECT count(*) FROM posts WHERE state='waiting'"),
        "sending": count("SELECT count(*) FROM posts WHERE state='sending'"),
        "problems": count("SELECT count(*) FROM posts WHERE state IN ('failed','partial','unknown')"),
        "posted": count("SELECT count(*) FROM posts WHERE state='posted'"),
        "public_projects": count("SELECT count(*) FROM projects WHERE public=1 AND excluded=0"),
    }))
}

/// `social_app {platform, client_id, client_secret}`: stores the app's credentials in the keyring.
pub fn store_app(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    platform_of(p)?;
    let (Some(id), Some(secret)) = (str_of(p, "client_id"), str_of(p, "client_secret")) else {
        return Err(bad("\"client_id\" and \"client_secret\" are required"));
    };
    let cfg = config(d);
    let s = secrets_of(d, &cfg);
    linkedin::store_app(
        s.as_ref(),
        &linkedin::App {
            client_id: id.trim().into(),
            client_secret: secret.trim().into(),
        },
    )
    .map_err(|e| bad(e.to_string()))?;
    Ok(json!({"platform": LINKEDIN, "app_stored": true}))
}

/// Reads who the token belongs to and keeps it (after a sign-in, and when the account row is missing).
fn refresh_account(paths: &Paths, cfg: &Config, conn: &Connection) -> Result<Value, ConnectError> {
    let s = secrets_at(paths, cfg);
    let t = now();
    let token = linkedin::usable_token(s.as_ref(), t)?;
    let li = LinkedIn::new(
        &cfg.social.linkedin.api_base,
        &cfg.social.linkedin.version,
        &token.access_token,
    );
    let (urn, name) = li.me()?;
    social::save_account(
        conn,
        &social::Account {
            platform: LINKEDIN.into(),
            profile: cfg.social.default_profile.clone(),
            account_id: Some(urn.clone()),
            name: Some(name.clone()),
            token_expires_at: Some(token.expires_at),
            status: "connected".into(),
            error: None,
            updated_at: t,
        },
    )
    .map_err(|e| ConnectError::Other(e.to_string()))?;
    // A new sign-in answers the old reminders.
    let _ = conn.execute(
        "UPDATE inbox SET state='done', resolved_at=?1 WHERE kind='social_expiry' AND state='open'",
        [t],
    );
    Ok(
        json!({"platform": LINKEDIN, "account": name, "account_id": urn, "expires_at": token.expires_at}),
    )
}

/// `social_refresh {platform}`: asks LinkedIn who the stored token belongs to (the CLI calls it after signing in).
pub fn refresh(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    platform_of(p)?;
    let cfg = config(d);
    let conn = open_db(d)?;
    refresh_account(&d.paths, &cfg, &conn).map_err(|e| bad(e.to_string()))
}

fn open_browser(url: &str) {
    let _ = std::process::Command::new("xdg-open")
        .arg(url)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

/// `social_connect {platform}`: opens the browser for the sign-in on a background thread; Settings shows the account
/// once it is done. Needs the app's client id and secret first (`social_app`).
pub fn connect(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    platform_of(p)?;
    let cfg = config(d);
    let s = secrets_of(d, &cfg);
    let app = linkedin::load_app(s.as_ref()).map_err(|e| bad(e.to_string()))?;
    let paths = d.paths.clone();
    let redirect = linkedin::redirect_uri(cfg.social.oauth_port);
    std::thread::spawn(move || {
        let s = secrets_at(&paths, &cfg);
        match linkedin::login(
            &cfg.social.linkedin.oauth_base,
            &app,
            cfg.social.oauth_port,
            s.as_ref(),
            &open_browser,
            Duration::from_secs(300),
            now(),
        ) {
            Ok(_) => match almanac_core::db::open(&paths.db_file())
                .map_err(|e| e.to_string())
                .and_then(|c| refresh_account(&paths, &cfg, &c).map_err(|e| e.to_string()))
            {
                Ok(_) => eprintln!("almanacd: LinkedIn: connected"),
                Err(e) => {
                    eprintln!("almanacd: LinkedIn: signed in, but reading the account failed: {e}")
                }
            },
            Err(e) => eprintln!("almanacd: LinkedIn sign-in failed: {e}"),
        }
    });
    Ok(json!({"started": true, "platform": LINKEDIN, "redirect": redirect}))
}

/// `social_disconnect {platform, forget_app?}`: removes the token (and the app's credentials with `forget_app`). The
/// app's access is revoked on LinkedIn's side under Settings → Data privacy → Permitted services.
pub fn disconnect(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    platform_of(p)?;
    let cfg = config(d);
    let s = secrets_of(d, &cfg);
    s.clear(secrets::LI_TOKEN);
    let forget_app = p
        .get("forget_app")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if forget_app {
        s.clear(secrets::LI_CLIENT_ID);
        s.clear(secrets::LI_CLIENT_SECRET);
    }
    let conn = d.db();
    social::forget_account(&conn, LINKEDIN, &cfg.social.default_profile).map_err(internal)?;
    Ok(
        json!({"platform": LINKEDIN, "disconnected": true, "forgot_app": forget_app,
              "revoke": "https://www.linkedin.com/mypreferences/d/permitted-services"}),
    )
}

// ---- public projects (D27) -----------------------------------------------------------------------------------

/// `social_projects {}`: every project with its public switch, most recently active first.
pub fn projects(d: &Daemon) -> OpResult {
    let conn = d.db();
    let list = social::projects(&conn).map_err(internal)?;
    Ok(json!({"projects": list}))
}

/// `social_project_public {project, on}`: `project` is an id, key or name.
pub fn project_public(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let on = p
        .get("on")
        .and_then(Value::as_bool)
        .ok_or_else(|| bad("\"on\" (true or false) is required"))?;
    let conn = d.db();
    let id = match p.get("project") {
        Some(Value::Number(n)) => n.as_i64().ok_or_else(|| bad("bad project id"))?,
        Some(Value::String(sel)) => {
            match almanac_core::store::find_project(&conn, sel).map_err(internal)? {
                Ok(id) => id,
                Err(almanac_core::store::FindError::NotFound) => {
                    return Err((Code::NotFound, format!("no project matches {sel:?}")))
                }
                Err(almanac_core::store::FindError::Ambiguous(k)) => {
                    return Err(bad(format!(
                        "{sel:?} matches several projects ({}); use the key",
                        k.join(", ")
                    )))
                }
            }
        }
        _ => return Err(bad("\"project\" is required")),
    };
    social::set_public(&conn, id, on).map_err(|e| bad(e.to_string()))?;
    let list = social::projects(&conn).map_err(internal)?;
    let it = list.into_iter().find(|x| x.id == id);
    Ok(json!({"project": it}))
}

// ---- posts ----------------------------------------------------------------------------------------------------

fn leak_ctx(conn: &Connection, cfg: &Config) -> social::LeakContext {
    let mut me = Vec::new();
    if let Ok(Some(a)) = social::account(conn, LINKEDIN, &cfg.social.default_profile) {
        me.extend(a.name);
    }
    let home = std::env::var("HOME").unwrap_or_default();
    social::leak_context(conn, me, cfg.social.private_hosts.clone(), home).unwrap_or_default()
}

/// Runs every check on a post and stores them per platform (media checks go with each platform's text).
fn recheck(conn: &Connection, cfg: &Config, id: i64) -> Result<social::Full, (Code, String)> {
    let full = social::get(conn, id).map_err(internal)?;
    let ctx = leak_ctx(conn, cfg);
    let infos: Vec<social::MediaInfo> = full
        .media
        .iter()
        .map(|m| social::MediaInfo {
            path: m.path.clone(),
            sha256: m.sha256.clone(),
            bytes: m.bytes as u64,
            kind: m.kind.clone(),
            mime: m.mime.clone(),
            width: m.width.map(|x| x as u32),
            height: m.height.map(|x| x as u32),
            duration_ms: m.duration_ms,
            video_codec: None,
        })
        .collect();
    let alts: Vec<Option<String>> = full.media.iter().map(|m| m.alt.clone()).collect();
    for t in &full.texts {
        let mut checks = social::check_text(&t.platform, &t.text, &ctx);
        if t.platform == LINKEDIN {
            checks.extend(social::check_media_linkedin(&infos, &alts));
        }
        social::set_checks(conn, id, &t.platform, &checks).map_err(internal)?;
    }
    social::get(conn, id).map_err(internal)
}

fn who(conn: &Connection, cfg: &Config) -> Option<String> {
    social::account(conn, LINKEDIN, &cfg.social.default_profile)
        .ok()
        .flatten()
        .and_then(|a| a.name)
}

fn title_of(full: &social::Full) -> String {
    let first = social::summary(full)["first_line"]
        .as_str()
        .unwrap_or("")
        .to_string();
    let short: String = first.chars().take(60).collect();
    let platforms: Vec<&str> = full
        .targets
        .iter()
        .map(|t| social::platform_name(&t.platform))
        .collect();
    format!(
        "{} post: {}{}",
        platforms.join(" and "),
        short,
        if first.chars().count() > 60 {
            "…"
        } else {
            ""
        }
    )
}

fn post_json(d: &Daemon, conn: &Connection, cfg: &Config, full: &social::Full) -> Value {
    let frames: Vec<Value> = full
        .media
        .iter()
        .filter(|m| m.kind == "video")
        .filter_map(|m| {
            poster(d, &m.sha256, Path::new(&m.path)).map(|f| json!({"ord": m.ord, "file": f}))
        })
        .collect();
    json!({
        "frames": frames,
        "post": full.post.id, "action": full.post.action_id, "state": full.post.state,
        "preview": social::preview_markdown(full, who(conn, cfg).as_deref()),
        "blocked": full.blocking().iter().map(|c| c.message.clone()).collect::<Vec<_>>(),
        "full": full.to_json(), "summary": social::summary(full),
        "digest": social::digest(full),
    })
}

/// `post_create {text, platforms?, visibility?, media?: [{path, alt?}], mode?, brief?, created_by?}`: a post that
/// waits for ↵, with every check run. Its pending action carries the digest of exactly what the preview shows.
pub fn create(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let cfg = config(d);
    let text = p
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let mode = str_of(p, "mode").unwrap_or("as_written");
    let platforms: Vec<String> = match p.get("platforms") {
        Some(Value::Array(a)) => a
            .iter()
            .filter_map(Value::as_str)
            .map(|s| s.to_lowercase())
            .collect(),
        _ => vec![LINKEDIN.to_string()],
    };
    let visibility = str_of(p, "visibility")
        .unwrap_or(&cfg.social.linkedin.visibility)
        .to_uppercase();
    let mut media = Vec::new();
    for m in p
        .get("media")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let path = m
            .get("path")
            .and_then(Value::as_str)
            .or_else(|| m.as_str())
            .ok_or_else(|| bad("each media item needs a path"))?;
        let expanded = d.paths.expand(path);
        let info = almanac_connect::media::inspect(&expanded).map_err(bad)?;
        let alt = m.get("alt").and_then(Value::as_str).map(str::to_string);
        media.push((info, alt));
    }
    let created_by = str_of(p, "created_by").unwrap_or("human");
    let conn = open_db(d)?;
    let id = social::create(
        &conn,
        &social::NewPost {
            profile: &cfg.social.default_profile,
            created_by,
            mode,
            brief: str_of(p, "brief"),
            source_ref: str_of(p, "source_ref"),
            persona_version: str_of(p, "persona_version"),
            texts: platforms
                .iter()
                .map(|pl| {
                    (
                        pl.clone(),
                        p.get("draft").and_then(Value::as_str).map(str::to_string),
                        text.clone(),
                    )
                })
                .collect(),
            media,
            targets: platforms
                .iter()
                .map(|pl| (pl.clone(), visibility.clone()))
                .collect(),
        },
        now(),
    )
    .map_err(|e| bad(e.to_string()))?;
    let full = recheck(&conn, &cfg, id)?;
    let preview = social::preview_markdown(&full, who(&conn, &cfg).as_deref());
    let (action, _) = integ::propose(
        &conn,
        &integ::NewPending {
            integration: "social",
            kind: "post",
            title: &title_of(&full),
            preview: &preview,
            payload: json!({"post": id, "digest": social::digest(&full)}),
            created_by,
            todo_id: None,
            dedupe: None,
        },
        now(),
    )
    .map_err(internal)?;
    social::set_action(&conn, id, action).map_err(internal)?;
    if let Ok(a) = integ::get(&conn, action) {
        let _ = integ::mirror_to_inbox(&conn, &a, now());
    }
    let full = social::get(&conn, id).map_err(internal)?;
    Ok(post_json(d, &conn, &cfg, &full))
}

/// `post_edit {post, platform?, text}`: the person changed the text in the preview; the checks, the preview and the
/// action's digest follow.
pub fn edit(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let cfg = config(d);
    let id = post_id(p)?;
    let platform = platform_of(p)?;
    let text = p
        .get("text")
        .and_then(Value::as_str)
        .ok_or_else(|| bad("\"text\" is required"))?;
    let conn = open_db(d)?;
    social::set_text(&conn, id, &platform, text, now()).map_err(|e| bad(e.to_string()))?;
    let full = recheck(&conn, &cfg, id)?;
    if let Some(action) = full.post.action_id {
        let preview = social::preview_markdown(&full, who(&conn, &cfg).as_deref());
        integ::replace_pending(
            &conn,
            action,
            &title_of(&full),
            &preview,
            &json!({"post": id, "digest": social::digest(&full)}),
        )
        .map_err(|e| bad(e.to_string()))?;
    }
    Ok(post_json(d, &conn, &cfg, &full))
}

/// `post_get {post}`.
pub fn get(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let cfg = config(d);
    let conn = d.db();
    let full = social::get(&conn, post_id(p)?).map_err(|e| (Code::NotFound, e.to_string()))?;
    Ok(post_json(d, &conn, &cfg, &full))
}

/// `post_list {scope?: waiting|sent|problems|all, limit?}`.
pub fn list(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let conn = d.db();
    let states: &[&str] = match str_of(p, "scope").unwrap_or("all") {
        "waiting" => &["waiting"],
        "sent" => &["posted", "sending", "deleted"],
        "problems" => &["failed", "partial", "unknown"],
        _ => &[],
    };
    let limit = p
        .get("limit")
        .and_then(Value::as_i64)
        .unwrap_or(100)
        .clamp(1, 500);
    let list = social::list(&conn, states, limit).map_err(internal)?;
    Ok(json!({"posts": list.iter().map(social::summary).collect::<Vec<_>>()}))
}

pub fn enqueue(
    conn: &Connection,
    post: i64,
    platform: &str,
    generation: i64,
    t: i64,
) -> rusqlite::Result<()> {
    jobs::enqueue(
        conn,
        &NewJob {
            kind: JOB_KIND.into(),
            key: format!("{JOB_KIND}:{post}:{platform}:{generation}"),
            payload: json!({"post": post, "platform": platform}),
            lane: Lane::Io,
            priority: 20,
            needs: Needs {
                network: true,
                ..Needs::default()
            },
            run_at: t,
        },
        t,
    )?;
    Ok(())
}

/// The person confirmed the post's pending action (`connectors::confirm`): the post must still be exactly what the
/// preview showed and pass its blocking checks; then one publish job per platform is queued.
pub fn send(conn: &Connection, c: &integ::Confirmed) -> Result<Value, String> {
    let id = c.action.payload["post"]
        .as_i64()
        .ok_or("the action names no post")?;
    let full = social::get(conn, id).map_err(|e| e.to_string())?;
    if c.action.payload["digest"].as_str() != Some(social::digest(&full).as_str()) {
        return Err("the post changed since this preview: look at it again before sending".into());
    }
    let blocked = full.blocking();
    if !blocked.is_empty() {
        return Err(format!(
            "can't send: {}",
            blocked
                .iter()
                .map(|c| c.message.as_str())
                .collect::<Vec<_>>()
                .join("; ")
        ));
    }
    let t = now();
    let targets = social::queue(conn, id, t).map_err(|e| e.to_string())?;
    for (platform, generation) in &targets {
        enqueue(conn, id, platform, *generation, t).map_err(|e| e.to_string())?;
    }
    Ok(json!({"post": id, "queued": targets.iter().map(|(p, _)| p).collect::<Vec<_>>()}))
}

/// A discarded pending action discards its post.
pub fn discarded(conn: &Connection, action: &integ::Pending) {
    if action.integration == "social" {
        if let Some(id) = action.payload["post"].as_i64() {
            let _ = social::discard(conn, id, now());
        }
    }
}

/// `post_retry {post, platform?}`: failed or unknown targets go out again as previewed (uploads are reused).
pub fn retry(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let id = post_id(p)?;
    let conn = open_db(d)?;
    let full = social::get(&conn, id).map_err(|e| (Code::NotFound, e.to_string()))?;
    let only = str_of(p, "platform");
    let t = now();
    let mut queued = Vec::new();
    for target in &full.targets {
        if only.is_some_and(|o| o != target.platform)
            || !["failed", "unknown"].contains(&target.state.as_str())
        {
            continue;
        }
        let generation =
            social::requeue(&conn, id, &target.platform, t).map_err(|e| bad(e.to_string()))?;
        enqueue(&conn, id, &target.platform, generation, t).map_err(internal)?;
        queued.push(target.platform.clone());
    }
    if queued.is_empty() {
        return Err(bad("nothing to retry: no failed or unknown platform"));
    }
    Ok(json!({"post": id, "queued": queued}))
}

/// `post_resolve {post, platform?, answer: posted|send_again, url?}`: the answer to "Did it post?".
pub fn resolve(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let id = post_id(p)?;
    let platform = platform_of(p)?;
    let answer = str_of(p, "answer").ok_or_else(|| bad("\"answer\" is posted or send_again"))?;
    let conn = open_db(d)?;
    let t = now();
    let generation =
        publish::resolve_unknown(&conn, id, &platform, answer, str_of(p, "url"), t).map_err(bad)?;
    if let Some(g) = generation {
        enqueue(&conn, id, &platform, g, t).map_err(internal)?;
    }
    let _ = conn.execute(
        "UPDATE inbox SET state='done', resolved_at=?2 WHERE kind='social_unknown' AND key LIKE ?1 AND state='open'",
        params![format!("post:{id}:{platform}:unknown:%"), t],
    );
    Ok(json!({"post": id, "answer": answer}))
}

/// `post_delete {post}`: deletes the post from each platform it went to (the caller asked the person first: it
/// removes something public). The row stays, marked `deleted`.
pub fn delete(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let cfg = config(d);
    let id = post_id(p)?;
    let conn = open_db(d)?;
    let full = social::get(&conn, id).map_err(|e| (Code::NotFound, e.to_string()))?;
    let s = secrets_of(d, &cfg);
    let mut deleted = Vec::new();
    for t in &full.targets {
        let Some(urn) = t.remote_id.as_deref().filter(|_| t.state == "posted") else {
            continue;
        };
        let token = linkedin::usable_token(s.as_ref(), now()).map_err(|e| bad(e.to_string()))?;
        LinkedIn::new(
            &cfg.social.linkedin.api_base,
            &cfg.social.linkedin.version,
            &token.access_token,
        )
        .delete_post(urn)
        .map_err(|e| bad(e.to_string()))?;
        social::move_target(
            &conn,
            id,
            &t.platform,
            &social::Move {
                state: "deleted",
                error: None,
                remote_id: None,
                url: None,
            },
            now(),
        )
        .map_err(internal)?;
        deleted.push(t.platform.clone());
    }
    if deleted.is_empty() {
        return Err(bad("nothing to delete: this post isn't on any platform"));
    }
    Ok(json!({"post": id, "deleted": deleted}))
}

/// The Inbox buttons of the social items. `None` when the item isn't one of them.
pub fn resolve_inbox(
    d: &Daemon,
    kind: &str,
    key: &str,
    action: &str,
) -> Option<Result<String, (Code, String)>> {
    if !kind.starts_with("social_") || action == "dismiss" {
        return None;
    }
    let mut parts = key.split(':');
    let r = match (
        kind,
        parts.next(),
        parts.next().and_then(|x| x.parse::<i64>().ok()),
        parts.next(),
    ) {
        ("social_unknown", Some("post"), Some(id), Some(platform)) => {
            let mut p = Map::new();
            p.insert("post".into(), json!(id));
            p.insert("platform".into(), json!(platform));
            p.insert("answer".into(), json!(action));
            resolve(d, &p).map(|_| {
                if action == "posted" {
                    "marked as posted".to_string()
                } else {
                    "sending it again".to_string()
                }
            })
        }
        ("social_failed", Some("post"), Some(id), Some(platform)) if action == "retry" => {
            let mut p = Map::new();
            p.insert("post".into(), json!(id));
            p.insert("platform".into(), json!(platform));
            retry(d, &p).map(|_| "sending it again".to_string())
        }
        ("social_expiry", _, _, _) if action == "reconnect" => {
            let mut p = Map::new();
            p.insert("platform".into(), json!(LINKEDIN));
            connect(d, &p).map(|_| "a LinkedIn sign-in opened in the browser".to_string())
        }
        _ => Err(bad(format!(
            "{action:?} isn't supported for {kind:?} items"
        ))),
    };
    Some(r)
}

/// Every hour: a reminder 7 days before LinkedIn's sign-in ends (one per token, not one per day).
pub fn tick(d: &Daemon) {
    let cfg = config(d);
    let s = secrets_of(d, &cfg);
    let Some(token) = linkedin::load_token(s.as_ref()) else {
        return;
    };
    let t = now();
    if token.expires_at - t > EXPIRY_WARN_SECS {
        return;
    }
    let conn = d.db();
    let when = d
        .clock
        .day_of(token.expires_at)
        .format("%a %-d %b")
        .to_string();
    let (title, body) = if token.expires_at <= t {
        (
            "LinkedIn sign-in ended".to_string(),
            "LinkedIn's sign-ins last 60 days. Reconnect to post again (one browser round trip)."
                .to_string(),
        )
    } else {
        (
            format!("LinkedIn sign-in ends {when}"),
            "LinkedIn's sign-ins last 60 days and can't be renewed in the background. Reconnect before then: one \
             browser round trip, usually without typing anything."
                .to_string(),
        )
    };
    let _ = publish::inbox(
        &conn,
        "social_expiry",
        &format!("social:linkedin:expiry:{}", token.expires_at),
        &title,
        &body,
        &["reconnect", "dismiss"],
        t,
    );
}

pub fn spawn(d: Arc<Daemon>) {
    std::thread::spawn(move || loop {
        tick(&d);
        std::thread::sleep(Duration::from_secs(3600));
    });
}

fn notify(title: &str, body: &str) {
    let _ = std::process::Command::new("notify-send")
        .args(["-a", "Almanac", "-i", "send", "-u", "normal", title, body])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
}

// ---- the publish job ------------------------------------------------------------------------------------------

pub struct SocialHandler {
    pub d: Arc<Daemon>,
    /// Desktop notifications when a post lands or fails (off in tests).
    pub notify: bool,
}

impl Handler for SocialHandler {
    fn handles(&self, kind: &str) -> bool {
        kind == JOB_KIND
    }

    fn run(&self, job: &jobs::Job, _ctx: &RunCtx<'_>) -> Result<Outcome, String> {
        let (Some(post), Some(platform)) = (
            job.payload["post"].as_i64(),
            job.payload["platform"].as_str(),
        ) else {
            return Ok(Outcome::Done);
        };
        let cfg = config(&self.d);
        let s = secrets_of(&self.d, &cfg);
        let conn = almanac_core::db::open(&self.d.paths.db_file()).map_err(|e| e.to_string())?;
        let ctx = Ctx {
            secrets: s.as_ref(),
            api_base: &cfg.social.linkedin.api_base,
            version: &cfg.social.linkedin.version,
            last_attempt: job.attempts >= jobs::MAX_ATTEMPTS,
        };
        let step = publish::run(&conn, &ctx, post, platform, now());
        if step == Step::Done && self.notify {
            if let Ok(full) = social::get(&conn, post) {
                if let Some(t) = full.target(platform) {
                    let name = social::platform_name(platform);
                    match t.state.as_str() {
                        "posted" => {
                            notify(&format!("Posted to {name}"), t.url.as_deref().unwrap_or(""))
                        }
                        "failed" => notify(
                            &format!("{name} post not sent"),
                            t.error.as_deref().unwrap_or(""),
                        ),
                        "unknown" => notify(
                            &format!("Did your {name} post go out?"),
                            "Almanac asks in the Inbox",
                        ),
                        _ => {}
                    }
                }
            }
        }
        match step {
            Step::Done => Ok(Outcome::Done),
            Step::Again(secs) => Ok(Outcome::Again(now() + secs)),
            Step::Retry(why) => Err(why),
        }
    }
}

/// The path of a still frame for a video in a post's preview, made once under the cache.
pub fn poster(d: &Daemon, sha256: &str, video: &Path) -> Option<std::path::PathBuf> {
    let out = d
        .paths
        .cache_dir
        .join("social")
        .join(format!("{}.png", &sha256[..16.min(sha256.len())]));
    if out.exists() || almanac_connect::media::poster_frame(video, &out).is_ok() {
        Some(out)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use almanac_connect::fake::{Reply, Server};
    use chrono::NaiveTime;
    use std::sync::atomic::AtomicBool;

    fn daemon(name: &str, config_toml: &str) -> Arc<Daemon> {
        let root =
            std::env::temp_dir().join(format!("almanacd-social-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let paths = Paths::under(&root);
        std::fs::create_dir_all(&paths.config_dir).unwrap();
        std::fs::create_dir_all(&paths.data_dir).unwrap();
        std::fs::write(paths.config_file(), config_toml).unwrap();
        let conn = almanac_core::db::open(&paths.db_file()).unwrap();
        Arc::new(Daemon::new(
            paths,
            Config::default(),
            almanac_core::day::DayClock::new(
                chrono_tz::Asia::Kolkata,
                NaiveTime::from_hms_opt(4, 0, 0).unwrap(),
            ),
            conn,
        ))
    }

    fn obj(v: Value) -> Map<String, Value> {
        v.as_object().unwrap().clone()
    }

    fn fake_linkedin() -> Server {
        Server::start_full(|m, p, _| {
            let ok = |b: &str| Reply {
                status: 200,
                body: b.into(),
                headers: vec![],
            };
            match (m, p.split('?').next().unwrap_or("")) {
                ("GET", "/v2/userinfo") => ok(r#"{"sub":"P1","name":"Test Person"}"#),
                ("POST", "/rest/posts") => Reply {
                    status: 201,
                    body: String::new(),
                    headers: vec![("x-restli-id".into(), "urn:li:share:42".into())],
                },
                ("DELETE", _) => Reply {
                    status: 204,
                    body: String::new(),
                    headers: vec![],
                },
                _ => Reply {
                    status: 404,
                    body: "{}".into(),
                    headers: vec![],
                },
            }
        })
    }

    fn connected(name: &str, fake: &Server) -> Arc<Daemon> {
        let d = daemon(
            name,
            &format!("[social]\nsecrets = \"file\"\n[social.linkedin]\napi_base = \"{}\"\nvisibility = \"CONNECTIONS\"\n", fake.base),
        );
        let cfg = config(&d);
        let s = secrets_of(&d, &cfg);
        linkedin::store_app(
            s.as_ref(),
            &linkedin::App {
                client_id: "cid".into(),
                client_secret: "sec".into(),
            },
        )
        .unwrap();
        linkedin::store_token(
            s.as_ref(),
            &linkedin::Token {
                access_token: "tok".into(),
                expires_at: now() + 30 * 86_400,
            },
        )
        .unwrap();
        d
    }

    fn run_jobs(d: &Arc<Daemon>) -> usize {
        let h = SocialHandler {
            d: d.clone(),
            notify: false,
        };
        let stop = AtomicBool::new(false);
        let mut ran = 0;
        loop {
            let job = {
                let mut conn = d.db();
                jobs::claim_where(
                    &mut conn,
                    Lane::Io,
                    &jobs::Conditions {
                        online: true,
                        on_ac: true,
                        battery_pct: 100,
                        idle: true,
                        trowel: true,
                    },
                    now() + 1,
                    &|k| k == JOB_KIND,
                )
                .unwrap()
            };
            let Some(job) = job else { return ran };
            ran += 1;
            let out = h.run(&job, &RunCtx { stop: &stop });
            let conn = d.db();
            match out {
                Ok(_) => jobs::complete(&conn, job.id, now()).unwrap(),
                Err(e) => panic!("job failed: {e}"),
            }
        }
    }

    #[test]
    fn a_post_waits_for_enter_then_goes_out_once_and_twice_sends_once() {
        let fake = fake_linkedin();
        let d = connected("flow", &fake);
        let st = status(&d).unwrap();
        assert_eq!(st["accounts"][0]["state"], "connected");
        assert_eq!(st["accounts"][0]["days_left"], 30);
        let r = create(&d, &obj(json!({"text": "Shipped the recorder (finally)"}))).unwrap();
        let (post, action) = (r["post"].as_i64().unwrap(), r["action"].as_i64().unwrap());
        assert_eq!(r["state"], "waiting");
        assert!(r["preview"]
            .as_str()
            .unwrap()
            .contains("> Shipped the recorder (finally)"));
        assert!(r["preview"].as_str().unwrap().contains("Connections only"));
        // Nothing happened yet: no job, no request.
        assert_eq!(run_jobs(&d), 0);
        assert_eq!(fake.count("POST /rest/posts"), 0);
        // The person edits the preview; the action's digest follows the text.
        let e = edit(
            &d,
            &obj(json!({"post": post, "text": "Shipped the recorder."})),
        )
        .unwrap();
        assert_eq!(
            e["digest"],
            integ::get(&d.db(), action).unwrap().payload["digest"]
        );
        // ↵, twice.
        let sent = crate::connectors::confirm(&d, action).unwrap();
        assert_eq!(sent["state"], "sent", "{sent}");
        assert!(crate::connectors::confirm(&d, action).is_err());
        assert_eq!(run_jobs(&d), 1);
        assert_eq!(run_jobs(&d), 0);
        assert_eq!(fake.count("POST /rest/posts"), 1);
        let g = get(&d, &obj(json!({"post": post}))).unwrap();
        assert_eq!(g["state"], "posted");
        assert_eq!(
            g["full"]["targets"][0]["url"],
            "https://www.linkedin.com/feed/update/urn:li:share:42/"
        );
        let body: Value = serde_json::from_str(
            &fake
                .requests()
                .into_iter()
                .find(|r| r.line == "POST /rest/posts")
                .unwrap()
                .body,
        )
        .unwrap();
        assert_eq!(body["commentary"], "Shipped the recorder.");
        assert_eq!(body["visibility"], "CONNECTIONS");
        let sent_list = list(&d, &obj(json!({"scope": "sent"}))).unwrap();
        assert_eq!(sent_list["posts"].as_array().unwrap().len(), 1);
        // Deleting removes it from LinkedIn and keeps the row.
        delete(&d, &obj(json!({"post": post}))).unwrap();
        assert_eq!(fake.count("DELETE /rest/posts/urn%3Ali%3Ashare%3A42"), 1);
        assert_eq!(
            get(&d, &obj(json!({"post": post}))).unwrap()["state"],
            "deleted"
        );
    }

    #[test]
    fn a_blocked_or_changed_post_is_not_sent_and_a_discarded_one_is_gone() {
        let fake = fake_linkedin();
        let d = connected("blocked", &fake);
        let r = create(
            &d,
            &obj(json!({"text": "token ghp_0123456789abcdefABCDEF0123456789abcd"})),
        )
        .unwrap();
        assert!(!r["blocked"].as_array().unwrap().is_empty());
        let out = crate::connectors::confirm(&d, r["action"].as_i64().unwrap()).unwrap();
        assert!(
            out["error"].as_str().unwrap().contains("can't send"),
            "{out}"
        );
        assert_eq!(run_jobs(&d), 0);
        // A post changed behind the preview's back (not through post_edit) is refused.
        let r = create(&d, &obj(json!({"text": "fine"}))).unwrap();
        d.db()
            .execute(
                "UPDATE post_texts SET final='sneaky' WHERE post_id=?1",
                [r["post"].as_i64().unwrap()],
            )
            .unwrap();
        let out = crate::connectors::confirm(&d, r["action"].as_i64().unwrap()).unwrap();
        assert!(
            out["error"]
                .as_str()
                .unwrap()
                .contains("changed since this preview"),
            "{out}"
        );
        let r = create(&d, &obj(json!({"text": "bye"}))).unwrap();
        crate::connectors::discard(&d, r["action"].as_i64().unwrap()).unwrap();
        assert_eq!(
            get(&d, &obj(json!({"post": r["post"]}))).unwrap()["state"],
            "discarded"
        );
        assert_eq!(fake.count("POST /rest/posts"), 0);
    }

    #[test]
    fn not_connected_says_so_and_the_expiry_reminder_comes_once() {
        let d = daemon("none", "[social]\nsecrets = \"file\"\n");
        let st = status(&d).unwrap();
        assert_eq!(st["accounts"][0]["state"], "needs_app");
        assert!(connect(&d, &obj(json!({"platform": "linkedin"})))
            .unwrap_err()
            .1
            .contains("client id"));
        assert!(
            create(&d, &obj(json!({"text": "x", "platforms": ["x"]}))).is_err(),
            "X isn't built"
        );
        let cfg = config(&d);
        let s = secrets_of(&d, &cfg);
        linkedin::store_token(
            s.as_ref(),
            &linkedin::Token {
                access_token: "t".into(),
                expires_at: now() + 3 * 86_400,
            },
        )
        .unwrap();
        tick(&d);
        tick(&d);
        let n: i64 = d
            .db()
            .query_row(
                "SELECT count(*) FROM inbox WHERE kind='social_expiry' AND state='open'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 1);
        // Disconnecting removes the token.
        disconnect(&d, &obj(json!({"platform": "linkedin"}))).unwrap();
        assert!(linkedin::load_token(s.as_ref()).is_none());
    }

    #[test]
    fn public_projects_are_switched_by_key_or_name() {
        let d = daemon("projects", "");
        d.db()
            .execute_batch("INSERT INTO projects(id, key, name, created_at) VALUES(1,'github.com/me/almanac','almanac',0)")
            .unwrap();
        let r = project_public(&d, &obj(json!({"project": "almanac", "on": true}))).unwrap();
        assert_eq!(r["project"]["public"], true);
        assert_eq!(projects(&d).unwrap()["projects"][0]["public"], true);
        assert!(project_public(&d, &obj(json!({"project": "nope", "on": true}))).is_err());
    }
}
