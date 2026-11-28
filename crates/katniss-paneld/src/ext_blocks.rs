//! Blocks an extension sends itself (protocol v5, Phase 17.G; `EXTENSIONS.md` §Protocol v5). katniss-paneld writes blocks for
//! Markdown (`blocks.rs`); an extension may instead send `preview.blocks` with the v5 kinds (callout, sources,
//! transcript, diff, mail, turn, properties, and with `ext-ui-4` timeline, metrics and image) beside the 17.D ones. They are kept, never replaced, but cleaned here so
//! the panel only ever sees the contract's shapes: unknown kinds and fields are dropped, plain-text fields stay
//! strings, and every inline `html` is cut down to the contract's tags (`<b> <i> <s> <code> <a href> <cite>N</cite>
//! <br>`); anything else in it becomes escaped text, so no extension can make Qt's rich text load an image or a style.

use serde_json::{json, Map, Value};
use std::path::Path;

/// How deep blocks may nest (a list in a quote in a mail …).
const MAX_DEPTH: usize = 6;
/// Items of one sources, diff or properties block; segments of one transcript.
const MAX_ITEMS: usize = 64;
const MAX_SEGMENTS: usize = 4000;
/// Tones a callout may take.
const CALLOUT_TONES: &[&str] = &["info", "warning", "danger", "neutral"];
/// Tones a property may take: the v4 names and the design system's.
const PROPERTY_TONES: &[&str] = &[
    "ok", "warn", "muted", "accent", "blue", "success", "warning", "info", "danger",
];
/// Rows of one timeline (more are cut and counted in `more`), tiles of one metrics block, samples of one sparkline.
const MAX_TIMELINE: usize = 500;
const MAX_METRICS: usize = 16;
const MAX_SPARKLINE: usize = 120;
/// An image block's height bounds in px (the panel's 1×; the default is the panel's when absent).
const IMAGE_HEIGHT: (u64, u64) = (48, 1200);
/// What an image block may point at: the formats Qt decodes here, by extension.
const IMAGE_EXTS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "bmp"];

/// Cleans an extension's block list; `None` when it isn't a list.
pub fn clean_blocks(v: &Value) -> Option<Value> {
    v.as_array().map(|list| Value::Array(blocks(list, 0)))
}

fn blocks(list: &[Value], depth: usize) -> Vec<Value> {
    if depth > MAX_DEPTH {
        return Vec::new();
    }
    list.iter().filter_map(|b| block(b, depth)).collect()
}

fn s(v: &Value, key: &str) -> String {
    match v.get(key) {
        Some(Value::String(t)) => t.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn html(v: &Value, key: &str) -> String {
    sanitize_inline(&s(v, key))
}

fn arr<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v.get(key)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

fn strings(v: &Value, key: &str) -> Vec<Value> {
    arr(v, key)
        .iter()
        .filter_map(|x| x.as_str().map(|t| json!(t)))
        .take(MAX_ITEMS)
        .collect()
}

fn block(b: &Value, depth: usize) -> Option<Value> {
    let kind = b.get("type")?.as_str()?;
    let nested = |key: &str| Value::Array(blocks(arr(b, key), depth + 1));
    Some(match kind {
        "heading" => {
            let level = b.get("level").and_then(Value::as_u64).unwrap_or(2);
            json!({"type": "heading", "level": level.clamp(1, 6), "html": html(b, "html")})
        }
        "paragraph" => json!({"type": "paragraph", "html": html(b, "html")}),
        "list" => {
            let items: Vec<Value> = arr(b, "items")
                .iter()
                .map(|it| {
                    let checked = it.get("checked").and_then(Value::as_bool);
                    json!({"html": html(it, "html"), "checked": checked,
                           "blocks": blocks(arr(it, "blocks"), depth + 1)})
                })
                .collect();
            json!({"type": "list", "ordered": b.get("ordered").and_then(Value::as_bool).unwrap_or(false),
                   "start": b.get("start").and_then(Value::as_u64).unwrap_or(1), "items": items})
        }
        "code" => json!({"type": "code", "lang": s(b, "lang"), "text": s(b, "text")}),
        "quote" => json!({"type": "quote", "blocks": nested("blocks")}),
        "table" => {
            let header: Vec<Value> = arr(b, "header")
                .iter()
                .map(|h| json!(sanitize_inline(h.as_str().unwrap_or(""))))
                .collect();
            let cols = header.len();
            let align: Vec<Value> = (0..cols)
                .map(|c| {
                    let a = arr(b, "align")
                        .get(c)
                        .and_then(Value::as_str)
                        .unwrap_or("none");
                    json!(if ["left", "center", "right"].contains(&a) {
                        a
                    } else {
                        "none"
                    })
                })
                .collect();
            let rows: Vec<Value> = arr(b, "rows")
                .iter()
                .map(|r| {
                    let cells = r.as_array().map_or(&[][..], Vec::as_slice);
                    Value::Array(
                        (0..cols)
                            .map(|c| {
                                json!(sanitize_inline(
                                    cells.get(c).and_then(Value::as_str).unwrap_or("")
                                ))
                            })
                            .collect(),
                    )
                })
                .collect();
            json!({"type": "table", "align": align, "header": header, "rows": rows})
        }
        "divider" => json!({"type": "divider"}),
        "callout" => {
            let tone = b.get("tone").and_then(Value::as_str).unwrap_or("neutral");
            let tone = if CALLOUT_TONES.contains(&tone) {
                tone
            } else {
                "neutral"
            };
            let mut out = Map::new();
            out.insert("type".into(), json!("callout"));
            out.insert("tone".into(), json!(tone));
            if b.get("title")
                .and_then(Value::as_str)
                .is_some_and(|t| !t.is_empty())
            {
                out.insert("title".into(), json!(html(b, "title")));
            }
            out.insert("html".into(), json!(html(b, "html")));
            Value::Object(out)
        }
        "sources" => json!({"type": "sources", "items": sources(arr(b, "items"))}),
        "transcript" => {
            let segments: Vec<Value> = arr(b, "segments")
                .iter()
                .take(MAX_SEGMENTS)
                .map(|g| {
                    let mut out = Map::new();
                    let t = s(g, "t");
                    let t = if t.is_empty() {
                        g.get("t_ms")
                            .and_then(Value::as_u64)
                            .map(clock)
                            .unwrap_or_default()
                    } else {
                        t
                    };
                    out.insert("t".into(), json!(t));
                    out.insert("speaker".into(), json!(s(g, "speaker")));
                    if let Some(i) = g.get("speaker_index").and_then(Value::as_u64) {
                        out.insert("speaker_index".into(), json!(i));
                    }
                    let text = if g.get("html").is_some() {
                        html(g, "html")
                    } else {
                        escape(&s(g, "text"))
                    };
                    out.insert("html".into(), json!(text));
                    out.insert(
                        "hit".into(),
                        json!(g.get("hit").and_then(Value::as_bool).unwrap_or(false)),
                    );
                    Value::Object(out)
                })
                .collect();
            json!({"type": "transcript", "segments": segments})
        }
        "diff" => {
            let rows: Vec<Value> = arr(b, "rows")
                .iter()
                .filter(|r| r.get("label").and_then(Value::as_str).is_some())
                .take(MAX_ITEMS)
                .map(|r| {
                    let mut out = Map::new();
                    out.insert("label".into(), json!(s(r, "label")));
                    if r.get("old").is_some_and(|o| o.is_string() || o.is_number()) {
                        out.insert("old".into(), json!(s(r, "old")));
                    }
                    out.insert("new".into(), json!(s(r, "new")));
                    Value::Object(out)
                })
                .collect();
            json!({"type": "diff", "rows": rows})
        }
        "mail" => json!({"type": "mail", "from": s(b, "from"), "to": strings(b, "to"),
                         "cc": strings(b, "cc"), "subject": s(b, "subject"), "date": s(b, "date"),
                         "collapsed": b.get("collapsed").and_then(Value::as_bool).unwrap_or(false),
                         "blocks": nested("blocks")}),
        "turn" => json!({"type": "turn", "question": s(b, "question")}),
        "properties" => {
            let items: Vec<Value> = arr(b, "items")
                .iter()
                .filter(|p| !s(p, "label").is_empty())
                .take(MAX_ITEMS)
                .map(|p| {
                    let mut out = Map::new();
                    out.insert("label".into(), json!(s(p, "label")));
                    out.insert("value".into(), json!(s(p, "value")));
                    if let Some(t) = p
                        .get("tone")
                        .and_then(Value::as_str)
                        .filter(|t| PROPERTY_TONES.contains(t))
                    {
                        out.insert("tone".into(), json!(t));
                    }
                    let note = s(p, "note");
                    if !note.is_empty() {
                        out.insert("note".into(), json!(note));
                    }
                    Value::Object(out)
                })
                .collect();
            json!({"type": "properties", "items": items})
        }
        "timeline" => timeline(b),
        "metrics" => metrics(b),
        "image" => image(b),
        _ => return None,
    })
}

/// The fixed tones of a timeline row or a metric tile (contract 17.Q §1), the v4 names mapped onto them; `None` for
/// anything else.
fn tone(v: &Value) -> Option<&'static str> {
    Some(match v.get("tone")?.as_str()? {
        "accent" => "accent",
        "success" | "ok" => "success",
        "warning" | "warn" => "warning",
        "danger" => "danger",
        "info" | "blue" => "info",
        "neutral" | "muted" => "neutral",
        _ => return None,
    })
}

/// A Lucide icon name as the panel looks it up (lower-case words and dashes), else `None`.
fn icon_name(v: &Value) -> Option<String> {
    let name = v.get("icon")?.as_str()?;
    let ok = !name.is_empty()
        && name.len() <= 48
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    ok.then(|| name.to_string())
}

/// Inline Markdown (a timeline title) as H: one paragraph's inline HTML from katniss-paneld's own parser, or the text escaped
/// when it would parse as anything else (`- x`, `# x`, `1. x` stay literal).
fn inline_markdown(md: &str) -> String {
    let parsed = crate::blocks::markdown_to_blocks(md);
    match parsed.as_array().map(Vec::as_slice) {
        Some([one]) if one["type"] == "paragraph" => {
            sanitize_inline(one["html"].as_str().unwrap_or(""))
        }
        _ => escape(md.trim()),
    }
}

/// `timeline`: `{items: [{time, title (inline Markdown) | html (H), meta?, icon?, tone?}]}`, ≤ 500 rows; what is cut
/// is counted in `more`. Rows without a time and a title are dropped.
fn timeline(b: &Value) -> Value {
    let given: Vec<&Value> = arr(b, "items")
        .iter()
        .filter(|it| !s(it, "title").trim().is_empty() || !s(it, "html").trim().is_empty())
        .collect();
    let items: Vec<Value> = given
        .iter()
        .take(MAX_TIMELINE)
        .map(|it| {
            let mut out = Map::new();
            out.insert("time".into(), json!(s(it, "time")));
            let h = if it.get("html").and_then(Value::as_str).is_some() {
                html(it, "html")
            } else {
                inline_markdown(&s(it, "title"))
            };
            out.insert("html".into(), json!(h));
            let meta = s(it, "meta");
            if !meta.is_empty() {
                out.insert("meta".into(), json!(meta));
            }
            if let Some(i) = icon_name(it) {
                out.insert("icon".into(), json!(i));
            }
            if let Some(t) = tone(it) {
                out.insert("tone".into(), json!(t));
            }
            Value::Object(out)
        })
        .collect();
    let more = given.len().saturating_sub(MAX_TIMELINE);
    json!({"type": "timeline", "items": items, "more": more})
}

/// `metrics`: `{items: [{label, value, tone?, hint?, sparkline?: [number]}]}`, ≤ 16 tiles with a label; a sparkline
/// keeps its last 120 finite numbers.
fn metrics(b: &Value) -> Value {
    let items: Vec<Value> = arr(b, "items")
        .iter()
        .filter(|m| !s(m, "label").is_empty())
        .take(MAX_METRICS)
        .map(|m| {
            let mut out = Map::new();
            out.insert("label".into(), json!(s(m, "label")));
            out.insert("value".into(), json!(s(m, "value")));
            if let Some(t) = tone(m) {
                out.insert("tone".into(), json!(t));
            }
            let hint = s(m, "hint");
            if !hint.is_empty() {
                out.insert("hint".into(), json!(hint));
            }
            let samples: Vec<f64> = arr(m, "sparkline")
                .iter()
                .filter_map(Value::as_f64)
                .filter(|x| x.is_finite())
                .collect();
            if !samples.is_empty() {
                let from = samples.len().saturating_sub(MAX_SPARKLINE);
                out.insert("sparkline".into(), json!(samples[from..]));
            }
            Value::Object(out)
        })
        .collect();
    json!({"type": "metrics", "items": items})
}

/// `image`: `{path, alt, max_height?}`. Only a local absolute path to a file katniss-paneld can `stat`, with an image
/// extension, is kept (`file` is read as `path`; a `file://` URL as its path); anything else (a URL, a relative
/// path, a missing file, a folder) keeps the block with `path: ""`, which the panel draws as its error state with the
/// alt text. `max_height` is clamped to 48–1200 px.
fn image(b: &Value) -> Value {
    let given = b
        .get("path")
        .or_else(|| b.get("file"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let path = local_image(given).unwrap_or_default();
    let mut out = Map::new();
    out.insert("type".into(), json!("image"));
    out.insert("path".into(), json!(path));
    out.insert("alt".into(), json!(s(b, "alt")));
    if let Some(h) = b.get("max_height").and_then(Value::as_f64) {
        if h.is_finite() {
            let h = (h.max(0.0).round() as u64).clamp(IMAGE_HEIGHT.0, IMAGE_HEIGHT.1);
            out.insert("max_height".into(), json!(h));
        }
    }
    Value::Object(out)
}

fn local_image(given: &str) -> Option<String> {
    // A `file://` URL is taken as its path only when nothing in it is percent-encoded (no decoding here).
    let p = match given.strip_prefix("file://") {
        Some(rest) if rest.contains('%') => return None,
        Some(rest) => rest,
        None => given,
    };
    if !p.starts_with('/') || p.contains('\0') || p.split('/').any(|seg| seg == "..") {
        return None;
    }
    let ext = Path::new(p).extension()?.to_str()?.to_ascii_lowercase();
    if !IMAGE_EXTS.contains(&ext.as_str()) {
        return None;
    }
    std::fs::metadata(p).ok().filter(|m| m.is_file())?;
    Some(p.to_string())
}

/// A list of sources (a `sources` block, or an `ext_text` part): `{n, title, meta?, kind?, target?}`, the title
/// required; `n` defaults to the position (1-based).
pub fn sources(list: &[Value]) -> Vec<Value> {
    list.iter()
        .filter(|x| {
            x.get("title")
                .and_then(Value::as_str)
                .is_some_and(|t| !t.is_empty())
        })
        .take(MAX_ITEMS)
        .enumerate()
        .map(|(i, x)| {
            let mut out = Map::new();
            let n = x.get("n").and_then(Value::as_u64).unwrap_or(i as u64 + 1);
            out.insert("n".into(), json!(n));
            out.insert("title".into(), json!(s(x, "title")));
            for key in ["meta", "kind", "target"] {
                let v = s(x, key);
                if !v.is_empty() {
                    out.insert(key.into(), json!(v));
                }
            }
            Value::Object(out)
        })
        .collect()
}

/// `mm:ss`, `h:mm:ss` past an hour.
fn clock(ms: u64) -> String {
    let t = ms / 1000;
    let (h, m, sec) = (t / 3600, (t / 60) % 60, t % 60);
    if h > 0 {
        format!("{h}:{m:02}:{sec:02}")
    } else {
        format!("{m:02}:{sec:02}")
    }
}

fn escape(t: &str) -> String {
    let mut out = String::with_capacity(t.len());
    for c in t.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            c => out.push(c),
        }
    }
    out
}

/// Inline HTML cut down to the contract (17.D §1, H): the allowed tags pass, entities pass, every other `<`, `>` and
/// bare `&` is escaped.
pub fn sanitize_inline(h: &str) -> String {
    const TAGS: &[&str] = &[
        "<b>", "</b>", "<i>", "</i>", "<s>", "</s>", "<code>", "</code>", "</a>", "<br>",
    ];
    let mut out = String::with_capacity(h.len());
    let mut i = 0;
    while i < h.len() {
        let rest = &h[i..];
        let c = rest.chars().next().expect("in bounds");
        if c == '<' {
            if let Some(t) = TAGS.iter().find(|t| rest.starts_with(**t)) {
                out.push_str(t);
                i += t.len();
                continue;
            }
            if rest.starts_with("<br/>") || rest.starts_with("<br />") {
                out.push_str("<br>");
                i += if rest.starts_with("<br/>") { 5 } else { 6 };
                continue;
            }
            if let Some(body) = rest.strip_prefix("<cite>") {
                let digits: String = body.chars().take_while(char::is_ascii_digit).collect();
                if !digits.is_empty() && body[digits.len()..].starts_with("</cite>") {
                    out.push_str(&format!("<cite>{digits}</cite>"));
                    i += 6 + digits.len() + 7;
                    continue;
                }
            }
            if let Some(body) = rest.strip_prefix("<a href=\"") {
                if let Some(end) = body.find('"') {
                    let url = &body[..end];
                    if !url.contains(['<', '>']) && body[end..].starts_with("\">") {
                        out.push_str("<a href=\"");
                        out.push_str(url);
                        out.push_str("\">");
                        i += 9 + end + 2;
                        continue;
                    }
                }
            }
            out.push_str("&lt;");
        } else if c == '>' {
            out.push_str("&gt;");
        } else if c == '&' {
            if entity_len(rest).is_some() {
                out.push('&');
            } else {
                out.push_str("&amp;");
            }
        } else {
            out.push(c);
        }
        i += c.len_utf8();
    }
    out
}

/// The length of an entity (`&amp;`, `&#39;`, `&#x2014;`) at the start of `s`, if one is there.
fn entity_len(s: &str) -> Option<usize> {
    let body = s.strip_prefix('&')?;
    let end = body.find(';')?;
    let name = &body[..end];
    let ok = if let Some(num) = name.strip_prefix("#x").or_else(|| name.strip_prefix("#X")) {
        !num.is_empty() && num.len() <= 6 && num.chars().all(|c| c.is_ascii_hexdigit())
    } else if let Some(num) = name.strip_prefix('#') {
        !num.is_empty() && num.len() <= 7 && num.chars().all(|c| c.is_ascii_digit())
    } else {
        !name.is_empty() && name.len() <= 10 && name.chars().all(|c| c.is_ascii_alphanumeric())
    };
    ok.then_some(end + 2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inline_html_keeps_the_contract_tags_and_escapes_the_rest() {
        assert_eq!(
            sanitize_inline("<b>Paygate</b> &amp; <i>UPI</i><cite>4</cite> <a href=\"https://x.y/?a=1\">PR</a><br/>"),
            "<b>Paygate</b> &amp; <i>UPI</i><cite>4</cite> <a href=\"https://x.y/?a=1\">PR</a><br>"
        );
        assert_eq!(
            sanitize_inline("<img src=\"/etc/x.png\"> <span style=\"color:red\">x</span> a < b && c > d"),
            "&lt;img src=\"/etc/x.png\"&gt; &lt;span style=\"color:red\"&gt;x&lt;/span&gt; a &lt; b &amp;&amp; c &gt; d"
        );
        assert_eq!(
            sanitize_inline("<cite>x</cite>"),
            "&lt;cite&gt;x&lt;/cite&gt;"
        );
        assert_eq!(
            sanitize_inline("<a href=\"x\" onclick=\"y\">z</a>"),
            "&lt;a href=\"x\" onclick=\"y\"&gt;z</a>"
        );
    }

    #[test]
    fn the_v5_blocks_are_kept_in_their_shapes() {
        let got = clean_blocks(&json!([
            {"type": "turn", "question": "Which payment providers do we use?"},
            {"type": "callout", "tone": "loud", "title": "<b>Heads up</b>", "html": "Nothing <img> here"},
            {"type": "sources", "items": [{"n": 4, "title": "Subscription picker", "meta": "Session · 14 Sep", "junk": 1},
                                          {"title": ""}, {"title": "Play Billing", "kind": "commit"}]},
            {"type": "transcript", "segments": [{"t": "03:12", "speaker": "Jazer", "speaker_index": 1, "html": "The <b>royalty</b> reports"},
                                                {"t_ms": 3_726_000u64, "speaker": "Alex", "text": "a < b", "hit": true}]},
            {"type": "diff", "rows": [{"label": "Status", "old": "In Progress", "new": "Done"}, {"label": "Due", "new": "Fri"}, {"new": "x"}]},
            {"type": "mail", "from": "Mara", "to": ["Ronan", 3], "subject": "Invoice", "date": "Tue",
             "blocks": [{"type": "paragraph", "html": "Hi"}, {"type": "video"}]},
            {"type": "properties", "items": [{"label": "Due", "value": "Fri", "tone": "warning", "note": "in 2 days"}, {"label": "Points", "value": 3, "tone": "neon"}]},
            {"type": "hologram", "html": "?"}
        ]))
        .unwrap();
        let b = got.as_array().unwrap();
        assert_eq!(b.len(), 7, "an unknown kind is dropped: {got}");
        assert_eq!(
            b[0],
            json!({"type": "turn", "question": "Which payment providers do we use?"})
        );
        assert_eq!(b[1]["tone"], "neutral");
        assert_eq!(b[1]["title"], "<b>Heads up</b>");
        assert_eq!(b[1]["html"], "Nothing &lt;img&gt; here");
        assert_eq!(
            b[2]["items"],
            json!([{"n": 4, "title": "Subscription picker", "meta": "Session · 14 Sep"}, {"n": 2, "title": "Play Billing", "kind": "commit"}])
        );
        assert_eq!(b[3]["segments"][0]["html"], "The <b>royalty</b> reports");
        assert_eq!(b[3]["segments"][0]["speaker_index"], 1);
        assert_eq!(b[3]["segments"][1]["t"], "1:02:06");
        assert_eq!(b[3]["segments"][1]["html"], "a &lt; b");
        assert_eq!(b[3]["segments"][1]["hit"], true);
        assert_eq!(
            b[4]["rows"],
            json!([{"label": "Status", "old": "In Progress", "new": "Done"}, {"label": "Due", "new": "Fri"}])
        );
        assert_eq!(b[5]["to"], json!(["Ronan"]));
        assert_eq!(b[5]["blocks"], json!([{"type": "paragraph", "html": "Hi"}]));
        assert_eq!(
            b[6]["items"],
            json!([{"label": "Due", "value": "Fri", "tone": "warning", "note": "in 2 days"}, {"label": "Points", "value": "3"}])
        );
    }

    #[test]
    fn the_17d_blocks_pass_and_nesting_is_capped() {
        let list = json!([{"type": "list", "ordered": true, "start": 3,
                           "items": [{"html": "a", "checked": true, "blocks": [{"type": "code", "lang": "rs", "text": "<x>"}]}]},
                          {"type": "table", "align": ["right", "weird"], "header": ["A", "<u>B</u>"], "rows": [["1"], ["2", "3", "4"]]}]);
        let got = clean_blocks(&list).unwrap();
        assert_eq!(
            got[0]["items"][0]["blocks"][0]["text"], "<x>",
            "code stays raw text"
        );
        assert_eq!(got[0]["start"], 3);
        assert_eq!(got[1]["align"], json!(["right", "none"]));
        assert_eq!(got[1]["header"][1], "&lt;u&gt;B&lt;/u&gt;");
        assert_eq!(got[1]["rows"], json!([["1", ""], ["2", "3"]]));
        let mut deep = json!({"type": "paragraph", "html": "core"});
        for _ in 0..12 {
            deep = json!({"type": "quote", "blocks": [deep]});
        }
        let got = clean_blocks(&json!([deep])).unwrap().to_string();
        assert!(
            !got.contains("core"),
            "nesting deeper than {MAX_DEPTH} is cut"
        );
        assert!(clean_blocks(&json!({"type": "paragraph"})).is_none());
    }

    #[test]
    fn a_timeline_keeps_its_rows_cleaned_and_counts_what_it_cuts() {
        let got = clean_blocks(&json!([{"type": "timeline", "items": [
            {"time": "09:12", "title": "Session on **subscription** in `acme`", "meta": "Claude Code · 42 min", "icon": "terminal", "tone": "ok"},
            {"time": "10:00", "html": "Standup <img src=x> <b>with</b> Jazer", "icon": "Not An Icon", "tone": "loud"},
            {"time": "11:30", "title": "- a list marker stays text"},
            {"time": "12:00", "title": "   "},
            {"time": 13, "title": "a <script> in Markdown"}
        ]}]))
        .unwrap();
        let t = &got[0];
        assert_eq!(t["type"], "timeline");
        let items = t["items"].as_array().unwrap();
        assert_eq!(items.len(), 4, "a row without a title is dropped: {t}");
        assert_eq!(
            items[0],
            json!({"time": "09:12", "html": "Session on <b>subscription</b> in <code>acme</code>",
                   "meta": "Claude Code · 42 min", "icon": "terminal", "tone": "success"})
        );
        assert_eq!(
            items[1],
            json!({"time": "10:00", "html": "Standup &lt;img src=x&gt; <b>with</b> Jazer"}),
            "a bad icon and an unknown tone are dropped; H is cut"
        );
        assert_eq!(items[2]["html"], "- a list marker stays text");
        assert_eq!(items[3]["time"], "13");
        assert!(!items[3]["html"].as_str().unwrap().contains("<script>"));
        assert_eq!(t["more"], 0);

        let many: Vec<Value> = (0..620)
            .map(|i| json!({"time": format!("{i}"), "title": "x"}))
            .collect();
        let got = clean_blocks(&json!([{"type": "timeline", "items": many}])).unwrap();
        assert_eq!(got[0]["items"].as_array().unwrap().len(), MAX_TIMELINE);
        assert_eq!(got[0]["more"], 120);
    }

    #[test]
    fn metrics_keep_labelled_tiles_and_finite_samples() {
        let spark: Vec<Value> = (0..150).map(|i| json!(i)).collect();
        let got = clean_blocks(&json!([{"type": "metrics", "items": [
            {"label": "Subscription", "value": "62 %", "tone": "warn", "hint": "resets Fri", "sparkline": spark},
            {"label": "Calls today", "value": 41, "sparkline": [1, "2", null, 3.5]},
            {"value": "no label"},
            {"label": "Failures", "value": "0", "tone": "neon", "sparkline": []}
        ]}]))
        .unwrap();
        let items = got[0]["items"].as_array().unwrap();
        assert_eq!(items.len(), 3, "a tile without a label is dropped");
        assert_eq!(items[0]["tone"], "warning");
        assert_eq!(items[0]["hint"], "resets Fri");
        let s0 = items[0]["sparkline"].as_array().unwrap();
        assert_eq!(s0.len(), MAX_SPARKLINE, "the last 120 samples are kept");
        assert_eq!(s0[0], json!(30.0));
        assert_eq!(
            items[1],
            json!({"label": "Calls today", "value": "41", "sparkline": [1.0, 3.5]})
        );
        assert_eq!(items[2], json!({"label": "Failures", "value": "0"}));
        let many: Vec<Value> = (0..30)
            .map(|i| json!({"label": format!("m{i}"), "value": "1"}))
            .collect();
        let got = clean_blocks(&json!([{"type": "metrics", "items": many}])).unwrap();
        assert_eq!(got[0]["items"].as_array().unwrap().len(), MAX_METRICS);
    }

    #[test]
    fn an_image_is_a_local_file_paneld_can_stat_or_its_error_state() {
        let dir = std::env::temp_dir().join(format!("panel-ext-blocks-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let png = dir.join("Shot 1.PNG");
        std::fs::write(&png, b"not really a png").unwrap();
        let txt = dir.join("secret.txt");
        std::fs::write(&txt, b"x").unwrap();
        let png_s = png.to_str().unwrap().to_string();
        let got = clean_blocks(&json!([
            {"type": "image", "path": png_s, "alt": "The <b>picker</b>", "max_height": 5000, "junk": 1},
            {"type": "image", "file": format!("file://{png_s}"), "alt": "by file", "max_height": 2},
            {"type": "image", "path": "https://example.com/a.png", "alt": "a URL"},
            {"type": "image", "path": "relative/a.png", "alt": "relative"},
            {"type": "image", "path": format!("{}/../{}", dir.display(), "x.png"), "alt": "dot-dot"},
            {"type": "image", "path": txt.to_str().unwrap(), "alt": "not an image"},
            {"type": "image", "path": dir.join("gone.png").to_str().unwrap(), "alt": "missing"},
            {"type": "image", "path": dir.to_str().unwrap(), "alt": "a folder"},
            {"type": "image", "path": format!("file://{}/Shot%201.PNG", dir.display()), "alt": "encoded"}
        ]))
        .unwrap();
        let b = got.as_array().unwrap();
        assert_eq!(
            b[0],
            json!({"type": "image", "path": png_s, "alt": "The <b>picker</b>", "max_height": 1200}),
            "alt is plain text (drawn as such), the height clamped, junk dropped"
        );
        assert_eq!(b[1]["path"], png_s);
        assert_eq!(b[1]["max_height"], 48);
        for (i, x) in b.iter().enumerate().skip(2) {
            assert_eq!(
                x["path"], "",
                "block {i} ({}) keeps only its error state",
                x["alt"]
            );
            assert!(x.get("max_height").is_none());
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn cleaning_twice_gives_the_same_blocks() {
        let list = json!([
            {"type": "timeline", "items": [{"time": "09:12", "title": "A **b**", "icon": "mic", "tone": "info"}]},
            {"type": "metrics", "items": [{"label": "CPU", "value": "12 %", "sparkline": [1, 2, 3]}]},
            {"type": "image", "path": "/nonexistent/a.png", "alt": "x", "max_height": 200}
        ]);
        let once = clean_blocks(&list).unwrap();
        assert_eq!(clean_blocks(&once).unwrap(), once);
    }
}
