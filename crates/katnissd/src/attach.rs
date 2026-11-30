//! What the person attaches to a typed request (A24, D59): files picked with the file chooser, or an image or files from
//! the clipboard. Each becomes a part of her message: an image (png, jpeg, gif, webp) or a PDF as itself, a text or code
//! file inlined (redacted, as everything else), anything else named only. Clipboard images are saved under
//! `<cache>/attachments` (kept a day).

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use base64::Engine as _;
use serde_json::{json, Value};

use crate::state::Daemon;

/// At most this many attachments on one request, and these sizes (the model's own limits, with room).
pub const MAX_FILES: usize = 6;
const MAX_IMAGE: u64 = 4_500_000;
const MAX_PDF: u64 = 20_000_000;
const MAX_TEXT: u64 = 200_000;

fn dir(d: &Daemon) -> PathBuf {
    d.paths.cache_dir.join("attachments")
}

/// The graphical session's environment as systemd has it now (the daemon may have started before the compositor):
/// the file chooser and the clipboard need it.
pub(crate) fn session_env() -> Vec<(String, String)> {
    let out = Command::new("systemctl")
        .args(["--user", "show-environment"])
        .stderr(Stdio::null())
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    out.lines()
        .filter_map(|l| l.split_once('='))
        .filter(|(k, _)| {
            matches!(
                *k,
                "WAYLAND_DISPLAY"
                    | "DISPLAY"
                    | "XDG_RUNTIME_DIR"
                    | "HYPRLAND_INSTANCE_SIGNATURE"
                    | "XAUTHORITY"
            )
        })
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

/// What a file is, for her: image, pdf, text, or other.
pub fn kind_of(path: &Path) -> &'static str {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" => "image",
        "pdf" => "pdf",
        "txt" | "md" | "markdown" | "json" | "csv" | "tsv" | "log" | "yaml" | "yml" | "toml"
        | "xml" | "html" | "css" | "js" | "ts" | "tsx" | "jsx" | "rs" | "py" | "go" | "java"
        | "kt" | "swift" | "c" | "h" | "cpp" | "hpp" | "sh" | "sql" | "rb" | "php" | "ini"
        | "conf" | "env.example" => "text",
        _ => "other",
    }
}

/// An attachment as the console shows it: its path, name, kind and size.
pub fn describe(path: &Path) -> Option<Value> {
    let meta = std::fs::metadata(path).ok().filter(|m| m.is_file())?;
    let name = path.file_name()?.to_string_lossy().into_owned();
    Some(
        json!({"path": path.display().to_string(), "name": name, "kind": kind_of(path), "bytes": meta.len()}),
    )
}

/// Files picked with the file chooser (several at once); none when it is cancelled.
pub fn pick_files() -> Result<Vec<Value>, String> {
    let out = Command::new("zenity")
        .args([
            "--file-selection",
            "--multiple",
            "--separator=\n",
            "--title=Attach to Katniss",
        ])
        .envs(session_env())
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map_err(|e| format!("the file chooser didn't open: {e}"))?;
    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|l| !l.trim().is_empty())
        .filter_map(|l| describe(Path::new(l.trim())))
        .take(MAX_FILES)
        .collect())
}

/// What the clipboard holds, attached: an image (saved), or the files it lists (copied in a file manager). Text is
/// left to the typing line's own paste.
pub fn from_clipboard(d: &Daemon) -> Result<Vec<Value>, String> {
    let env = session_env();
    let types = Command::new("wl-paste")
        .arg("--list-types")
        .envs(env.clone())
        .stderr(Stdio::null())
        .output()
        .map_err(|e| format!("the clipboard can't be read: {e}"))?;
    let types = String::from_utf8_lossy(&types.stdout).into_owned();
    if types.lines().any(|t| t.trim() == "text/uri-list") {
        let out = Command::new("wl-paste")
            .args(["--type", "text/uri-list"])
            .envs(env)
            .stderr(Stdio::null())
            .output()
            .map_err(|e| e.to_string())?;
        return Ok(String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter_map(|l| l.trim().strip_prefix("file://"))
            .map(percent_decode)
            .filter_map(|p| describe(Path::new(&p)))
            .take(MAX_FILES)
            .collect());
    }
    let image = ["image/png", "image/jpeg", "image/webp", "image/gif"]
        .into_iter()
        .find(|t| types.lines().any(|l| l.trim() == *t));
    let Some(mime) = image else {
        return Ok(Vec::new());
    };
    let out = Command::new("wl-paste")
        .args(["--type", mime])
        .envs(env)
        .stderr(Stdio::null())
        .output()
        .map_err(|e| e.to_string())?;
    if out.stdout.is_empty() {
        return Ok(Vec::new());
    }
    let ext = mime.trim_start_matches("image/").replace("jpeg", "jpg");
    let d = dir(d);
    katniss_core::paths::ensure_private_dir(&d).map_err(|e| e.to_string())?;
    prune(&d);
    let path = d.join(format!(
        "clipboard-{}.{ext}",
        chrono::Local::now().format("%Y%m%d-%H%M%S")
    ));
    std::fs::write(&path, &out.stdout).map_err(|e| e.to_string())?;
    Ok(describe(&path).into_iter().collect())
}

/// Clipboard images older than a day go.
fn prune(d: &Path) {
    let Ok(rd) = std::fs::read_dir(d) else {
        return;
    };
    for e in rd.flatten() {
        let old = e
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|a| a.as_secs() > 86_400);
        if old {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `console_attach {paths[] | from: files|clipboard}`: attachments for the person's next typed request (A24, D59).
pub fn op_attach(d: &Daemon, p: &serde_json::Map<String, Value>) -> crate::ops::OpResult {
    let found = if let Some(paths) = p.get("paths").and_then(Value::as_array) {
        let v: Vec<Value> = paths
            .iter()
            .filter_map(Value::as_str)
            .filter_map(|s| describe(Path::new(s)))
            .collect();
        if v.is_empty() {
            return Err((
                katniss_core::proto::Code::NotFound,
                "None of those files exists.".into(),
            ));
        }
        v
    } else {
        match p.get("from").and_then(Value::as_str) {
            Some("clipboard") => from_clipboard(d),
            _ => pick_files(),
        }
        .map_err(|e| (katniss_core::proto::Code::Internal, e))?
    };
    let names: Vec<String> = found
        .iter()
        .filter_map(|a| a["name"].as_str().map(str::to_string))
        .collect();
    let n = crate::assistant::engine::attach(found);
    crate::assistant::engine::attention_changed();
    Ok(json!({"attached": names, "count": n,
              "said": if names.is_empty() { "Nothing to attach.".to_string() } else { format!("Attached {}.", names.join(", ")) }}))
}

/// The parts of her message for these files, and one line saying what came with it (and what couldn't).
pub fn parts(paths: &[String]) -> (Vec<Value>, String) {
    let mut parts = Vec::new();
    let mut said = Vec::new();
    for p in paths.iter().take(MAX_FILES) {
        let path = Path::new(p);
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| p.clone());
        let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        match kind_of(path) {
            "image" if size > 0 && size <= MAX_IMAGE => {
                match std::fs::read(path) {
                    Ok(bytes) => {
                        let ext = path
                            .extension()
                            .and_then(|e| e.to_str())
                            .unwrap_or("png")
                            .to_lowercase();
                        let media = match ext.as_str() {
                            "jpg" | "jpeg" => "image/jpeg",
                            "gif" => "image/gif",
                            "webp" => "image/webp",
                            _ => "image/png",
                        };
                        parts.push(json!({"type": "image", "source": {"type": "base64", "media_type": media,
                        "data": base64::engine::general_purpose::STANDARD.encode(bytes)}}));
                        said.push(format!("{name} (an image)"));
                    }
                    Err(e) => said.push(format!("{name} (couldn't be read: {e})")),
                }
            }
            "pdf" if size > 0 && size <= MAX_PDF => match std::fs::read(path) {
                Ok(bytes) => {
                    parts.push(json!({"type": "document", "source": {"type": "base64", "media_type": "application/pdf",
                        "data": base64::engine::general_purpose::STANDARD.encode(bytes)}, "title": name}));
                    said.push(format!("{name} (a PDF)"));
                }
                Err(e) => said.push(format!("{name} (couldn't be read: {e})")),
            },
            "text" if size <= MAX_TEXT => match std::fs::read(path) {
                Ok(bytes) => {
                    // Redacted like everything else that leaves the machine (§1.6).
                    let text = katniss_core::redact::redact(&String::from_utf8_lossy(&bytes)).text;
                    parts.push(
                        json!({"type": "text", "text": format!("File {name}:\n```\n{text}\n```")}),
                    );
                    said.push(format!("{name} (a text file)"));
                }
                Err(e) => said.push(format!("{name} (couldn't be read: {e})")),
            },
            "image" | "pdf" | "text" => said.push(format!("{name} (too large to send)")),
            _ => said.push(format!(
                "{name} (a file of a kind you can't read; only its name came)"
            )),
        }
    }
    let note = if said.is_empty() {
        String::new()
    } else {
        format!("The person attached: {}.", said.join(", "))
    };
    (parts, note)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attachments_become_parts_by_kind_and_text_is_redacted() {
        let d = std::env::temp_dir().join(format!("katniss-attach-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let png = d.join("shot.png");
        std::fs::write(&png, [0x89, b'P', b'N', b'G', 1, 2, 3]).unwrap();
        let txt = d.join("notes.md");
        std::fs::write(&txt, "the key is AKIAIOSFODNN7EXAMPLE ok").unwrap();
        let doc = d.join("plan.docx");
        std::fs::write(&doc, "zip").unwrap();
        let (parts, note) = parts(&[
            png.display().to_string(),
            txt.display().to_string(),
            doc.display().to_string(),
        ]);
        assert_eq!(parts.len(), 2, "{parts:?}");
        assert_eq!(parts[0]["type"], "image");
        assert_eq!(parts[0]["source"]["media_type"], "image/png");
        assert_eq!(parts[1]["type"], "text");
        assert!(
            !parts[1]["text"]
                .as_str()
                .unwrap()
                .contains("AKIAIOSFODNN7EXAMPLE"),
            "redacted: {}",
            parts[1]["text"]
        );
        assert!(
            note.contains("shot.png (an image)") && note.contains("plan.docx (a file of a kind"),
            "{note}"
        );
        assert_eq!(percent_decode("/home/a%20b/c.png"), "/home/a b/c.png");
        let _ = std::fs::remove_dir_all(&d);
    }
}
