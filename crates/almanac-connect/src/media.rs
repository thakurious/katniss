//! The files a person picks for a post (A15.2): what kind they are, their size, pixels and length, and their sha256,
//! read from the file itself (image headers) or with `ffprobe` (video). Nothing is changed; the only file Almanac
//! writes is a still frame of a video for the preview, under the cache.

use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};

use almanac_core::social::MediaInfo;
use serde_json::Value;
use sha2::{Digest, Sha256};

/// The sha256 of a file, read in 1 MiB chunks.
pub fn sha256_file(path: &Path) -> Result<(String, u64), String> {
    let mut f = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    let mut total = 0u64;
    loop {
        let n = f.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        total += n as u64;
        h.update(&buf[..n]);
    }
    let hex: String = h.finalize().iter().map(|b| format!("{b:02x}")).collect();
    Ok((hex, total))
}

fn be16(b: &[u8], i: usize) -> Option<u32> {
    Some(u32::from(u16::from_be_bytes([*b.get(i)?, *b.get(i + 1)?])))
}

fn le16(b: &[u8], i: usize) -> Option<u32> {
    Some(u32::from(u16::from_le_bytes([*b.get(i)?, *b.get(i + 1)?])))
}

fn be32(b: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_be_bytes([
        *b.get(i)?,
        *b.get(i + 1)?,
        *b.get(i + 2)?,
        *b.get(i + 3)?,
    ]))
}

/// `(mime, width, height)` of an image from its first bytes; `None` when it isn't one Almanac knows.
pub fn image_header(head: &[u8]) -> Option<(&'static str, Option<u32>, Option<u32>)> {
    if head.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some(("image/png", be32(head, 16), be32(head, 20)));
    }
    if head.starts_with(b"GIF87a") || head.starts_with(b"GIF89a") {
        return Some(("image/gif", le16(head, 6), le16(head, 8)));
    }
    if head.len() >= 12 && &head[0..4] == b"RIFF" && &head[8..12] == b"WEBP" {
        return Some(("image/webp", None, None));
    }
    if head.starts_with(&[0xFF, 0xD8]) {
        // Walk the segments to the first frame header (SOF0–SOF15 except DHT, JPG and DAC).
        let mut i = 2;
        while i + 3 < head.len() {
            if head[i] != 0xFF {
                i += 1;
                continue;
            }
            let marker = head[i + 1];
            if marker == 0xFF {
                i += 1;
                continue;
            }
            if (0xD0..=0xD9).contains(&marker) || marker == 0x01 {
                i += 2;
                continue;
            }
            let len = be16(head, i + 2)? as usize;
            if (0xC0..=0xCF).contains(&marker) && ![0xC4, 0xC8, 0xCC].contains(&marker) {
                return Some(("image/jpeg", be16(head, i + 7), be16(head, i + 5)));
            }
            i += 2 + len;
        }
        return Some(("image/jpeg", None, None));
    }
    None
}

/// `video/mp4`, `video/quicktime` or `video/webm` from a file's first bytes.
pub fn video_header(head: &[u8]) -> Option<&'static str> {
    if head.len() >= 12 && &head[4..8] == b"ftyp" {
        return Some(if &head[8..12] == b"qt  " {
            "video/quicktime"
        } else {
            "video/mp4"
        });
    }
    if head.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) {
        return Some("video/webm");
    }
    None
}

/// What `ffprobe` says about a video: `(duration_ms, width, height, codec)`.
pub type Probe = (Option<i64>, Option<u32>, Option<u32>, Option<String>);

pub fn probe_video(path: &Path) -> Result<Probe, String> {
    let out = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-print_format",
            "json",
            "-show_format",
            "-show_streams",
        ])
        .arg(path)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("ffprobe isn't available ({e}): install ffmpeg"))?;
    if !out.status.success() {
        return Err(format!(
            "ffprobe couldn't read {}: {}",
            path.display(),
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    parse_probe(&String::from_utf8_lossy(&out.stdout))
}

pub fn parse_probe(json: &str) -> Result<Probe, String> {
    let v: Value = serde_json::from_str(json).map_err(|e| format!("ffprobe: {e}"))?;
    let duration = v["format"]["duration"]
        .as_str()
        .and_then(|d| d.parse::<f64>().ok())
        .map(|s| (s * 1000.0).round() as i64);
    let video = v["streams"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|s| s["codec_type"] == "video");
    let dim = |k: &str| video.and_then(|s| s[k].as_u64()).map(|x| x as u32);
    Ok((
        duration,
        dim("width"),
        dim("height"),
        video
            .and_then(|s| s["codec_name"].as_str())
            .map(str::to_string),
    ))
}

/// Reads one picked file. A file that isn't an image or video Almanac knows is refused with the reason.
pub fn inspect(path: &Path) -> Result<MediaInfo, String> {
    let shown = path.display().to_string();
    if almanac_core::redact::is_secret_file(&shown) {
        return Err(format!("{shown}: not a media file"));
    }
    let meta = std::fs::metadata(path).map_err(|e| format!("{shown}: {e}"))?;
    if !meta.is_file() {
        return Err(format!("{shown}: not a file"));
    }
    let mut head = vec![0u8; 64 * 1024];
    let n = std::fs::File::open(path)
        .and_then(|mut f| f.read(&mut head))
        .map_err(|e| format!("{shown}: {e}"))?;
    head.truncate(n);
    let (sha256, bytes) = sha256_file(path)?;
    if let Some((mime, width, height)) = image_header(&head) {
        return Ok(MediaInfo {
            path: shown,
            sha256,
            bytes,
            kind: "image".into(),
            mime: mime.into(),
            width,
            height,
            duration_ms: None,
            video_codec: None,
        });
    }
    if let Some(mime) = video_header(&head) {
        let (duration_ms, width, height, codec) = probe_video(path)?;
        return Ok(MediaInfo {
            path: shown,
            sha256,
            bytes,
            kind: "video".into(),
            mime: mime.into(),
            width,
            height,
            duration_ms,
            video_codec: codec,
        });
    }
    Err(format!(
        "{}: not an image (JPG, PNG, GIF) or a video (MP4) Almanac can post",
        almanac_core::social::file_name(&shown)
    ))
}

/// One still frame of a video (at 1 s, or the start of a shorter one), 640 px wide, for the preview.
pub fn poster_frame(video: &Path, out: &Path) -> Result<(), String> {
    if let Some(dir) = out.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    for at in ["1", "0"] {
        let ok = Command::new("ffmpeg")
            .args(["-y", "-v", "error", "-ss", at, "-i"])
            .arg(video)
            .args(["-frames:v", "1", "-vf", "scale=640:-2"])
            .arg(out)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map_err(|e| format!("ffmpeg isn't available ({e})"))?
            .success();
        if ok && out.exists() {
            return Ok(());
        }
    }
    Err(format!(
        "ffmpeg couldn't take a frame of {}",
        video.display()
    ))
}

/// A picture or video found in the media folders, for "Recent media" and the composer's choices.
#[derive(Debug, Clone, PartialEq)]
pub struct Recent {
    pub path: std::path::PathBuf,
    pub kind: &'static str,
    pub bytes: u64,
    /// Seconds since the epoch.
    pub modified: i64,
}

/// What a file's extension says it is: an image or video LinkedIn can take, else `None`.
pub fn kind_by_extension(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "jpg" | "jpeg" | "png" | "gif" => Some("image"),
        "mp4" | "m4v" | "mov" => Some("video"),
        _ => None,
    }
}

/// The newest images and videos under `dirs` (three folders deep, hidden folders skipped), newest first; `needle`
/// keeps those whose file name contains it (any case). Only names and sizes are read, never the files.
pub fn recent(dirs: &[std::path::PathBuf], needle: &str, limit: usize) -> Vec<Recent> {
    const DEPTH: usize = 3;
    const MAX_SEEN: usize = 20_000;
    let needle = needle.trim().to_lowercase();
    let mut out = Vec::new();
    let mut seen = 0usize;
    let mut stack: Vec<(std::path::PathBuf, usize)> = dirs.iter().map(|d| (d.clone(), 0)).collect();
    while let Some((dir, depth)) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in entries.flatten() {
            seen += 1;
            if seen > MAX_SEEN {
                break;
            }
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with('.') {
                continue;
            }
            let Ok(ft) = e.file_type() else { continue };
            let path = e.path();
            if ft.is_dir() {
                if depth < DEPTH {
                    stack.push((path, depth + 1));
                }
                continue;
            }
            if !ft.is_file() || almanac_core::redact::is_secret_file(&path.display().to_string()) {
                continue;
            }
            let Some(kind) = kind_by_extension(&path) else {
                continue;
            };
            if !needle.is_empty() && !name.to_lowercase().contains(&needle) {
                continue;
            }
            let Ok(meta) = e.metadata() else { continue };
            let modified = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_secs() as i64);
            out.push(Recent {
                path,
                kind,
                bytes: meta.len(),
                modified,
            });
        }
    }
    out.sort_by(|a, b| {
        b.modified
            .cmp(&a.modified)
            .then_with(|| a.path.cmp(&b.path))
    });
    out.dedup_by(|a, b| a.path == b.path);
    out.truncate(limit);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_headers_give_type_and_size() {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        png.extend_from_slice(&1200u32.to_be_bytes());
        png.extend_from_slice(&630u32.to_be_bytes());
        assert_eq!(
            image_header(&png),
            Some(("image/png", Some(1200), Some(630)))
        );
        let mut gif = b"GIF89a".to_vec();
        gif.extend_from_slice(&320u16.to_le_bytes());
        gif.extend_from_slice(&200u16.to_le_bytes());
        assert_eq!(
            image_header(&gif),
            Some(("image/gif", Some(320), Some(200)))
        );
        // SOI, an APP0 segment, then SOF0 with height 480 and width 640.
        let mut jpg = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x04, 0x00, 0x00];
        jpg.extend_from_slice(&[0xFF, 0xC0, 0x00, 0x11, 0x08, 0x01, 0xE0, 0x02, 0x80]);
        assert_eq!(
            image_header(&jpg),
            Some(("image/jpeg", Some(640), Some(480)))
        );
        assert_eq!(
            image_header(b"RIFF\0\0\0\0WEBPVP8 "),
            Some(("image/webp", None, None))
        );
        assert_eq!(image_header(b"hello"), None);
        assert_eq!(video_header(b"\0\0\0\x20ftypisom\0\0"), Some("video/mp4"));
        assert_eq!(
            video_header(b"\0\0\0\x14ftypqt  \0\0"),
            Some("video/quicktime")
        );
        assert_eq!(video_header(b"plain"), None);
    }

    #[test]
    fn ffprobe_output_is_read() {
        let j = r#"{"streams":[{"codec_type":"audio","codec_name":"aac"},{"codec_type":"video","codec_name":"h264","width":1280,"height":720}],
                    "format":{"duration":"4.010000"}}"#;
        assert_eq!(
            parse_probe(j).unwrap(),
            (Some(4010), Some(1280), Some(720), Some("h264".into()))
        );
    }

    #[test]
    fn a_real_png_is_inspected_and_hashed() {
        let dir = std::env::temp_dir().join(format!("almanac-media-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("a.png");
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        png.extend_from_slice(&64u32.to_be_bytes());
        png.extend_from_slice(&32u32.to_be_bytes());
        std::fs::write(&p, &png).unwrap();
        let m = inspect(&p).unwrap();
        assert_eq!(
            (m.kind.as_str(), m.mime.as_str(), m.width, m.height),
            ("image", "image/png", Some(64), Some(32))
        );
        assert_eq!(m.bytes, png.len() as u64);
        assert_eq!(m.sha256.len(), 64);
        std::fs::write(dir.join("notes.txt"), "hi").unwrap();
        assert!(inspect(&dir.join("notes.txt"))
            .unwrap_err()
            .contains("not an image"));
        assert!(inspect(&dir.join("missing.png")).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn recent_media_is_newest_first_by_name_and_skips_hidden_and_other_files() {
        let dir = std::env::temp_dir().join(format!("almanac-recent-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("Screenshots")).unwrap();
        std::fs::create_dir_all(dir.join(".thumbs")).unwrap();
        let mk = |rel: &str, secs: u64| {
            let p = dir.join(rel);
            std::fs::write(&p, b"x").unwrap();
            let t = std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs);
            std::fs::File::options()
                .write(true)
                .open(&p)
                .unwrap()
                .set_modified(t)
                .unwrap();
        };
        mk("old.png", 1_000);
        mk("Screenshots/new shot.PNG", 3_000);
        mk("demo.mp4", 2_000);
        mk("notes.txt", 4_000);
        mk(".thumbs/hidden.png", 5_000);
        let all = recent(std::slice::from_ref(&dir), "", 10);
        let names: Vec<String> = all
            .iter()
            .map(|r| r.path.file_name().unwrap().to_string_lossy().to_string())
            .collect();
        assert_eq!(names, ["new shot.PNG", "demo.mp4", "old.png"]);
        assert_eq!(all[1].kind, "video");
        assert_eq!(recent(std::slice::from_ref(&dir), "SHOT", 10).len(), 1);
        assert_eq!(recent(std::slice::from_ref(&dir), "", 1).len(), 1);
        assert!(recent(&[dir.join("missing")], "", 10).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
