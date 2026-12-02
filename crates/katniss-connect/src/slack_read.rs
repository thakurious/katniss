//! What a file says: the text of a PDF (page by page, OCR for scanned pages), a Word document, a spreadsheet, a slide
//! deck, a text or CSV file, a Slack canvas (HTML), and of an image (OCR). Local programs only (`pdftotext`, `pdftoppm`,
//! `tesseract`, `unzip`), no model, nothing leaves the machine. Used by `slack_file_download` / `slack_file_read`.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use crate::slack_files::run_text;

/// A pre-OCR page with fewer letters than this is "no text": the page is a scan.
const SCANNED_BELOW: usize = 25;
/// How many scanned pages are read by OCR when a file is downloaded (the rest when asked for).
pub const OCR_AT_DOWNLOAD: usize = 10;
/// Spreadsheet rows kept per sheet.
const MAX_ROWS: usize = 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Pdf,
    Docx,
    Xlsx,
    Pptx,
    /// Plain text, CSV, JSON, a Slack snippet, …
    Text,
    /// HTML: a Slack canvas.
    Html,
    Image,
    Audio,
    Video,
    Other,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Pdf => "pdf",
            Kind::Docx => "word document",
            Kind::Xlsx => "spreadsheet",
            Kind::Pptx => "slides",
            Kind::Text => "text",
            Kind::Html => "canvas",
            Kind::Image => "image",
            Kind::Audio => "audio",
            Kind::Video => "video",
            Kind::Other => "other",
        }
    }

    /// Whether its text comes from speech (slow: only when asked for).
    pub fn is_media(self) -> bool {
        matches!(self, Kind::Audio | Kind::Video)
    }
}

/// The kind of a file from what Slack says about it and its name.
pub fn kind_of(name: &str, mimetype: &str, filetype: &str, mode: &str) -> Kind {
    let name = name.to_ascii_lowercase();
    let ext = name.rsplit_once('.').map_or("", |(_, e)| e);
    let m = mimetype.to_ascii_lowercase();
    let ft = filetype.to_ascii_lowercase();
    if m == "application/pdf" || ext == "pdf" {
        Kind::Pdf
    } else if m.contains("wordprocessingml") || matches!(ext, "docx" | "docm" | "dotx") {
        Kind::Docx
    } else if m.contains("spreadsheetml") || matches!(ext, "xlsx" | "xlsm") {
        Kind::Xlsx
    } else if m.contains("presentationml") || matches!(ext, "pptx" | "ppsx") {
        Kind::Pptx
    } else if m == "application/vnd.slack-docs"
        || matches!(ft.as_str(), "quip" | "canvas")
        || m == "text/html"
        || matches!(ext, "html" | "htm")
    {
        Kind::Html
    } else if m.starts_with("image/")
        || matches!(
            ext,
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "tif" | "tiff"
        )
    {
        Kind::Image
    } else if m.starts_with("audio/")
        || matches!(
            ext,
            "mp3" | "m4a" | "wav" | "ogg" | "oga" | "opus" | "flac" | "aac"
        )
    {
        Kind::Audio
    } else if m.starts_with("video/") || matches!(ext, "mp4" | "mov" | "webm" | "mkv" | "m4v") {
        Kind::Video
    } else if m.starts_with("text/")
        || mode == "snippet"
        || matches!(
            ext,
            "txt" | "csv" | "tsv" | "md" | "markdown" | "json" | "xml" | "yaml" | "yml" | "log"
        )
        || matches!(
            ft.as_str(),
            "text" | "csv" | "json" | "xml" | "yaml" | "markdown" | "javascript" | "python" | "sql"
        )
    {
        Kind::Text
    } else {
        Kind::Other
    }
}

// ---- a tiny XML / HTML tokenizer ----------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    /// Name, the attributes as written, whether it closes itself.
    Open(String, String, bool),
    Close(String),
    Text(String),
}

fn unescape(t: &str) -> String {
    if !t.contains('&') {
        return t.to_string();
    }
    let mut out = String::with_capacity(t.len());
    let mut rest = t;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let Some(end) = rest.find(';').filter(|&e| e <= 10) else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let ent = &rest[1..end];
        let ch = match ent {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" | "#39" => Some('\''),
            "nbsp" => Some(' '),
            _ => ent
                .strip_prefix("#x")
                .and_then(|h| u32::from_str_radix(h, 16).ok())
                .or_else(|| ent.strip_prefix('#').and_then(|d| d.parse().ok()))
                .and_then(char::from_u32),
        };
        match ch {
            Some(c) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn tokens(src: &str) -> Vec<Tok> {
    let mut out = Vec::new();
    let mut rest = src;
    while !rest.is_empty() {
        let Some(i) = rest.find('<') else {
            out.push(Tok::Text(unescape(rest)));
            break;
        };
        if i > 0 {
            out.push(Tok::Text(unescape(&rest[..i])));
        }
        rest = &rest[i..];
        if let Some(body) = rest.strip_prefix("<![CDATA[") {
            let end = body.find("]]>").unwrap_or(body.len());
            out.push(Tok::Text(body[..end].to_string()));
            rest = body.get(end + 3..).unwrap_or("");
            continue;
        }
        if rest.starts_with("<!--") {
            rest = rest.find("-->").map_or("", |e| &rest[e + 3..]);
            continue;
        }
        let Some(end) = rest.find('>') else { break };
        let inner = &rest[1..end];
        rest = &rest[end + 1..];
        if inner.starts_with('?') || inner.starts_with('!') {
            continue;
        }
        if let Some(name) = inner.strip_prefix('/') {
            out.push(Tok::Close(name.trim().to_ascii_lowercase()));
            continue;
        }
        let selfclose = inner.ends_with('/');
        let inner = inner.trim_end_matches('/');
        let (name, attrs) = inner.split_once(char::is_whitespace).unwrap_or((inner, ""));
        out.push(Tok::Open(
            name.to_ascii_lowercase(),
            attrs.to_string(),
            selfclose,
        ));
    }
    out
}

/// The value of attribute `key` in the attributes as written.
fn attr(attrs: &str, key: &str) -> Option<String> {
    let mut rest = attrs;
    while let Some(i) = rest.find(key) {
        let before_ok = i == 0 || rest[..i].ends_with(char::is_whitespace);
        let after = &rest[i + key.len()..];
        if before_ok {
            if let Some(v) = after.trim_start().strip_prefix('=') {
                let v = v.trim_start();
                let q = v.chars().next()?;
                if q == '"' || q == '\'' {
                    let body = &v[1..];
                    let end = body.find(q)?;
                    return Some(unescape(&body[..end]));
                }
            }
        }
        rest = after;
    }
    None
}

/// Rows as a Markdown table (the first row is the header).
pub fn md_rows(rows: &[Vec<String>]) -> String {
    let width = rows.iter().map(Vec::len).max().unwrap_or(0);
    if width == 0 {
        return String::new();
    }
    let line = |r: &Vec<String>| {
        let mut cells: Vec<String> = r.iter().map(|c| c.replace('|', "\\|")).collect();
        cells.resize(width, String::new());
        format!("| {} |", cells.join(" | "))
    };
    let mut out = vec![line(&rows[0])];
    out.push(format!("|{}", " --- |".repeat(width)));
    out.extend(rows[1..].iter().map(line));
    out.join("\n")
}

// ---- Word, Excel, PowerPoint --------------------------------------------------------------------------------------

/// A member of an Office file (a zip).
fn member(path: &Path, name: &str) -> Option<String> {
    run_text(
        "unzip",
        &[OsStr::new("-p"), path.as_os_str(), OsStr::new(name)],
    )
}

fn members(path: &Path) -> Vec<String> {
    run_text("unzip", &[OsStr::new("-Z1"), path.as_os_str()])
        .map(|t| t.lines().map(str::to_string).collect())
        .unwrap_or_default()
}

/// The text of a `word/document.xml`: paragraphs, and tables as Markdown tables.
pub fn docx_text(xml: &str) -> String {
    let mut out = String::new();
    let (mut para, mut in_t) = (String::new(), false);
    let mut depth = 0usize;
    let (mut rows, mut row, mut cell): (Vec<Vec<String>>, Vec<String>, String) =
        (Vec::new(), Vec::new(), String::new());
    for t in tokens(xml) {
        match t {
            Tok::Open(n, _, sc) => match n.as_str() {
                "w:t" if !sc => in_t = true,
                "w:tab" => para.push('\t'),
                "w:br" | "w:cr" => para.push('\n'),
                "w:tbl" => depth += 1,
                "w:tr" => row.clear(),
                "w:tc" => cell.clear(),
                _ => {}
            },
            Tok::Close(n) => match n.as_str() {
                "w:t" => in_t = false,
                "w:p" => {
                    let p = para.trim();
                    if depth > 0 {
                        if !cell.is_empty() && !p.is_empty() {
                            cell.push(' ');
                        }
                        cell.push_str(p);
                    } else {
                        out.push_str(p);
                        out.push('\n');
                    }
                    para.clear();
                }
                "w:tc" => row.push(std::mem::take(&mut cell)),
                "w:tr" => rows.push(std::mem::take(&mut row)),
                "w:tbl" => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        out.push_str(&md_rows(&rows));
                        out.push('\n');
                        rows.clear();
                    }
                }
                _ => {}
            },
            Tok::Text(t) if in_t => para.push_str(&t),
            Tok::Text(_) => {}
        }
    }
    out
}

/// The strings of `xl/sharedStrings.xml`.
fn shared_strings(xml: &str) -> Vec<String> {
    let (mut out, mut cur) = (Vec::new(), String::new());
    let (mut in_t, mut phonetic) = (false, false);
    for t in tokens(xml) {
        match t {
            Tok::Open(n, _, false) if n == "t" => in_t = true,
            Tok::Open(n, _, false) if n == "rph" => phonetic = true,
            Tok::Close(n) if n == "t" => in_t = false,
            Tok::Close(n) if n == "rph" => phonetic = false,
            Tok::Close(n) if n == "si" => out.push(std::mem::take(&mut cur)),
            Tok::Text(t) if in_t && !phonetic => cur.push_str(&t),
            _ => {}
        }
    }
    out
}

/// `B7` → column index 1.
fn column(cell_ref: &str) -> usize {
    cell_ref
        .chars()
        .take_while(char::is_ascii_alphabetic)
        .fold(0usize, |n, c| {
            n * 26 + (c.to_ascii_uppercase() as usize - 'A' as usize + 1)
        })
        .saturating_sub(1)
}

/// One worksheet as rows of cells.
fn sheet_rows(xml: &str, shared: &[String]) -> Vec<Vec<String>> {
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let (mut kind, mut col, mut val) = (String::new(), 0usize, String::new());
    let (mut in_v, mut in_t) = (false, false);
    for t in tokens(xml) {
        match t {
            Tok::Open(n, _, false) if n == "row" => row.clear(),
            Tok::Open(n, a, sc) if n == "c" => {
                kind = attr(&a, "t").unwrap_or_default();
                col = attr(&a, "r").map_or(row.len(), |r| column(&r));
                val.clear();
                if sc {
                    place(&mut row, col, String::new());
                }
            }
            Tok::Open(n, _, false) if n == "v" => in_v = true,
            Tok::Open(n, _, false) if n == "t" => in_t = true,
            Tok::Close(n) if n == "v" => in_v = false,
            Tok::Close(n) if n == "t" => in_t = false,
            Tok::Close(n) if n == "c" => {
                let text = match kind.as_str() {
                    "s" => val
                        .trim()
                        .parse::<usize>()
                        .ok()
                        .and_then(|i| shared.get(i).cloned())
                        .unwrap_or_default(),
                    "b" => if val.trim() == "1" { "TRUE" } else { "FALSE" }.to_string(),
                    _ => val.clone(),
                };
                place(&mut row, col, text.trim().to_string());
            }
            Tok::Close(n) if n == "row" => {
                while row.last().is_some_and(String::is_empty) {
                    row.pop();
                }
                if !row.is_empty() && rows.len() < MAX_ROWS {
                    rows.push(std::mem::take(&mut row));
                }
            }
            Tok::Text(t) if in_v || in_t => val.push_str(&t),
            _ => {}
        }
    }
    rows
}

fn place(row: &mut Vec<String>, col: usize, v: String) {
    if row.len() <= col {
        row.resize(col + 1, String::new());
    }
    row[col] = v;
}

/// Each sheet of a workbook as a page: its name and its rows as a table.
pub fn xlsx_pages(path: &Path) -> Vec<String> {
    let shared = member(path, "xl/sharedStrings.xml")
        .map(|x| shared_strings(&x))
        .unwrap_or_default();
    let names: Vec<String> = member(path, "xl/workbook.xml")
        .map(|x| {
            tokens(&x)
                .into_iter()
                .filter_map(|t| match t {
                    Tok::Open(n, a, _) if n == "sheet" => attr(&a, "name"),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default();
    let mut sheets: Vec<(u32, String)> = members(path)
        .into_iter()
        .filter_map(|m| {
            let n = m
                .strip_prefix("xl/worksheets/sheet")?
                .strip_suffix(".xml")?
                .parse()
                .ok()?;
            Some((n, m))
        })
        .collect();
    sheets.sort();
    sheets
        .iter()
        .enumerate()
        .filter_map(|(i, (_, m))| {
            let rows = sheet_rows(&member(path, m)?, &shared);
            let name = names
                .get(i)
                .cloned()
                .unwrap_or_else(|| format!("Sheet {}", i + 1));
            Some(format!("## {name}\n\n{}", md_rows(&rows)))
        })
        .collect()
}

/// Each slide of a deck as a page: its paragraphs.
pub fn pptx_pages(path: &Path) -> Vec<String> {
    let mut slides: Vec<(u32, String)> = members(path)
        .into_iter()
        .filter_map(|m| {
            let n = m
                .strip_prefix("ppt/slides/slide")?
                .strip_suffix(".xml")?
                .parse()
                .ok()?;
            Some((n, m))
        })
        .collect();
    slides.sort();
    slides
        .iter()
        .filter_map(|(_, m)| {
            let xml = member(path, m)?;
            let (mut out, mut para, mut in_t) = (String::new(), String::new(), false);
            for t in tokens(&xml) {
                match t {
                    Tok::Open(n, _, false) if n == "a:t" => in_t = true,
                    Tok::Close(n) if n == "a:t" => in_t = false,
                    Tok::Close(n) if n == "a:p" => {
                        out.push_str(para.trim());
                        out.push('\n');
                        para.clear();
                    }
                    Tok::Text(t) if in_t => para.push_str(&t),
                    _ => {}
                }
            }
            Some(out)
        })
        .collect()
}

// ---- HTML (a Slack canvas) ----------------------------------------------------------------------------------------

/// HTML as plain text and Markdown: headings, lists, tables as tables, no scripts or styles.
pub fn html_text(html: &str) -> String {
    let mut out = String::new();
    let mut line = String::new();
    let mut prefix = "";
    let mut skip = 0usize;
    let mut depth = 0usize;
    let (mut rows, mut row, mut cell): (Vec<Vec<String>>, Vec<String>, String) =
        (Vec::new(), Vec::new(), String::new());
    fn flush(out: &mut String, line: &mut String, prefix: &str) {
        let t = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if !t.is_empty() {
            out.push_str(prefix);
            out.push_str(&t);
            out.push('\n');
        }
        line.clear();
    }
    for t in tokens(html) {
        match t {
            Tok::Open(n, _, sc) => match n.as_str() {
                "script" | "style" | "head" if !sc => skip += 1,
                "table" => {
                    flush(&mut out, &mut line, prefix);
                    depth += 1;
                }
                "tr" => row.clear(),
                "td" | "th" => cell.clear(),
                "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                    flush(&mut out, &mut line, prefix);
                    prefix = match n.as_str() {
                        "h1" => "# ",
                        "h2" => "## ",
                        _ => "### ",
                    };
                }
                "li" => {
                    flush(&mut out, &mut line, prefix);
                    prefix = "- ";
                }
                "p" | "div" | "br" | "ul" | "ol" | "blockquote" | "pre" | "hr" if depth == 0 => {
                    flush(&mut out, &mut line, prefix);
                    if n != "br" {
                        prefix = "";
                    }
                }
                _ => {}
            },
            Tok::Close(n) => match n.as_str() {
                "script" | "style" | "head" => skip = skip.saturating_sub(1),
                "td" | "th" => row.push(cell.split_whitespace().collect::<Vec<_>>().join(" ")),
                "tr" => rows.push(std::mem::take(&mut row)),
                "table" => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        out.push_str(&md_rows(&rows));
                        out.push('\n');
                        rows.clear();
                    }
                }
                "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "li" | "p" | "div" if depth == 0 => {
                    flush(&mut out, &mut line, prefix);
                    prefix = "";
                }
                _ => {}
            },
            Tok::Text(t) if skip == 0 => {
                if depth > 0 {
                    cell.push_str(&t);
                } else {
                    line.push_str(&t);
                }
            }
            Tok::Text(_) => {}
        }
    }
    flush(&mut out, &mut line, prefix);
    out
}

// ---- PDFs and images ----------------------------------------------------------------------------------------------

fn tidy(t: &str) -> String {
    let t = t.lines().map(str::trim_end).collect::<Vec<_>>().join("\n");
    let mut t = t;
    while t.contains("\n\n\n") {
        t = t.replace("\n\n\n", "\n\n");
    }
    t.trim().to_string()
}

/// The text layer of each page (`pdftotext` separates pages with a form feed).
pub fn pdf_pages(path: &Path) -> Option<Vec<String>> {
    let t = run_text(
        "pdftotext",
        &[OsStr::new("-layout"), path.as_os_str(), OsStr::new("-")],
    )?;
    let mut pages: Vec<String> = t.split('\u{c}').map(tidy).collect();
    if pages.last().is_some_and(String::is_empty) {
        pages.pop();
    }
    Some(pages)
}

/// Whether a page's text says nothing (a scan).
pub fn is_scanned(page_text: &str) -> bool {
    page_text.chars().filter(|c| c.is_alphanumeric()).count() < SCANNED_BELOW
}

/// OCR of an image file.
pub fn ocr_image(path: &Path) -> Option<String> {
    let t = run_text(
        "tesseract",
        &[
            path.as_os_str(),
            OsStr::new("stdout"),
            OsStr::new("-l"),
            OsStr::new("eng"),
        ],
    )?;
    Some(tidy(&t))
}

/// OCR of one page (1-based) of a PDF: the page is drawn, then read.
pub fn ocr_pdf_page(path: &Path, page: usize, scratch: &Path) -> Option<String> {
    let _ = std::fs::create_dir_all(scratch);
    let base = scratch.join(format!("page-{}-{page}", std::process::id()));
    let n = page.to_string();
    run_text(
        "pdftoppm",
        &[
            OsStr::new("-r"),
            OsStr::new("200"),
            OsStr::new("-f"),
            OsStr::new(&n),
            OsStr::new("-l"),
            OsStr::new(&n),
            OsStr::new("-png"),
            OsStr::new("-singlefile"),
            path.as_os_str(),
            base.as_os_str(),
        ],
    )?;
    let png: PathBuf = base.with_extension("png");
    let text = ocr_image(&png);
    let _ = std::fs::remove_file(&png);
    text
}

/// The pages of a file's text (not for audio or video: those are transcribed by the caller). A scanned PDF page is read
/// by OCR, the first [`OCR_AT_DOWNLOAD`] of them; the page numbers (1-based) that were read that way come back too.
pub fn extract(path: &Path, kind: Kind, scratch: &Path) -> Option<(Vec<String>, Vec<usize>)> {
    let one = |t: String| Some((vec![tidy(&t)], vec![]));
    match kind {
        Kind::Pdf => {
            let mut pages = pdf_pages(path)?;
            let mut ocr = Vec::new();
            for (i, p) in pages.iter_mut().enumerate() {
                if is_scanned(p) && ocr.len() < OCR_AT_DOWNLOAD {
                    if let Some(t) = ocr_pdf_page(path, i + 1, scratch).filter(|t| !t.is_empty()) {
                        *p = t;
                        ocr.push(i + 1);
                    }
                }
            }
            Some((pages, ocr))
        }
        Kind::Docx => one(docx_text(&member(path, "word/document.xml")?)),
        Kind::Xlsx => {
            let p = xlsx_pages(path);
            (!p.is_empty()).then_some((p, vec![]))
        }
        Kind::Pptx => {
            let p = pptx_pages(path);
            (!p.is_empty()).then_some((p, vec![]))
        }
        Kind::Html => {
            let raw = std::fs::read(path).ok()?;
            one(html_text(&String::from_utf8_lossy(&raw)))
        }
        Kind::Text => {
            let mut buf = Vec::new();
            use std::io::Read;
            std::fs::File::open(path)
                .ok()?
                .take(2 * 1024 * 1024)
                .read_to_end(&mut buf)
                .ok()?;
            one(String::from_utf8_lossy(&buf).into_owned())
        }
        Kind::Image => one(ocr_image(path)?),
        Kind::Audio | Kind::Video | Kind::Other => None,
    }
}

/// A long text as pages of about `size` characters, cut at line ends (for what has no pages of its own).
pub fn chunk_pages(text: &str, size: usize) -> Vec<String> {
    let mut pages = Vec::new();
    let mut cur = String::new();
    for line in text.lines() {
        if !cur.is_empty() && cur.chars().count() + line.chars().count() + 1 > size {
            pages.push(std::mem::take(&mut cur));
        }
        // A single line longer than a page is cut.
        let mut l = line;
        while l.chars().count() > size {
            let cut = l.char_indices().nth(size).map_or(l.len(), |(i, _)| i);
            pages.push(l[..cut].to_string());
            l = &l[cut..];
        }
        if !cur.is_empty() {
            cur.push('\n');
        }
        cur.push_str(l);
    }
    if !cur.is_empty() {
        pages.push(cur);
    }
    pages
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_come_from_the_type_and_the_name() {
        let k = |n, m, f, mode| kind_of(n, m, f, mode);
        assert_eq!(k("a.PDF", "application/pdf", "pdf", ""), Kind::Pdf);
        assert_eq!(k("a.docx", "", "docx", ""), Kind::Docx);
        assert_eq!(
            k(
                "a",
                "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
                "xlsx",
                ""
            ),
            Kind::Xlsx
        );
        assert_eq!(k("a.pptx", "", "", ""), Kind::Pptx);
        assert_eq!(
            k("Canvas", "application/vnd.slack-docs", "quip", ""),
            Kind::Html
        );
        assert_eq!(k("shot.png", "image/png", "png", ""), Kind::Image);
        assert_eq!(k("clip.m4a", "audio/mp4", "m4a", ""), Kind::Audio);
        assert_eq!(k("call.mp4", "video/mp4", "mp4", ""), Kind::Video);
        assert_eq!(k("snippet", "text/plain", "text", "snippet"), Kind::Text);
        assert_eq!(k("rows.csv", "text/csv", "csv", ""), Kind::Text);
        assert_eq!(
            k("a.bin", "application/octet-stream", "binary", ""),
            Kind::Other
        );
    }

    #[test]
    fn a_word_document_reads_as_paragraphs_and_a_table_as_a_table() {
        let xml = r#"<?xml version="1.0"?><w:document><w:body>
          <w:p><w:r><w:t>Master Services Agreement</w:t></w:r></w:p>
          <w:p><w:r><w:t xml:space="preserve">Between </w:t></w:r><w:r><w:t>A &amp; B</w:t></w:r><w:r><w:tab/><w:t>2026</w:t></w:r></w:p>
          <w:tbl><w:tr><w:tc><w:p><w:r><w:t>Fee</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>Cap</w:t></w:r></w:p></w:tc></w:tr>
                 <w:tr><w:tc><w:p><w:r><w:t>10%</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>2x</w:t></w:r></w:p><w:p><w:r><w:t>annual</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
          <w:p><w:r><w:t>End</w:t></w:r></w:p></w:body></w:document>"#;
        assert_eq!(
            docx_text(xml),
            "Master Services Agreement\nBetween A & B\t2026\n| Fee | Cap |\n| --- | --- |\n| 10% | 2x annual |\nEnd\n"
        );
    }

    #[test]
    fn a_sheet_reads_shared_strings_numbers_and_gaps_by_column() {
        let shared = shared_strings(
            r#"<sst><si><t>Name</t></si><si><r><t>Amount</t></r><rPh><t>ignored</t></rPh></si><si><t>Asha</t></si></sst>"#,
        );
        assert_eq!(shared, vec!["Name", "Amount", "Asha"]);
        let xml = r#"<worksheet><sheetData>
          <row r="1"><c r="A1" t="s"><v>0</v></c><c r="C1" t="s"><v>1</v></c></row>
          <row r="2"><c r="A2" t="s"><v>2</v></c><c r="B2"><v>7</v></c><c r="C2" t="inlineStr"><is><t>1,200</t></is></c></row>
          <row r="3"><c r="A3" t="b"><v>1</v></c></row></sheetData></worksheet>"#;
        let rows = sheet_rows(xml, &shared);
        assert_eq!(
            md_rows(&rows),
            "| Name |  | Amount |\n| --- | --- | --- |\n| Asha | 7 | 1,200 |\n| TRUE |  |  |"
        );
        assert_eq!(column("AB12"), 27);
    }

    #[test]
    fn a_canvas_reads_as_markdown_with_its_table() {
        let html = r#"<html><head><style>p{}</style></head><body><h1>Plan</h1><p>Ship &amp; test <b>both</b></p>
            <ul><li>one</li><li>two</li></ul>
            <table><tr><th>Who</th><th>What</th></tr><tr><td>Asha</td><td>fraud <i>table</i></td></tr></table>
            <script>alert(1)</script><p>done</p></body></html>"#;
        assert_eq!(
            html_text(html),
            "# Plan\nShip & test both\n- one\n- two\n| Who | What |\n| --- | --- |\n| Asha | fraud table |\ndone\n"
        );
    }

    #[test]
    fn long_text_is_paged_at_line_ends() {
        let t = "aaaa\nbbbb\ncccc\ndd";
        assert_eq!(chunk_pages(t, 9), vec!["aaaa\nbbbb", "cccc\ndd"]);
        assert_eq!(
            chunk_pages("x".repeat(5).as_str(), 2),
            vec!["xx", "xx", "x"]
        );
        assert!(chunk_pages("", 10).is_empty());
    }

    #[test]
    fn a_page_with_no_letters_is_a_scan() {
        assert!(is_scanned("  \n 12 "));
        assert!(!is_scanned("This agreement is made between the parties"));
    }

    fn has(tool: &str, flag: &str) -> bool {
        std::process::Command::new(tool)
            .arg(flag)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok()
    }

    #[test]
    fn a_scanned_pdf_page_is_read_by_ocr() {
        if !(has("magick", "-version")
            && has("tesseract", "--version")
            && has("pdftoppm", "-v")
            && has("pdftotext", "-v"))
        {
            eprintln!("skipped: magick, tesseract and poppler are needed");
            return;
        }
        let dir = std::env::temp_dir().join(format!("slack-read-ocr-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // A picture of words, as a PDF: it has no text layer.
        let png = dir.join("scan.png");
        let pdf = dir.join("scan.pdf");
        let drawn = std::process::Command::new("magick")
            .args([
                "-size",
                "900x200",
                "xc:white",
                "-pointsize",
                "48",
                "-fill",
                "black",
                "-annotate",
                "+20+110",
                "Indemnity cap is twice the fees",
            ])
            .arg(&png)
            .status()
            .unwrap();
        assert!(drawn.success());
        assert!(std::process::Command::new("magick")
            .arg(&png)
            .arg(&pdf)
            .status()
            .unwrap()
            .success());
        assert!(is_scanned(&pdf_pages(&pdf).unwrap()[0]), "no text layer");
        let (pages, ocr) = extract(&pdf, Kind::Pdf, &dir.join("scratch")).unwrap();
        assert_eq!(ocr, vec![1]);
        assert!(pages[0].to_lowercase().contains("indemnity"), "{pages:?}");
        // The same words in an image file are read too.
        assert!(extract(&png, Kind::Image, &dir).unwrap().0[0]
            .to_lowercase()
            .contains("twice"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
