//! Slack's attached files, fully usable (not just listed): three tools of her own beside the ones `slack-mcp` has.
//!
//! - `slack_file_download {file, channel?, ts?}`: the file, by its id (`F0…`, shown beside every file in
//!   `slack_messages` and `slack_search`) or its permalink, saved with the signed-in Slack session under
//!   `<data>/slack-files/<channel>/<message ts>/`, with the text found in it beside it (so it is found by meaning).
//! - `slack_file_read {file, page?, pages?, look?}`: what it says, whatever it is: a PDF page by page (OCR for scanned
//!   pages), Word, Excel, PowerPoint, CSV and text, a snippet, a canvas, an image (OCR, and the picture itself to look at),
//!   audio and video (transcribed locally). With `channel` and `ts` and no file: the message's own blocks (a table as a
//!   Markdown table) and its files.
//! - `slack_files_check`: whether the token may read files, and what the person must do if it may not.
//!
//! Reads only: the helper is read-only, and nothing is sent to Slack except the request for the file. Text is redacted
//! before it is returned or kept, and files that look like secrets are never downloaded.

use std::path::{Path, PathBuf};

use katniss_core::config::Config;
use katniss_core::paths::Paths;
use katniss_core::redact::{is_secret_file, redact};
use katniss_core::slackfiles::{self, Meta, PAGE_BREAK};
use serde_json::{json, Map, Value};

use crate::slack_files::{flatten_attachments, flatten_blocks, Files};
use crate::slack_read::{self as read, Kind};

pub const DOWNLOAD: &str = "slack_file_download";
pub const READ: &str = "slack_file_read";
pub const CHECK: &str = "slack_files_check";

/// The largest file downloaded on request.
const MAX_DOWNLOAD: u64 = 100 * 1024 * 1024;
/// The longest a recording is transcribed, in seconds.
const MAX_MEDIA_SECS: u32 = 30 * 60;
/// One page of a text without pages of its own, in characters, and the most one answer carries.
const TEXT_PAGE: usize = 5000;
const ANSWER_CAP: usize = 12_000;
/// The most of a picture that is handed to the model to look at.
const MAX_IMAGE: u64 = 5 * 1024 * 1024;

const REAUTH: &str = "Slack won't let this token read files (it lacks files:read). The person must re-authorise: sign in to Slack Desktop again so it issues a fresh session (or, with an app token, add the files:read scope and reinstall the app). Tell them so plainly.";

/// The tools, for the list `remote_tools` returns beside the server's own.
pub fn descriptors() -> Vec<Value> {
    let file = json!({"type": "string", "description": "The file's id (F0…, shown as `id` on each file in slack_messages and slack_search) or its Slack permalink."});
    let place = json!({"type": "string", "description": "The conversation's id the message is in (only when the file is not found by its id alone)."});
    vec![
        json!({"name": DOWNLOAD, "class": "local", "placed": true,
            "description": "Download a file attached to a Slack message to this laptop (saved with the signed-in session under the data folder, by conversation and message) and return its local path, size and type. It is searched by meaning afterwards. Then use slack_file_read to read it.",
            "inputSchema": {"type": "object", "additionalProperties": false, "required": ["file"], "properties": {
                "file": file, "channel": place,
                "ts": {"type": "string", "description": "The message's ts (when known; otherwise it is looked up)."}}}}),
        json!({"name": READ, "class": "read", "placed": true,
            "description": "Read a Slack file's contents, downloading it first if needed: PDFs page by page (scanned pages are read by OCR), Word, Excel, PowerPoint, CSV and text files, Slack snippets and canvases, images (the text in them, and the picture itself is shown to you), audio and video (transcribed). Long files come in pages: use page and pages. With channel and ts and no file: the message's own blocks (tables as Markdown) and its files.",
            "inputSchema": {"type": "object", "additionalProperties": false, "properties": {
                "file": file, "channel": place,
                "ts": {"type": "string", "description": "The message's ts."},
                "thread_ts": {"type": "string", "description": "The thread's ts, when the message is a reply."},
                "page": {"type": "integer", "minimum": 1, "description": "First page to read (default 1)."},
                "pages": {"type": "integer", "minimum": 1, "maximum": 20, "description": "How many pages (default 3)."},
                "look": {"type": "boolean", "description": "For an image: also show the picture itself (default true)."}}}}),
        json!({"name": CHECK, "class": "read", "placed": true,
            "description": "Check that Slack's token may read files (files:read), and say what the person must do if it may not.",
            "inputSchema": {"type": "object", "additionalProperties": false, "properties": {}}}),
    ]
}

pub fn is_own(tool: &str) -> bool {
    matches!(tool, DOWNLOAD | READ | CHECK)
}

/// Runs one of them.
pub fn run(
    cfg: &Config,
    paths: &Paths,
    tool: &str,
    args: &Map<String, Value>,
) -> Result<Value, String> {
    let cx = Cx {
        cfg,
        paths,
        files: Files::new(cfg, paths),
        root: slackfiles::root(paths),
        scratch: paths.cache_dir.join("slack-files").join(".scratch"),
    };
    match tool {
        DOWNLOAD => cx.download_tool(args),
        READ => cx.read_tool(args),
        CHECK => cx.check_tool(),
        _ => Err(format!("{tool} isn't a file tool")),
    }
}

struct Cx<'a> {
    cfg: &'a Config,
    paths: &'a Paths,
    files: Files,
    root: PathBuf,
    scratch: PathBuf,
}

fn s<'v>(a: &'v Map<String, Value>, k: &str) -> &'v str {
    a.get(k).and_then(Value::as_str).unwrap_or("").trim()
}

/// The file id in an id or a permalink (`…/files/U123/F0ABCDEF123/name.pdf`, `…/files-pri/T1-F0ABCDEF123/…`).
pub fn file_id(input: &str) -> Option<String> {
    let ok = |t: &str| {
        t.len() >= 9
            && t.starts_with('F')
            && t.chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
    };
    let input = input.trim();
    if ok(input) {
        return Some(input.to_string());
    }
    // A search hit's id for a file: `<conversation>/<message ts>/<file id>`.
    if !input.contains("://") {
        if let Some(last) = input.rsplit('/').next().filter(|t| ok(t)) {
            return Some(last.to_string());
        }
    }
    let path = input
        .split_once("://")
        .map_or(input, |(_, r)| r.split_once('/').map_or("", |(_, p)| p));
    let path = path.split(['?', '#']).next().unwrap_or("");
    // The last segment is the file's name; the id is before it.
    let segs: Vec<&str> = path.split('/').collect();
    let before_name = &segs[..segs.len().saturating_sub(1)];
    before_name
        .iter()
        .flat_map(|seg| seg.split('-'))
        .find(|t| ok(t))
        .map(str::to_string)
}

/// A folder name that can't leave its folder.
fn component(t: &str) -> Option<String> {
    let t = t.trim();
    (!t.is_empty()
        && t.len() <= 40
        && t.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-')
        && !t.starts_with('.'))
    .then(|| t.to_string())
}

/// What the person is told when a call fails.
fn friendly(e: &str) -> String {
    let l = e.to_ascii_lowercase();
    if [
        "missing_scope",
        "not_allowed_token_type",
        "no_permission",
        "access_denied",
    ]
    .iter()
    .any(|k| l.contains(k))
        || l.contains("http 401")
        || l.contains("http 403")
        || l.contains("instead of the file")
    {
        format!("{REAUTH} (Slack said: {e})")
    } else if l.contains("file_not_found") {
        "Slack doesn't know that file, or the signed-in person can't see it.".into()
    } else {
        e.to_string()
    }
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

fn private_dir(p: &Path) -> Result<(), String> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(p)
        .map_err(|e| format!("can't make {}: {e}", p.display()))?;
    let _ = std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o700));
    Ok(())
}

fn write_private(p: &Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(p)
        .map_err(|e| format!("can't write {}: {e}", p.display()))?;
    f.write_all(bytes)
        .map_err(|e| format!("can't write {}: {e}", p.display()))
}

/// A download: its place on disk and what is known about it.
struct Got {
    path: PathBuf,
    meta: Meta,
    cached: bool,
}

impl Got {
    fn kind(&self) -> Kind {
        read::kind_of(
            &self.meta.name,
            &self.meta.mimetype,
            &self.meta.filetype,
            &self.meta.mode,
        )
    }
}

impl Cx<'_> {
    /// The downloaded copy of a file, when there is one (in the message's folder when it is known, else anywhere).
    fn cached(&self, id: &str, channel: Option<&str>, ts: Option<&str>) -> Option<Got> {
        let prefix = format!("{id}-");
        let mut dirs: Vec<PathBuf> = Vec::new();
        match (channel.and_then(component), ts.and_then(component)) {
            (Some(c), Some(t)) => dirs.push(self.root.join(c).join(t)),
            _ => {
                for ch in std::fs::read_dir(&self.root).ok()?.flatten() {
                    if ch.path().is_dir() {
                        for m in std::fs::read_dir(ch.path()).into_iter().flatten().flatten() {
                            dirs.push(m.path());
                        }
                    }
                }
            }
        }
        for d in dirs {
            for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
                let name = e.file_name().to_string_lossy().to_string();
                if name.starts_with(&prefix)
                    && !name.ends_with(slackfiles::META_SUFFIX)
                    && !name.ends_with(slackfiles::TEXT_SUFFIX)
                    && !name.ends_with(".part")
                {
                    let path = e.path();
                    let Some(meta) = std::fs::read_to_string(slackfiles::meta_path(&path))
                        .ok()
                        .and_then(|t| serde_json::from_str::<Meta>(&t).ok())
                    else {
                        continue;
                    };
                    if path.is_file() {
                        return Some(Got {
                            path,
                            meta,
                            cached: true,
                        });
                    }
                }
            }
        }
        None
    }

    /// Downloads a file (or finds it already downloaded) and keeps what is known about it and the text found in it.
    fn get(&self, file: &str, channel: &str, ts: &str) -> Result<Got, String> {
        let id = file_id(file)
            .ok_or("that isn't a Slack file id (F0…) or a file permalink: use the `id` of a file in slack_messages")?;
        let (channel, ts) = (
            Some(channel).filter(|c| !c.is_empty()).map(String::from),
            Some(ts).filter(|c| !c.is_empty()).map(String::from),
        );
        // A file's id is its own: a copy kept anywhere is the one (the message named may be a different share of it).
        if let Some(g) = self
            .cached(&id, channel.as_deref(), ts.as_deref())
            .or_else(|| self.cached(&id, None, None))
        {
            return Ok(g);
        }
        let info = self
            .files
            .call("info", &json!({"file": id}))
            .map_err(|e| friendly(&e))?;
        let f = &info["file"];
        let name = f["name"].as_str().unwrap_or("file").to_string();
        if is_secret_file(&name) {
            return Err(format!(
                "{name} looks like a secret file: it is never downloaded"
            ));
        }
        if f["size"].as_u64().unwrap_or(0) > MAX_DOWNLOAD {
            return Err(format!(
                "{name} is larger than {} MB: it is not downloaded",
                MAX_DOWNLOAD / 1024 / 1024
            ));
        }
        let url = ["url_private_download", "url_private"]
            .iter()
            .map(|k| f[*k].as_str().unwrap_or(""))
            .find(|u| !u.is_empty())
            .ok_or("Slack gave no address for this file (an external file?)")?
            .to_string();
        // Where it was shared: asked for, else the first message it was shared in.
        let share = info["shares"].as_array().and_then(|a| a.first());
        let channel = channel
            .or_else(|| share.and_then(|x| x["channel"].as_str().map(String::from)))
            .unwrap_or_else(|| "_unshared".into());
        let ts = ts
            .or_else(|| share.and_then(|x| x["ts"].as_str().map(String::from)))
            .unwrap_or_else(|| "0".into());
        let (Some(channel), Some(ts)) = (component(&channel), component(&ts)) else {
            return Err("that conversation or message id isn't one Slack would give".into());
        };
        let dir = self.root.join(&channel).join(&ts);
        private_dir(&dir)?;
        let got = self
            .files
            .call(
                "download",
                &json!({"dir": dir, "max_bytes": MAX_DOWNLOAD, "files": [{"id": id, "name": name, "url": url}]}),
            )
            .map_err(|e| friendly(&e))?;
        let one = &got["files"][id.as_str()];
        if let Some(e) = one["error"].as_str() {
            return Err(friendly(e));
        }
        let path = PathBuf::from(
            one["path"]
                .as_str()
                .ok_or("Slack gave nothing for this file")?,
        );
        let g = |k: &str| f[k].as_str().unwrap_or("").to_string();
        let meta = Meta {
            id: id.clone(),
            name,
            title: g("title"),
            mimetype: g("mimetype"),
            filetype: g("filetype"),
            mode: g("mode"),
            size: one["bytes"].as_u64().or(f["size"].as_u64()).unwrap_or(0),
            channel,
            ts,
            permalink: g("permalink"),
            downloaded_at: now(),
        };
        write_private(
            &slackfiles::meta_path(&path),
            serde_json::to_string_pretty(&meta)
                .map_err(|e| e.to_string())?
                .as_bytes(),
        )?;
        let got = Got {
            path,
            meta,
            cached: one["cached"].as_bool().unwrap_or(false),
        };
        // What it says is kept beside it (so it is searched by meaning); a recording is transcribed only when read.
        if !got.kind().is_media() {
            let _ = self.pages(&got);
        }
        Ok(got)
    }

    /// The pages of text of a file: from beside it, else read now (and kept).
    fn pages(&self, g: &Got) -> Result<Vec<String>, String> {
        let side = slackfiles::text_path(&g.path);
        if let Ok(t) = std::fs::read_to_string(&side) {
            if !t.trim().is_empty() {
                return Ok(t.split(PAGE_BREAK).map(str::to_string).collect());
            }
        }
        let kind = g.kind();
        let pages: Vec<String> = if kind.is_media() {
            vec![self.transcribe(&g.path)?]
        } else {
            match read::extract(&g.path, kind, &self.scratch) {
                Some((p, _)) => p,
                // A photo has no text: that is an answer, not a failure.
                None if kind == Kind::Image => vec![String::new()],
                None if kind == Kind::Other => {
                    return Err(format!(
                        "{} ({}) is not a kind of file whose text can be read here: it is at {}",
                        g.meta.name,
                        g.meta.mimetype,
                        g.path.display()
                    ))
                }
                None => return Err(format!("no text could be read from {}", g.meta.name)),
            }
        };
        let pages: Vec<String> = pages.iter().map(|p| redact(p).text).collect();
        if pages.iter().any(|p| !p.trim().is_empty()) {
            write_private(&side, pages.join(&PAGE_BREAK.to_string()).as_bytes())?;
        }
        Ok(pages)
    }

    /// Speech to text, locally: the recording is converted (at most 30 minutes) and read by the speech model, which is
    /// unloaded when it exits.
    fn transcribe(&self, path: &Path) -> Result<String, String> {
        private_dir(&self.scratch)?;
        let wav = self
            .scratch
            .join(format!("media-{}.wav", std::process::id()));
        let secs = MAX_MEDIA_SECS.to_string();
        let ok = std::process::Command::new("ffmpeg")
            .args(["-nostdin", "-v", "error", "-y", "-i"])
            .arg(path)
            .args([
                "-vn",
                "-t",
                &secs,
                "-ar",
                "16000",
                "-ac",
                "1",
                "-c:a",
                "pcm_s16le",
            ])
            .arg(&wav)
            .status()
            .map_err(|e| format!("can't run ffmpeg to read the recording: {e}"))?
            .success();
        if !ok {
            let _ = std::fs::remove_file(&wav);
            return Err("ffmpeg couldn't read that recording".into());
        }
        let m = &self.cfg.meetings;
        let paths = self.paths;
        let vad = paths.expand(&m.vad_model);
        let wc = katniss_audio::whisper::Config {
            bin: paths.expand(&m.whisper_bin),
            model: paths.expand(&m.model),
            vad_model: if vad.exists() { vad } else { PathBuf::new() },
            language: m.language.clone(),
            threads: 4,
            prompt: String::new(),
        };
        let work = self.scratch.join(format!("whisper-{}", std::process::id()));
        private_dir(&work)?;
        let stop = std::sync::atomic::AtomicBool::new(false);
        let out = katniss_audio::whisper::run(&wc, &wav, &work, &stop);
        let _ = std::fs::remove_file(&wav);
        let _ = std::fs::remove_dir_all(&work);
        let (pieces, _) = out.map_err(|e| match e {
            katniss_audio::whisper::RunError::Interrupted => {
                "transcribing was interrupted".to_string()
            }
            katniss_audio::whisper::RunError::Failed(e) => format!("the speech model failed: {e}"),
        })?;
        let pieces = katniss_audio::whisper::tidy(pieces);
        if pieces.is_empty() {
            return Err("no speech was heard in that recording".into());
        }
        Ok(pieces
            .iter()
            .map(|p| format!("[{}] {}", katniss_core::meetings::mmss(p.start_ms), p.text))
            .collect::<Vec<_>>()
            .join("\n"))
    }

    // ---- the tools --------------------------------------------------------------------------------------------

    fn download_tool(&self, a: &Map<String, Value>) -> Result<Value, String> {
        let g = self.get(s(a, "file"), s(a, "channel"), s(a, "ts"))?;
        let text = std::fs::read_to_string(slackfiles::text_path(&g.path)).unwrap_or_default();
        let found = !text.trim().is_empty();
        let mut v = json!({
            "id": g.meta.id, "name": g.meta.name, "mimetype": g.meta.mimetype, "type": g.kind().name(),
            "bytes": std::fs::metadata(&g.path).map_or(g.meta.size, |m| m.len()),
            "path": g.path, "folder": g.path.parent(), "channel": g.meta.channel, "ts": g.meta.ts,
            "permalink": g.meta.permalink, "already_downloaded": g.cached,
            "text_found": found,
        });
        if found {
            v["pages"] = json!(text.split(PAGE_BREAK).count());
            v["searchable"] = json!("its text is searched by meaning (search) within a minute");
        } else if g.kind().is_media() {
            v["note"] = json!("not transcribed yet: slack_file_read does that");
        }
        Ok(v)
    }

    fn read_tool(&self, a: &Map<String, Value>) -> Result<Value, String> {
        if s(a, "file").is_empty() {
            return self.message(a);
        }
        let g = self.get(s(a, "file"), s(a, "channel"), s(a, "ts"))?;
        let kind = g.kind();
        let mut pages = self.pages(&g)?;
        // Without pages of its own, a long text is cut into pages of about the same size.
        if !matches!(kind, Kind::Pdf | Kind::Xlsx | Kind::Pptx) {
            pages = read::chunk_pages(&pages.join("\n\n"), TEXT_PAGE);
        }
        let first = a.get("page").and_then(Value::as_u64).unwrap_or(1).max(1) as usize;
        let count = a
            .get("pages")
            .and_then(Value::as_u64)
            .unwrap_or(3)
            .clamp(1, 20) as usize;
        let total = pages.len();
        let mut out = Vec::new();
        let mut ocr = Vec::new();
        let mut used = 0usize;
        let mut next = None;
        for n in first..first.saturating_add(count) {
            let Some(p) = pages.get(n - 1) else { break };
            let mut text = p.clone();
            // A scanned page nobody has read yet: read it now, and keep it.
            if kind == Kind::Pdf && read::is_scanned(&text) {
                if let Some(t) = read::ocr_pdf_page(&g.path, n, &self.scratch)
                    .map(|t| redact(&t).text)
                    .filter(|t| !t.is_empty())
                {
                    text = t;
                    pages[n - 1] = text.clone();
                    ocr.push(n);
                }
            }
            if used > 0 && used + text.chars().count() > ANSWER_CAP {
                next = Some(n);
                break;
            }
            let shown: String = text.chars().take(ANSWER_CAP).collect();
            used += shown.chars().count();
            out.push(json!({"page": n, "text": shown, "cut": shown.len() < text.len()}));
        }
        if !ocr.is_empty() {
            let _ = write_private(
                &slackfiles::text_path(&g.path),
                pages.join(&PAGE_BREAK.to_string()).as_bytes(),
            );
        }
        let last = out.last().and_then(|p| p["page"].as_u64()).unwrap_or(0) as usize;
        let next = next.or((last > 0 && last < total).then_some(last + 1));
        let mut v = json!({
            "id": g.meta.id, "name": g.meta.name, "mimetype": g.meta.mimetype, "type": kind.name(),
            "path": g.path, "channel": g.meta.channel, "ts": g.meta.ts,
            "page_count": total, "pages": out, "next_page": next,
        });
        if !ocr.is_empty() {
            v["read_by_ocr"] = json!(ocr);
        }
        if kind == Kind::Image {
            let size = std::fs::metadata(&g.path).map_or(u64::MAX, |m| m.len());
            let looks = a.get("look").and_then(Value::as_bool).unwrap_or(true);
            if looks && size <= MAX_IMAGE {
                v["image_path"] = json!(g.path);
                v["picture"] = json!("the picture itself is attached to this answer: look at it");
            } else if looks {
                v["picture"] =
                    json!("too large to attach; its path is above and its text was read");
            }
            if out
                .iter()
                .all(|p| p["text"].as_str().unwrap_or("").is_empty())
            {
                v["note"] = json!("no text found: a photo or a drawing: look at the picture");
            }
        }
        if kind.is_media() {
            v["note"] = json!(format!(
                "transcribed locally (the first {} minutes at most)",
                MAX_MEDIA_SECS / 60
            ));
        }
        Ok(v)
    }

    /// A message's own content: its blocks (a table as a Markdown table, lists, sections), its attachments, its files.
    fn message(&self, a: &Map<String, Value>) -> Result<Value, String> {
        let (channel, ts) = (s(a, "channel"), s(a, "ts"));
        if channel.is_empty() || ts.is_empty() {
            return Err(
                "give a file (its id or permalink), or a conversation id and a message ts".into(),
            );
        }
        let thread = Some(s(a, "thread_ts")).filter(|t| !t.is_empty());
        let raw = self
            .files
            .call(
                "fetch",
                &json!({"channel": channel, "items": [{"ts": ts, "thread_ts": thread}]}),
            )
            .map_err(|e| friendly(&e))?;
        let m = raw["messages"]
            .get(ts)
            .ok_or("Slack doesn't have that message (check the conversation id and ts)")?;
        let arr = |k: &str| m[k].as_array().cloned().unwrap_or_default();
        let files: Vec<Value> = arr("files")
            .iter()
            .map(|f| {
                let g = |k: &str| f[k].as_str().unwrap_or("");
                json!({"id": g("id"), "name": g("name"), "mimetype": g("mimetype"), "size": f["size"],
                       "type": read::kind_of(g("name"), g("mimetype"), g("filetype"), g("mode")).name()})
            })
            .collect();
        Ok(json!({
            "channel": channel, "ts": ts,
            "text": redact(m["text"].as_str().unwrap_or("")).text,
            "blocks": redact(&flatten_blocks(&arr("blocks"))).text,
            "attachments": redact(&flatten_attachments(&arr("attachments"))).text,
            "files": files,
        }))
    }

    fn check_tool(&self) -> Result<Value, String> {
        let v = self.files.call("scopes", &json!({}));
        let v = match v {
            Ok(v) => v,
            Err(e) => {
                return Ok(json!({"files_read": null, "message": format!("Couldn't check: {e}")}))
            }
        };
        let kind = v["token_kind"].as_str().unwrap_or("");
        let message = match v["files_read"].as_bool() {
            Some(true) if v["scopes"].is_null() => {
                "Files can be read: this is the signed-in Slack Desktop session, which reads files as the person (Slack lists no scopes for it).".to_string()
            }
            Some(true)
                if v["scopes"]
                    .as_array()
                    .is_some_and(|a| a.iter().any(|x| x == "files:read")) =>
            {
                "Files can be read: the token has files:read.".to_string()
            }
            Some(true) => "Files can be read: a read of the file list worked (the signed-in Slack Desktop session's classic `read` scope covers files).".to_string(),
            Some(false) => REAUTH.to_string(),
            None => format!(
                "Couldn't tell whether files can be read ({}).",
                v["error"].as_str().unwrap_or("Slack gave no answer")
            ),
        };
        Ok(
            json!({"files_read": v["files_read"], "scopes": v["scopes"], "token_kind": kind, "message": message}),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_id_is_found_in_an_id_or_a_permalink() {
        let id = |s: &str| file_id(s);
        assert_eq!(id("F0ABCDE1234").as_deref(), Some("F0ABCDE1234"));
        assert_eq!(
            id("https://acme.slack.com/files/U08ABC123/F0ABCDE1234/master_agreement.pdf")
                .as_deref(),
            Some("F0ABCDE1234")
        );
        assert_eq!(
            id("https://files.slack.com/files-pri/T01ABC-F0ABCDE1234/download/a.pdf?x=1")
                .as_deref(),
            Some("F0ABCDE1234")
        );
        // A file named like an id is not mistaken for one.
        assert_eq!(id("https://x.slack.com/files/U1/FILENAME1234"), None);
        assert_eq!(id("nonsense"), None);
        // The id a search hit gives for a downloaded file.
        assert_eq!(
            id("D0ABCDEF456/1796125068.841979/F0ABCDEFGHI").as_deref(),
            Some("F0ABCDEFGHI")
        );
    }

    #[test]
    fn folder_names_cannot_leave_their_folder() {
        assert_eq!(component("D0ABCDEF456").as_deref(), Some("D0ABCDEF456"));
        assert_eq!(
            component("1796125068.841979").as_deref(),
            Some("1796125068.841979")
        );
        for bad in ["../x", "a/b", "", ".hidden", "a b", "x\\y"] {
            assert_eq!(component(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_refused_token_says_to_re_authorise() {
        assert!(friendly("Slack: missing_scope").contains("re-authorise"));
        assert!(friendly("HTTP 403").contains("files:read"));
        assert!(friendly("file_not_found").contains("doesn't know"));
        assert_eq!(friendly("boom"), "boom");
    }
}
