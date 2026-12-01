//! What Slack messages carry beyond their words: attached files (screenshots, PDFs, snippets) and rich blocks (tables,
//! lists, sections). Read-only.
//!
//! `slack-mcp` keeps only a message's text, so a screenshot arrives as a file name and a table as an empty message.
//! [`Files`] asks a small helper ([`HELPER`], run inside the human's own `slack-mcp` environment so it uses the same
//! signed-in Slack session and nothing else) for the raw blocks and file addresses of the messages in an answer, then:
//!
//! - flattens the blocks to readable text ([`flatten_blocks`]: tables become Markdown tables),
//! - downloads each file once into a private folder (mode 0700, files 0600, a `.part` file renamed when complete),
//! - reads what can be read locally: text of an image by `tesseract`, of a PDF by `pdftotext`, of a snippet as it is,
//! - and merges that into the answer ([`enrich_read`]) or into the stored copy ([`render_for_store`]).
//!
//! No model sees an image: the description is the kind, the size and the text found, which is what is wanted to read a
//! screenshot without opening it. Everything that is returned or stored is redacted first (§1.6), and files that look
//! like secrets are never downloaded.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use katniss_core::redact::{is_secret_file, redact};
use serde_json::{json, Map, Value};

use crate::remote::Launch;

/// The helper, written next to the cache when first needed (so an installed binary needs no source tree).
pub const HELPER: &str = include_str!("../helpers/slack_raw.py");

/// The most files fetched for one answer, and the largest one.
const MAX_FILES: usize = 12;
const MAX_BYTES: u64 = 25 * 1024 * 1024;
/// How much extracted text one file returns (the whole text stays in the file beside the download).
const TEXT_CAP: usize = 6000;
/// A downloaded file and its text are forgotten after this long (they can be fetched again).
const KEEP_DAYS: u64 = 30;
/// How many messages one search answer is enriched for (each is a call to Slack).
const SEARCH_CAP: usize = 10;
const HELPER_TIMEOUT: Duration = Duration::from_secs(120);
const TOOL_TIMEOUT: Duration = Duration::from_secs(60);

/// Slack's own words for a message whose content is in its blocks.
const PLACEHOLDERS: &[&str] = &[
    "This message contains interactive elements.",
    "This content can't be displayed.",
];

// ---- blocks to text -----------------------------------------------------------------------------------------------

fn s(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

fn arr(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

/// A `{type: mrkdwn|plain_text, text}` object.
fn text_obj(v: &Value) -> String {
    match v {
        Value::String(t) => t.clone(),
        _ => s(&v["text"]).to_string(),
    }
}

/// The inline elements of a rich text section.
fn inline(els: &[Value]) -> String {
    let mut out = String::new();
    for e in els {
        match s(&e["type"]) {
            "text" => {
                let t = s(&e["text"]);
                if e["style"]["code"].as_bool() == Some(true) && !t.trim().is_empty() {
                    out.push('`');
                    out.push_str(t);
                    out.push('`');
                } else {
                    out.push_str(t);
                }
            }
            "link" => {
                let (url, label) = (s(&e["url"]), s(&e["text"]));
                if label.is_empty() || label == url {
                    out.push_str(url);
                } else {
                    out.push_str(&format!("{label} ({url})"));
                }
            }
            "user" => out.push_str(&format!("@{}", s(&e["user_id"]))),
            "usergroup" => out.push_str(&format!("@{}", s(&e["usergroup_id"]))),
            "channel" => out.push_str(&format!("#{}", s(&e["channel_id"]))),
            "emoji" => out.push_str(&format!(":{}:", s(&e["name"]))),
            "broadcast" => out.push_str(&format!("@{}", s(&e["range"]))),
            "date" => out.push_str(if s(&e["fallback"]).is_empty() {
                s(&e["timestamp"])
            } else {
                s(&e["fallback"])
            }),
            "color" => out.push_str(s(&e["value"])),
            _ => {}
        }
    }
    out
}

fn list(block: &Value) -> String {
    let ordered = s(&block["style"]) == "ordered";
    let indent = "  ".repeat(block["indent"].as_u64().unwrap_or(0) as usize);
    let mut n = block["offset"].as_u64().unwrap_or(0) + 1;
    let mut lines = Vec::new();
    for item in arr(&block["elements"]) {
        let body = inline(arr(&item["elements"]));
        if ordered {
            lines.push(format!("{indent}{n}. {body}"));
            n += 1;
        } else {
            lines.push(format!("{indent}- {body}"));
        }
    }
    lines.join("\n")
}

fn rich_text(block: &Value) -> String {
    let mut parts = Vec::new();
    for e in arr(&block["elements"]) {
        match s(&e["type"]) {
            "rich_text_section" => parts.push(inline(arr(&e["elements"]))),
            "rich_text_list" => parts.push(list(e)),
            "rich_text_quote" => parts.push(
                inline(arr(&e["elements"]))
                    .lines()
                    .map(|l| format!("> {l}"))
                    .collect::<Vec<_>>()
                    .join("\n"),
            ),
            "rich_text_preformatted" => {
                parts.push(format!("```\n{}\n```", inline(arr(&e["elements"]))))
            }
            _ => {}
        }
    }
    parts.join("\n")
}

/// One table cell as one line of a Markdown table.
fn cell(c: &Value) -> String {
    let t = match s(&c["type"]) {
        "rich_text" => rich_text(c),
        _ => text_obj(c),
    };
    t.split('\n')
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" / ")
        .replace('|', "\\|")
}

fn table(block: &Value) -> String {
    let rows: Vec<Vec<String>> = arr(&block["rows"])
        .iter()
        .map(|r| arr(r).iter().map(cell).collect())
        .collect();
    let width = rows.iter().map(Vec::len).max().unwrap_or(0);
    if width == 0 {
        return String::new();
    }
    let line = |r: &Vec<String>| {
        let mut cells = r.clone();
        cells.resize(width, String::new());
        format!("| {} |", cells.join(" | "))
    };
    let mut out = vec![line(&rows[0])];
    out.push(format!("|{}", " --- |".repeat(width)));
    out.extend(rows[1..].iter().map(line));
    out.join("\n")
}

fn block(b: &Value) -> String {
    match s(&b["type"]) {
        "rich_text" => rich_text(b),
        "table" => table(b),
        "header" => format!("# {}", text_obj(&b["text"])),
        "section" => {
            let mut parts = vec![text_obj(&b["text"])];
            for f in arr(&b["fields"]) {
                parts.push(format!("- {}", text_obj(f)));
            }
            match s(&b["accessory"]["type"]) {
                "image" => parts.push(format!("[image: {}]", s(&b["accessory"]["alt_text"]))),
                "button" => parts.push(format!("[button: {}]", text_obj(&b["accessory"]["text"]))),
                _ => {}
            }
            parts.retain(|p| !p.trim().is_empty());
            parts.join("\n")
        }
        "context" => arr(&b["elements"])
            .iter()
            .map(|e| match s(&e["type"]) {
                "image" => format!("[image: {}]", s(&e["alt_text"])),
                _ => text_obj(e),
            })
            .filter(|t| !t.is_empty())
            .collect::<Vec<_>>()
            .join(" · "),
        "markdown" => s(&b["text"]).to_string(),
        "divider" => "---".to_string(),
        "image" => {
            let label = if s(&b["alt_text"]).is_empty() {
                text_obj(&b["title"])
            } else {
                s(&b["alt_text"]).to_string()
            };
            format!("[image: {label}]")
        }
        "video" => format!("[video: {}]", text_obj(&b["title"])),
        "actions" => {
            let labels: Vec<String> = arr(&b["elements"])
                .iter()
                .map(|e| match s(&e["type"]) {
                    "button" => format!("[button: {}]", text_obj(&e["text"])),
                    _ => format!("[{}: {}]", s(&e["type"]), text_obj(&e["placeholder"])),
                })
                .collect();
            labels.join(" ")
        }
        "input" => format!("[input: {}]", text_obj(&b["label"])),
        _ => String::new(),
    }
}

/// A message's blocks as readable text (Markdown): tables as tables, lists as lists, headers, sections and their fields.
/// Anything with no words (a divider) is kept as a rule; unknown block kinds with no text are left out.
pub fn flatten_blocks(blocks: &[Value]) -> String {
    blocks
        .iter()
        .map(block)
        .filter(|t| !t.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// Legacy attachments (bots and apps): what a reader sees of each.
pub fn flatten_attachments(atts: &[Value]) -> String {
    let mut out = Vec::new();
    for a in atts {
        let mut parts = Vec::new();
        for k in ["pretext", "title", "text"] {
            if !s(&a[k]).is_empty() {
                parts.push(s(&a[k]).to_string());
            }
        }
        for f in arr(&a["fields"]) {
            parts.push(format!("- {}: {}", s(&f["title"]), s(&f["value"])));
        }
        let blocks = flatten_blocks(arr(&a["blocks"]));
        if !blocks.is_empty() {
            parts.push(blocks);
        }
        if parts.is_empty() && !s(&a["fallback"]).is_empty() {
            parts.push(s(&a["fallback"]).to_string());
        }
        if !parts.is_empty() {
            out.push(parts.join("\n"));
        }
    }
    out.join("\n\n")
}

// ---- the helper ---------------------------------------------------------------------------------------------------

/// One file of a message, as returned and stored.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FileInfo {
    /// Slack's id of the file (`F0…`): what `slack_file_download` and `slack_file_read` take.
    pub id: String,
    pub name: String,
    pub mimetype: String,
    pub permalink: String,
    /// Where the download is (private folder), when it was made.
    pub path: Option<String>,
    pub bytes: Option<u64>,
    /// The kind, the size and the first of the text found, in a line.
    pub description: String,
    /// The text read from the file (redacted, capped).
    pub text: Option<String>,
    /// Why there is no download or text.
    pub error: Option<String>,
}

impl FileInfo {
    pub fn to_json(&self) -> Value {
        let mut o = Map::new();
        if !self.id.is_empty() {
            o.insert("id".into(), json!(self.id));
        }
        o.insert("name".into(), json!(self.name));
        o.insert("mimetype".into(), json!(self.mimetype));
        o.insert("permalink".into(), json!(self.permalink));
        o.insert("description".into(), json!(self.description));
        if let Some(p) = &self.path {
            o.insert("path".into(), json!(p));
        }
        if let Some(b) = self.bytes {
            o.insert("bytes".into(), json!(b));
        }
        if let Some(t) = &self.text {
            o.insert("text".into(), json!(t));
        }
        if let Some(e) = &self.error {
            o.insert("error".into(), json!(e));
        }
        Value::Object(o)
    }
}

/// What one message carries beyond its words.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Rich {
    /// The blocks as text (redacted); empty when there are none.
    pub blocks: String,
    /// The legacy attachments (bots, link previews) as text (redacted).
    pub attachments: String,
    pub files: Vec<FileInfo>,
}

/// A message to look at again: its ts, and its thread's ts when it is a reply.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub ts: String,
    pub thread_ts: Option<String>,
}

/// The helper and the private folder downloads go to.
pub struct Files {
    launch: Launch,
    /// Where the helper script is written.
    script: PathBuf,
    dir: PathBuf,
}

impl Files {
    /// `uv run --directory <slack-mcp> python <helper> <op>`; downloads go to `<cache>/slack-files`.
    pub fn new(cfg: &katniss_core::config::Config, paths: &katniss_core::paths::Paths) -> Self {
        Self::with_launch(
            Launch::uv(
                &cfg.slack.uv_bin,
                &paths.expand(&cfg.slack.server_dir),
                "python",
            ),
            paths.cache_dir.join("slack-files"),
        )
    }

    pub fn with_launch(launch: Launch, dir: PathBuf) -> Self {
        Self {
            script: dir.join(".helper").join("slack_raw.py"),
            launch,
            dir,
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn ensure_dirs(&self) -> Result<(), String> {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        let helper_dir = self.script.parent().unwrap_or(&self.dir);
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(helper_dir)
            .map_err(|e| format!("can't make {}: {e}", helper_dir.display()))?;
        for d in [&self.dir, helper_dir] {
            let _ = std::fs::set_permissions(d, std::fs::Permissions::from_mode(0o700));
        }
        let current = std::fs::read_to_string(&self.script).unwrap_or_default();
        if current != HELPER {
            std::fs::write(&self.script, HELPER)
                .map_err(|e| format!("can't write the Slack helper: {e}"))?;
        }
        Ok(())
    }

    /// Runs one helper op; its answer is JSON, `{"ok": false, "error"}` is an error.
    pub(crate) fn call(&self, op: &str, req: &Value) -> Result<Value, String> {
        self.ensure_dirs()?;
        let mut child = Command::new(&self.launch.program)
            .args(&self.launch.args)
            .arg(&self.script)
            .arg(op)
            .env("SLACK_MCP_READONLY", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("can't start {}: {e}", self.launch.program))?;
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(req.to_string().as_bytes());
        }
        let mut stdout = child.stdout.take().ok_or("no output")?;
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut buf = String::new();
            let _ = stdout.read_to_string(&mut buf);
            let _ = tx.send(buf);
        });
        let out = match rx.recv_timeout(HELPER_TIMEOUT) {
            Ok(o) => o,
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("Slack didn't answer in {HELPER_TIMEOUT:?}"));
            }
        };
        let _ = child.wait();
        let v: Value = out
            .lines()
            .rev()
            .find_map(|l| serde_json::from_str(l).ok())
            .ok_or("the Slack helper gave no answer")?;
        if v["ok"].as_bool() == Some(false) {
            return Err(format!("Slack: {}", s(&v["error"])));
        }
        Ok(v)
    }

    /// The rich content of the messages `items` of one conversation (a ts maps to nothing when Slack didn't return it).
    /// Downloads the files (once each) and reads what can be read from them.
    pub fn enrich(&self, channel: &str, items: &[Item]) -> Result<HashMap<String, Rich>, String> {
        if items.is_empty() {
            return Ok(HashMap::new());
        }
        let raw = self.call(
            "fetch",
            &json!({"channel": channel, "items": items.iter()
                .map(|i| json!({"ts": i.ts, "thread_ts": i.thread_ts})).collect::<Vec<_>>()}),
        )?;
        let msgs = raw["messages"].as_object().cloned().unwrap_or_default();
        // Which files to download: not secrets, not huge, no more than MAX_FILES in one answer.
        let mut want: Vec<Value> = Vec::new();
        let mut refused: HashMap<String, String> = HashMap::new();
        for m in msgs.values() {
            for f in arr(&m["files"]) {
                let (id, name) = (s(&f["id"]), s(&f["name"]));
                if id.is_empty()
                    || refused.contains_key(id)
                    || want.iter().any(|w| w["id"] == f["id"])
                {
                    continue;
                }
                let url = if s(&f["url_private_download"]).is_empty() {
                    s(&f["url_private"])
                } else {
                    s(&f["url_private_download"])
                };
                if is_secret_file(name) {
                    refused.insert(
                        id.into(),
                        format!("{name} looks like a secret file: Katniss never reads those"),
                    );
                } else if f["size"].as_u64().unwrap_or(0) > MAX_BYTES {
                    refused.insert(
                        id.into(),
                        format!("larger than {} MB", MAX_BYTES / 1024 / 1024),
                    );
                } else if url.is_empty() {
                    refused.insert(
                        id.into(),
                        "Slack gave no address for this file (an external file?)".into(),
                    );
                } else if want.len() >= MAX_FILES {
                    refused.insert(id.into(), format!("not fetched: more than {MAX_FILES} files in one answer, ask for fewer messages"));
                } else {
                    want.push(json!({"id": id, "name": name, "url": url}));
                }
            }
        }
        let mut got = Map::new();
        if !want.is_empty() {
            prune(&self.dir);
            match self.call(
                "download",
                &json!({"dir": self.dir, "max_bytes": MAX_BYTES, "files": want}),
            ) {
                Ok(v) => got = v["files"].as_object().cloned().unwrap_or_default(),
                Err(e) => {
                    for w in &want {
                        refused.insert(s(&w["id"]).into(), e.clone());
                    }
                }
            }
        }
        let mut out = HashMap::new();
        for (ts, m) in &msgs {
            let files = arr(&m["files"])
                .iter()
                .map(|f| file_info(f, got.get(s(&f["id"])), refused.get(s(&f["id"]))))
                .collect();
            out.insert(
                ts.clone(),
                Rich {
                    blocks: redact(&flatten_blocks(arr(&m["blocks"]))).text,
                    attachments: redact(&flatten_attachments(arr(&m["attachments"]))).text,
                    files,
                },
            );
        }
        Ok(out)
    }
}

/// Removes downloads and their text older than [`KEEP_DAYS`] (they are fetched again when asked for).
fn prune(dir: &Path) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let limit = Duration::from_secs(KEEP_DAYS * 86_400);
    for e in rd.flatten() {
        let Ok(meta) = e.metadata() else { continue };
        let old = meta
            .modified()
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age > limit);
        if meta.is_file() && old {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

fn file_info(raw: &Value, got: Option<&Value>, refused: Option<&String>) -> FileInfo {
    let name = s(&raw["name"]).to_string();
    let mut fi = FileInfo {
        id: s(&raw["id"]).to_string(),
        mimetype: s(&raw["mimetype"]).to_string(),
        permalink: s(&raw["permalink"]).to_string(),
        error: refused.cloned(),
        ..Default::default()
    };
    let size = raw["size"].as_u64();
    if let Some(g) = got {
        if let Some(e) = g["error"].as_str() {
            fi.error = Some(e.to_string());
        } else if let Some(p) = g["path"].as_str() {
            fi.path = Some(p.to_string());
            fi.bytes = g["bytes"].as_u64().or(size);
            fi.text = extract(Path::new(p), &fi.mimetype, raw)
                .map(|t| redact(&t).text)
                .filter(|t| !t.is_empty());
        }
    }
    let kind = if fi.mimetype.is_empty() {
        s(&raw["filetype"]).to_string()
    } else {
        fi.mimetype.clone()
    };
    let dims = match (raw["original_w"].as_u64(), raw["original_h"].as_u64()) {
        (Some(w), Some(h)) => format!(", {w}×{h}"),
        _ => String::new(),
    };
    let size_s = size.map(|b| format!(", {}", human(b))).unwrap_or_default();
    let found = match (&fi.text, kind.starts_with("image/")) {
        (Some(t), _) => format!("; text: “{}”", snippet(t, 140)),
        (None, true) if fi.path.is_some() => "; no text found (a photo or a drawing)".into(),
        _ => String::new(),
    };
    fi.description = redact(&format!("{kind}{dims}{size_s}{found}")).text;
    fi.name = name;
    fi
}

fn human(b: u64) -> String {
    match b {
        0..=1023 => format!("{b} B"),
        1024..=1_048_575 => format!("{} KB", b / 1024),
        _ => format!("{:.1} MB", b as f64 / 1_048_576.0),
    }
}

fn snippet(t: &str, n: usize) -> String {
    let one: String = t.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() <= n {
        one
    } else {
        format!("{}…", one.chars().take(n).collect::<String>())
    }
}

fn cap(t: &str) -> String {
    let t = t.trim();
    if t.chars().count() <= TEXT_CAP {
        t.to_string()
    } else {
        format!("{}…", t.chars().take(TEXT_CAP).collect::<String>())
    }
}

/// Runs a program and returns its output, or `None` when it fails or takes longer than `TOOL_TIMEOUT`.
pub(crate) fn run_text(program: &str, args: &[&std::ffi::OsStr]) -> Option<String> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut b = Vec::new();
        let _ = stdout.read_to_end(&mut b);
        let _ = tx.send(b);
    });
    match rx.recv_timeout(TOOL_TIMEOUT) {
        Ok(b) => {
            let ok = child.wait().is_ok_and(|s| s.success());
            ok.then(|| String::from_utf8_lossy(&b).into_owned())
        }
        Err(_) => {
            let _ = child.kill();
            let _ = child.wait();
            None
        }
    }
}

/// The text of a downloaded file, from its sidecar when it was read before.
fn extract(path: &Path, mimetype: &str, raw: &Value) -> Option<String> {
    use std::ffi::OsStr;
    let name = path.to_string_lossy().to_ascii_lowercase();
    let image = mimetype.starts_with("image/")
        || [
            ".png", ".jpg", ".jpeg", ".gif", ".webp", ".bmp", ".tif", ".tiff",
        ]
        .iter()
        .any(|e| name.ends_with(e));
    let pdf = mimetype == "application/pdf" || name.ends_with(".pdf");
    let plain = mimetype.starts_with("text/")
        || s(&raw["mode"]) == "snippet"
        || [
            "json", "csv", "xml", "yaml", "yml", "markdown", "md", "log", "txt", "tsv",
        ]
        .contains(&s(&raw["filetype"]));
    let sidecar = PathBuf::from(format!("{}.txt", path.display()));
    if image || pdf {
        if let Ok(t) = std::fs::read_to_string(&sidecar) {
            return Some(cap(&t));
        }
    }
    let text = if image {
        run_text(
            "tesseract",
            &[
                path.as_os_str(),
                OsStr::new("stdout"),
                OsStr::new("-l"),
                OsStr::new("eng"),
            ],
        )
    } else if pdf {
        run_text(
            "pdftotext",
            &[
                OsStr::new("-l"),
                OsStr::new("6"),
                OsStr::new("-layout"),
                path.as_os_str(),
                OsStr::new("-"),
            ],
        )
    } else if plain {
        let mut buf = Vec::new();
        std::fs::File::open(path)
            .ok()?
            .take(64 * 1024)
            .read_to_end(&mut buf)
            .ok()?;
        Some(String::from_utf8_lossy(&buf).into_owned())
    } else {
        None
    }?;
    // Blank runs from OCR carry nothing.
    let text = text
        .lines()
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join("\n");
    let text = text.split("\n\n\n").collect::<Vec<_>>().join("\n\n");
    let text = text.trim().to_string();
    if image || pdf {
        use std::os::unix::fs::OpenOptionsExt;
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&sidecar)
        {
            let _ = f.write_all(text.as_bytes());
        }
    }
    Some(cap(&text))
}

// ---- merging into answers and the stored copy --------------------------------------------------------------------

fn words(t: &str) -> std::collections::HashSet<String> {
    t.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// Whether the blocks add nothing to the words already there (a plain message's blocks repeat its text, in Slack's own
/// markup: `<url|label>` against `label (url)`, so words are compared, not strings).
fn redundant(blocks: &str, already: &str) -> bool {
    let have = words(already);
    words(blocks).iter().all(|w| have.contains(w))
}

fn without_placeholder(text: &str) -> &str {
    if PLACEHOLDERS.contains(&text.trim()) {
        ""
    } else {
        text
    }
}

/// What the blocks and attachments say that the words don't: each part is added only if it has words not already there.
fn extra(text: &str, already_in_answer: &[&str], rich: &Rich) -> String {
    let mut have = without_placeholder(text).to_string();
    for a in already_in_answer {
        have.push('\n');
        have.push_str(a);
    }
    let mut parts: Vec<&str> = Vec::new();
    for p in [&rich.blocks, &rich.attachments] {
        if !redundant(p, &have) {
            parts.push(p);
            have.push('\n');
            have.push_str(p);
        }
    }
    parts.join("\n\n")
}

/// How much of a file's text one message's answer carries: the whole answer is cut to fit, so a message with six PDFs
/// must not spend it all on the first (the rest is read with `slack_file_read`, by the file's id).
const INLINE_TEXT: usize = 3000;

/// Puts a message's rich content into the answer's message: `rich_text` (when it adds words) and `files` (each with
/// its id, path, description and the start of its text).
fn merge(m: &mut Value, rich: &Rich) {
    let atts: Vec<&str> = arr(&m["attachments"]).iter().map(s).collect();
    let more = extra(s(&m["text"]), &atts, rich);
    if !more.is_empty() {
        m["rich_text"] = json!(more);
    }
    if !rich.files.is_empty() {
        let each = (INLINE_TEXT / rich.files.len()).max(300);
        m["files"] = Value::Array(
            rich.files
                .iter()
                .map(|f| {
                    let mut j = f.to_json();
                    if let Some(t) = f.text.as_deref().filter(|t| t.chars().count() > each) {
                        j["text"] = json!(format!("{}…", t.chars().take(each).collect::<String>()));
                        j["text_cut"] = json!("read the rest with slack_file_read (by this id)");
                    }
                    j
                })
                .collect(),
        );
    }
}

fn thread_of(permalink: &str) -> Option<String> {
    permalink
        .split("thread_ts=")
        .nth(1)
        .map(|t| t.split('&').next().unwrap_or(t).to_string())
        .filter(|t| !t.is_empty())
}

/// Enriches the answer of a live Slack read (`slack_history`, `slack_messages`, `slack_replies`, `slack_search`) in
/// place: each message gets `rich_text` and its files with local paths and text. Returns why it couldn't, which the
/// caller puts in the answer as `rich_error` (the plain answer is never lost).
pub fn enrich_read(
    files: &Files,
    tool: &str,
    args: &Map<String, Value>,
    result: &mut Value,
) -> Result<(), String> {
    // (channel to ask Slack about, the messages of it)
    let mut groups: Vec<(String, Vec<usize>)> = Vec::new();
    let channel_arg = args.get("channel").and_then(Value::as_str).unwrap_or("");
    let list: &mut Vec<Value> = match tool {
        "slack_history" => match result.as_array_mut() {
            Some(a) => a,
            None => return Ok(()),
        },
        "slack_messages" | "slack_replies" => match result["messages"].as_array_mut() {
            Some(a) => a,
            None => return Ok(()),
        },
        "slack_search" => match result["matches"].as_array_mut() {
            Some(a) => a,
            None => return Ok(()),
        },
        _ => return Ok(()),
    };
    if tool == "slack_search" {
        for (i, m) in list.iter().enumerate().take(SEARCH_CAP) {
            let ch = s(&m["channel"]["id"]).to_string();
            match groups.iter_mut().find(|(c, _)| *c == ch) {
                Some((_, v)) => v.push(i),
                None => groups.push((ch, vec![i])),
            }
        }
    } else if !channel_arg.is_empty() {
        groups.push((channel_arg.to_string(), (0..list.len()).collect()));
    }
    let mut first_error = None;
    for (channel, idx) in groups {
        let items: Vec<Item> = idx
            .iter()
            .filter(|&&i| !s(&list[i]["ts"]).is_empty())
            .map(|&i| Item {
                ts: s(&list[i]["ts"]).to_string(),
                thread_ts: list[i]["thread_ts"]
                    .as_str()
                    .map(String::from)
                    .or_else(|| thread_of(s(&list[i]["permalink"]))),
            })
            .collect();
        match files.enrich(&channel, &items) {
            Ok(map) => {
                for i in idx {
                    if let Some(r) = map.get(s(&list[i]["ts"])) {
                        merge(&mut list[i], r);
                    }
                }
            }
            Err(e) => first_error = first_error.or(Some(e)),
        }
    }
    match first_error {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

/// What a stored message gains: its blocks (when they add words) and a line per file, to append to its text.
/// Empty when there is nothing to add.
pub fn render_for_store(text: &str, rich: &Rich) -> String {
    let mut parts = Vec::new();
    let more = extra(text, &[], rich);
    if !more.is_empty() {
        parts.push(more);
    }
    for f in &rich.files {
        let mut line = format!("📎 {} ({})", f.name, f.description);
        if let Some(p) = &f.path {
            line.push_str(&format!(" → {p}"));
        }
        if let Some(e) = &f.error {
            line.push_str(&format!(" [not read: {e}]"));
        }
        if let Some(t) = &f.text {
            line.push_str(&format!("\n{}", cap_store(t)));
        }
        parts.push(line);
    }
    if parts.is_empty() {
        String::new()
    } else {
        format!("\n\n{STORE_MARK}\n{}", parts.join("\n"))
    }
}

/// The line that starts what [`render_for_store`] added.
pub const STORE_MARK: &str = "[rich content]";

fn cap_store(t: &str) -> String {
    if t.chars().count() <= 1500 {
        t.to_string()
    } else {
        format!("{}…", t.chars().take(1500).collect::<String>())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rt(text: &str) -> Value {
        json!({"type": "rich_text", "elements": [{"type": "rich_text_section", "elements": [{"type": "text", "text": text}]}]})
    }

    #[test]
    fn a_table_becomes_a_markdown_table_with_its_header() {
        let b = json!({"type": "table", "rows": [
            [rt("Source"), rt("Cost")],
            [{"type": "raw_text", "text": "StopForumSpam"}, {"type": "raw_text", "text": "Free | check the licence"}],
            [{"type": "raw_text", "text": "IPQS"}]]});
        assert_eq!(
            flatten_blocks(&[b]),
            "| Source | Cost |\n| --- | --- |\n| StopForumSpam | Free \\| check the licence |\n| IPQS |  |"
        );
    }

    #[test]
    fn lists_quotes_links_mentions_and_code_read_as_text() {
        let b = json!({"type": "rich_text", "elements": [
            {"type": "rich_text_section", "elements": [
                {"type": "text", "text": "Hi "}, {"type": "user", "user_id": "U1"},
                {"type": "text", "text": " see "}, {"type": "link", "url": "https://x.io/a", "text": "the doc"},
                {"type": "emoji", "name": "eyes"}, {"type": "text", "text": " run "},
                {"type": "text", "text": "ls", "style": {"code": true}}]},
            {"type": "rich_text_list", "style": "bullet", "elements": [
                {"type": "rich_text_section", "elements": [{"type": "text", "text": "one"}]},
                {"type": "rich_text_section", "elements": [{"type": "text", "text": "two"}]}]},
            {"type": "rich_text_list", "style": "ordered", "indent": 1, "elements": [
                {"type": "rich_text_section", "elements": [{"type": "text", "text": "first"}]}]},
            {"type": "rich_text_quote", "elements": [{"type": "text", "text": "q1\nq2"}]},
            {"type": "rich_text_preformatted", "elements": [{"type": "text", "text": "a = 1"}]}]});
        assert_eq!(
            flatten_blocks(&[b]),
            "Hi @U1 see the doc (https://x.io/a):eyes: run `ls`\n- one\n- two\n  1. first\n> q1\n> q2\n```\na = 1\n```"
        );
    }

    #[test]
    fn sections_headers_context_and_actions_are_flattened() {
        let bs = vec![
            json!({"type": "header", "text": {"type": "plain_text", "text": "Deploy"}}),
            json!({"type": "section", "text": {"type": "mrkdwn", "text": "*api* is live"},
                   "fields": [{"type": "mrkdwn", "text": "*Env*\nprod"}, {"type": "mrkdwn", "text": "*Who*\nme"}],
                   "accessory": {"type": "button", "text": {"type": "plain_text", "text": "Open"}}}),
            json!({"type": "context", "elements": [{"type": "mrkdwn", "text": "by CI"}, {"type": "image", "alt_text": "logo"}]}),
            json!({"type": "divider"}),
            json!({"type": "actions", "elements": [{"type": "button", "text": {"type": "plain_text", "text": "Roll back"}},
                   {"type": "static_select", "placeholder": {"type": "plain_text", "text": "Region"}}]}),
            json!({"type": "something_new", "block_id": "x"}),
        ];
        assert_eq!(
            flatten_blocks(&bs),
            "# Deploy\n\n*api* is live\n- *Env*\nprod\n- *Who*\nme\n[button: Open]\n\nby CI · [image: logo]\n\n---\n\n[button: Roll back] [static_select: Region]"
        );
    }

    #[test]
    fn attachments_read_with_their_fields_and_fall_back_to_their_summary() {
        let a = vec![
            json!({"pretext": "Alert", "title": "CPU high", "text": "95%", "fields": [{"title": "Host", "value": "a1"}]}),
            json!({"fallback": "Just a summary"}),
        ];
        assert_eq!(
            flatten_attachments(&a),
            "Alert\nCPU high\n95%\n- Host: a1\n\nJust a summary"
        );
    }

    #[test]
    fn blocks_that_repeat_the_text_are_not_added_twice() {
        let mut m = json!({"ts": "1.0", "text": "Hello *there*, see <https://x.io|doc>"});
        let rich = Rich {
            blocks: "Hello there, see doc (https://x.io)".into(),
            attachments: "x.io\ndoc".into(),
            files: vec![],
        };
        merge(&mut m, &rich);
        assert!(m.get("rich_text").is_none(), "{m}");
        // A link preview with words of its own is added, and the block that only repeats the text is not.
        let mut m = json!({"ts": "1.0", "text": "see <https://x.io|doc>"});
        let rich = Rich {
            blocks: "see doc (https://x.io)".into(),
            attachments: "x.io\nReal-time meetings".into(),
            files: vec![],
        };
        merge(&mut m, &rich);
        assert_eq!(m["rich_text"], "x.io\nReal-time meetings");
        // Slack's placeholder text is not words: a table behind it is the message.
        let mut m = json!({"ts": "1.0", "text": "This message contains interactive elements."});
        let t = Rich {
            blocks: "| A |\n| --- |\n| 1 |".into(),
            attachments: String::new(),
            files: vec![],
        };
        merge(&mut m, &t);
        assert_eq!(m["rich_text"], "| A |\n| --- |\n| 1 |");
    }

    #[test]
    fn files_replace_the_names_with_paths_and_text() {
        let mut m = json!({"ts": "1.0", "text": "", "files": ["a.png"]});
        let rich = Rich {
            blocks: String::new(),
            attachments: String::new(),
            files: vec![FileInfo {
                name: "a.png".into(),
                mimetype: "image/png".into(),
                path: Some("/c/F1-a.png".into()),
                description: "image/png, 10×10; text: “hi”".into(),
                text: Some("hi".into()),
                ..Default::default()
            }],
        };
        merge(&mut m, &rich);
        assert_eq!(m["files"][0]["path"], "/c/F1-a.png");
        assert_eq!(m["files"][0]["text"], "hi");
        let stored = render_for_store("", &rich);
        assert_eq!(
            stored,
            "\n\n[rich content]\n📎 a.png (image/png, 10×10; text: “hi”) → /c/F1-a.png\nhi"
        );
        assert_eq!(render_for_store("plain", &Rich::default()), "");
    }

    #[test]
    fn six_long_files_in_one_message_share_the_answer_and_each_keeps_its_id() {
        let files: Vec<FileInfo> = (1..=6)
            .map(|n| FileInfo {
                id: format!("F{n}"),
                name: format!("agreement-{n}.pdf"),
                text: Some("word ".repeat(1200)),
                ..Default::default()
            })
            .collect();
        let mut m = json!({"ts": "1.0", "text": ""});
        merge(
            &mut m,
            &Rich {
                files,
                ..Default::default()
            },
        );
        let shown = m["files"].as_array().unwrap();
        assert_eq!(shown.len(), 6);
        assert_eq!(shown[5]["id"], "F6");
        let total: usize = shown
            .iter()
            .map(|f| f["text"].as_str().unwrap().len())
            .sum();
        assert!(total < 4000, "{total}");
        assert!(shown
            .iter()
            .all(|f| f["text_cut"].as_str().unwrap().contains("slack_file_read")));
        // A short text is whole and says nothing about being cut.
        let mut one = json!({"ts": "1.0", "text": ""});
        let short = FileInfo {
            id: "F1".into(),
            text: Some("hi".into()),
            ..Default::default()
        };
        merge(
            &mut one,
            &Rich {
                files: vec![short],
                ..Default::default()
            },
        );
        assert_eq!(one["files"][0]["text"], "hi");
        assert!(one["files"][0].get("text_cut").is_none());
    }

    #[test]
    fn a_reply_found_in_search_names_its_thread() {
        assert_eq!(
            thread_of("https://x.slack.com/archives/C1/p1?thread_ts=1764.000100&cid=C1").as_deref(),
            Some("1764.000100")
        );
        assert_eq!(thread_of("https://x.slack.com/archives/C1/p1"), None);
    }
}
