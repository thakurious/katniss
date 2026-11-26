//! Blocks an extension sends itself (protocol v5, Phase 17.G; `EXTENSIONS.md` §Protocol v5). troweld writes blocks for
//! Markdown (`blocks.rs`); an extension may instead send `preview.blocks` with the v5 kinds (callout, sources,
//! transcript, diff, mail, turn, properties) beside the 17.D ones. They are kept, never replaced, but cleaned here so
//! the panel only ever sees the contract's shapes: unknown kinds and fields are dropped, plain-text fields stay
//! strings, and every inline `html` is cut down to the contract's tags (`<b> <i> <s> <code> <a href> <cite>N</cite>
//! <br>`); anything else in it becomes escaped text, so no extension can make Qt's rich text load an image or a style.

use serde_json::{json, Map, Value};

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
        _ => return None,
    })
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
}
