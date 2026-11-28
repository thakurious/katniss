//! The Posts view and the LinkedIn parts of Settings (A15, LinkedIn only for now), as the Katniss design system says
//! (`06-views-katniss.md` §Posts, §Agents and integrations): pure functions from the daemon's answers (`post_list`,
//! `post_get`, `social_status`, `social_media`, `social_projects`) to rows, previews, forms and Island activities.
//! Nothing here posts: ↵ on a waiting post confirms its pending action, which the daemon checks byte for byte.

use chrono::NaiveDateTime;
use serde_json::{json, Value};

use crate::panel_blocks as b;
use crate::panel_ext::{glyph, short_day};

/// The scopes of the Posts view, in order.
pub const SCOPES: [&str; 4] = ["write", "waiting", "sent", "problems"];

/// What turns a moment (seconds) into the person's local time.
pub type Local<'a> = &'a dyn Fn(i64) -> NaiveDateTime;

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}

fn day_words(ts: i64, today: &str, local: Local<'_>) -> String {
    short_day(&local(ts).format("%Y-%m-%d").to_string(), today)
}

fn when_words(ts: i64, today: &str, local: Local<'_>) -> String {
    format!(
        "{} · {}",
        day_words(ts, today, local),
        local(ts).format("%H:%M")
    )
}

fn first_target(p: &Value) -> &Value {
    &p["targets"][0]
}

fn mb(bytes: u64) -> String {
    let m = bytes as f64 / 1_048_576.0;
    if m >= 10.0 {
        format!("{m:.0} MB")
    } else if m >= 0.1 {
        format!("{m:.1} MB")
    } else {
        format!("{} KB", (bytes / 1024).max(1))
    }
}

fn clock(ms: i64) -> String {
    let secs = (ms + 500) / 1000;
    format!("{}:{:02}", secs / 60, secs % 60)
}

fn visibility_words(v: &str) -> &'static str {
    if v == "CONNECTIONS" {
        "Connections only"
    } else {
        "Anyone"
    }
}

/// The first line of a post, cut for a row.
fn first_line(summary: &Value) -> String {
    let t = s(summary, "first_line");
    if t.is_empty() {
        "(no text)".into()
    } else {
        t.to_string()
    }
}

// ---- rows -------------------------------------------------------------------------------------------------------

/// The Write scope's first row: the composer.
pub fn new_row() -> Value {
    json!({"id": "pn|new", "title": "New post", "subtitle": "LinkedIn", "icon": "pencil", "group": "",
           "actions": [{"id": "post-preview", "label": "Write a post", "keys": "enter", "opens": "form"}]})
}

/// Shown first in Write while LinkedIn isn't signed in (a post can still be written and waits).
pub fn signin_row(state: &str) -> Value {
    let (title, sub) = match state {
        "needs_app" => (
            "Set up LinkedIn",
            "once, in a terminal: katniss social setup",
        ),
        "expired" => ("Sign in to LinkedIn again", "the 60-day sign-in ended"),
        _ => ("Sign in to LinkedIn", "posts wait until you are signed in"),
    };
    let action = if state == "needs_app" {
        json!({"id": "copy-setup", "label": "Copy the setup command", "keys": "enter"})
    } else {
        json!({"id": "connect", "label": "Sign in", "keys": "enter"})
    };
    json!({"id": "pn|signin", "title": title, "subtitle": sub, "icon": "circle-alert",
           "glyph": glyph("ring", "warning"), "group": "", "actions": [action]})
}

/// The step a post is at while it goes out, in words.
pub fn step_words(target_state: &str, has_video: bool, has_images: bool) -> &'static str {
    match target_state {
        "queued" | "draft" => "Getting ready",
        "uploading" if has_video => "Uploading the video",
        "uploading" if has_images => "Uploading the images",
        "media_ready" if has_video => "LinkedIn is processing the video",
        _ => "Posting",
    }
}

fn has_kind(summary: &Value, word: &str) -> bool {
    s(summary, "media_words").to_lowercase().contains(word)
}

/// A post's row in its scope: the status glyph, the first line, then what it carries and its day.
pub fn post_row(p: &Value, today: &str, local: Local<'_>) -> Value {
    let id = p["post"].as_i64().unwrap_or(0);
    let state = s(p, "state");
    let t = first_target(p);
    let mut acc = Vec::new();
    let (g, actions, day_ts) = match state {
        "waiting" => {
            if p["blocked"] == json!(true) {
                acc.push(json!({"text": "Can't post", "tone": "danger"}));
            }
            (
                glyph("dot", "accent"),
                waiting_actions(p),
                p["created_at"].as_i64(),
            )
        }
        "sending" => {
            acc.push(json!({"text": step_words(s(t, "state"), has_kind(p, "video"), has_kind(p, "image")), "tone": "accent"}));
            (
                glyph("spinner", ""),
                vec![copy_action()],
                p["updated_at"].as_i64(),
            )
        }
        "posted" => (
            glyph("tick", "success"),
            sent_actions(),
            t["posted_at"].as_i64(),
        ),
        "deleted" => {
            acc.push(json!({"text": "Deleted", "tone": "muted"}));
            (
                glyph("dot", ""),
                vec![copy_action()],
                t["posted_at"].as_i64(),
            )
        }
        "unknown" => {
            acc.push(json!({"text": "Did it post?", "tone": "warn"}));
            (
                glyph("ring", "warning"),
                unknown_actions(),
                p["updated_at"].as_i64(),
            )
        }
        _ => {
            acc.push(json!({"text": "Not posted", "tone": "danger"}));
            (
                glyph("ring", "danger"),
                failed_actions(),
                p["updated_at"].as_i64(),
            )
        }
    };
    if acc.is_empty() {
        if let Some(m) = p["media_words"].as_str() {
            acc.push(json!({"text": m, "tone": "muted"}));
        }
    }
    if let Some(ts) = day_ts.or_else(|| p["created_at"].as_i64()) {
        acc.push(json!({"text": day_words(ts, today, local), "tone": ""}));
    }
    acc.truncate(2);
    json!({"id": format!("po|{id}"), "title": first_line(p), "subtitle": "",
           "icon": "send", "glyph": g, "group": "", "accessories": acc, "actions": actions})
}

fn copy_action() -> Value {
    json!({"id": "copy", "label": "Copy the text", "keys": "ctrl+c"})
}

fn waiting_actions(p: &Value) -> Vec<Value> {
    let mut a = Vec::new();
    if p["blocked"] != json!(true) {
        a.push(json!({"id": "post", "label": "Post to LinkedIn", "keys": "enter", "icon": "send"}));
        a.push(json!({"id": "edit", "label": "Edit…", "keys": "ctrl+e", "opens": "form"}));
    } else {
        a.push(json!({"id": "edit", "label": "Edit…", "keys": "enter", "opens": "form"}));
    }
    a.push(json!({"id": "media", "label": "Add from recent media…", "keys": "ctrl+2", "icon": "images"}));
    a.push(copy_action());
    a.push(json!({"id": "discard", "label": "Throw away", "keys": "ctrl+delete", "style": "destructive"}));
    a
}

fn sent_actions() -> Vec<Value> {
    vec![
        json!({"id": "open", "label": "Open on LinkedIn", "keys": "enter", "icon": "external-link"}),
        copy_action(),
        json!({"id": "copy-link", "label": "Copy the link", "keys": "ctrl+shift+c"}),
        json!({"id": "delete", "label": "Delete from LinkedIn…", "keys": "ctrl+delete", "style": "destructive",
               "confirm": {"title": "Delete this post from LinkedIn?",
                           "message": "It disappears from LinkedIn for everyone. Katniss keeps its text here.",
                           "confirm_label": "Delete"}}),
    ]
}

fn failed_actions() -> Vec<Value> {
    vec![
        json!({"id": "retry", "label": "Try again", "keys": "enter", "icon": "refresh-cw"}),
        copy_action(),
    ]
}

fn unknown_actions() -> Vec<Value> {
    vec![
        json!({"id": "it-posted", "label": "It posted", "keys": "enter", "icon": "check"}),
        json!({"id": "send-again", "label": "Send it again", "keys": "ctrl+2"}),
        json!({"id": "activity", "label": "Open my LinkedIn activity", "keys": "ctrl+3", "icon": "external-link"}),
        copy_action(),
    ]
}

/// The action bar's words for the view: problems first, then what waits, what was posted, the sign-in's days.
pub fn status_line(counts: &Value, days_left: Option<i64>) -> String {
    let n = |k: &str| counts[k].as_i64().unwrap_or(0);
    let mut parts = Vec::new();
    if n("problems") > 0 {
        parts.push(format!(
            "{} problem{}",
            n("problems"),
            if n("problems") == 1 { "" } else { "s" }
        ));
    }
    parts.push(format!("{} waiting", n("waiting")));
    parts.push(format!("{} sent", n("sent")));
    if let Some(d) = days_left {
        parts.push(format!(
            "LinkedIn sign-in lasts {d} more day{}",
            if d == 1 { "" } else { "s" }
        ));
    }
    parts.join(" · ")
}

// ---- forms ------------------------------------------------------------------------------------------------------

/// The composer's Media choices: the newest pictures and videos, by file name; a full path can be typed too.
pub fn media_options(found: &Value) -> Vec<Value> {
    found["media"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| {
            let path = m["path"].as_str()?;
            Some(json!({"id": path, "label": m["name"].as_str().unwrap_or(path)}))
        })
        .collect()
}

fn visibility_field(value: &str) -> Value {
    json!({"id": "visibility", "label": "Who sees it", "kind": "choice", "value": value.to_lowercase(),
           "options": [{"id": "public", "label": "Anyone"}, {"id": "connections", "label": "Connections"}]})
}

fn fields(
    text: &str,
    media: &[String],
    alts: &str,
    visibility: &str,
    options: &[Value],
) -> Vec<Value> {
    vec![
        json!({"id": "text", "label": "Text", "kind": "multiline", "required": true, "value": text,
               "placeholder": "What did you build?", "help": "Posted exactly as typed. Up to 3,000 characters."}),
        json!({"id": "media", "label": "Media", "kind": "tags", "optional": true, "value": media, "options": options,
               "help": "Images (JPG, PNG, GIF; up to 20) or one video (MP4, 3 s to 15 min). A full path can be typed."}),
        json!({"id": "alt", "label": "Alt text", "kind": "multiline", "optional": true, "value": alts,
               "help": "One line per image, in order: what it shows"}),
        visibility_field(visibility),
    ]
}

/// The composer. `draft`: what was typed before a refused submit, with `error` `(field, reason)` under its field.
pub fn compose_form(
    draft: Option<&Value>,
    error: Option<(&str, &str)>,
    options: &[Value],
    default_visibility: &str,
) -> Value {
    let d = draft.cloned().unwrap_or(Value::Null);
    let media: Vec<String> = d["media"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| m.as_str().map(str::to_string))
        .collect();
    let mut f = fields(
        s(&d, "text"),
        &media,
        s(&d, "alt"),
        d["visibility"].as_str().unwrap_or(default_visibility),
        options,
    );
    if let Some((field, why)) = error {
        if let Some(x) = f.iter_mut().find(|x| x["id"] == field) {
            x["error"] = json!(why);
        }
    }
    json!({"type": "form", "title": "New LinkedIn post",
           "description": "Nothing goes to LinkedIn until you press \u{21b5} on the preview.",
           "fields": f, "dirty_guard": true,
           "submit": {"id": "post-preview", "label": "Show the preview", "keys": "ctrl+enter"}})
}

/// The composer filled with a waiting post (`post_get`), to change it.
pub fn edit_form(post: &Value, options: &[Value]) -> Value {
    let full = &post["full"];
    let text = full["texts"][0]["text"].as_str().unwrap_or("");
    let media: Vec<String> = full["media"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| m["path"].as_str().map(str::to_string))
        .collect();
    let alts: Vec<&str> = full["media"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|m| m["kind"] == "image")
        .map(|m| m["alt"].as_str().unwrap_or(""))
        .collect();
    let mut opts = options.to_vec();
    for p in &media {
        if !opts.iter().any(|o| o["id"] == p.as_str()) {
            opts.insert(
                0,
                json!({"id": p, "label": katniss_core::social::file_name(p)}),
            );
        }
    }
    json!({"type": "form", "title": "Change this post",
           "description": "The preview shows the change; nothing goes to LinkedIn until you press \u{21b5} on it.",
           "fields": fields(text, &media, alts.join("\n").trim_end(), s(&full["targets"][0], "visibility"), &opts),
           "dirty_guard": true,
           "submit": {"id": "post-update", "label": "Update the preview", "keys": "ctrl+enter"}})
}

/// The composer's values as `post_create` / `post_edit` arguments: the text as typed, the media in order with the
/// alt lines given to the images in order, who sees it.
pub fn form_request(form: &Value) -> Value {
    let paths: Vec<String> = match &form["media"] {
        Value::Array(a) => a
            .iter()
            .filter_map(|m| m.as_str())
            .map(str::trim)
            .filter(|m| !m.is_empty())
            .map(str::to_string)
            .collect(),
        Value::String(t) => t
            .split([',', '\n'])
            .map(str::trim)
            .filter(|m| !m.is_empty())
            .map(str::to_string)
            .collect(),
        _ => Vec::new(),
    };
    let mut alts = form["alt"]
        .as_str()
        .unwrap_or("")
        .lines()
        .map(str::trim)
        .collect::<Vec<_>>()
        .into_iter();
    let media: Vec<Value> = paths
        .iter()
        .map(|p| {
            let image = crate::panel_posts::is_image_path(p);
            let alt = if image {
                alts.next().filter(|a| !a.is_empty())
            } else {
                None
            };
            json!({"path": p, "alt": alt})
        })
        .collect();
    json!({
        "text": form["text"].as_str().unwrap_or(""),
        "media": media,
        "visibility": form["visibility"].as_str().unwrap_or("public"),
    })
}

/// Whether a path names a picture (alt text goes to pictures only).
pub fn is_image_path(p: &str) -> bool {
    katniss_connect::media::kind_by_extension(std::path::Path::new(p)) == Some("image")
}

/// Which composer field a refusal is about (its reason goes under it).
pub fn error_field(message: &str) -> &'static str {
    let m = message.to_lowercase();
    if m.contains("media")
        || m.contains("image")
        || m.contains("video")
        || m.contains("file")
        || m.contains("no such")
    {
        "media"
    } else if m.contains("visibility") {
        "visibility"
    } else {
        "text"
    }
}

// ---- previews ---------------------------------------------------------------------------------------------------

/// A post's text as LinkedIn will show it: paragraphs at blank lines, line breaks kept, nothing read as Markdown.
pub fn literal_paragraphs(text: &str) -> Vec<Value> {
    let mut out = Vec::new();
    let mut para: Vec<String> = Vec::new();
    let flush = |para: &mut Vec<String>, out: &mut Vec<Value>| {
        if !para.is_empty() {
            out.push(json!({"type": "paragraph", "html": para.join("<br>")}));
            para.clear();
        }
    };
    for line in text.lines() {
        if line.trim().is_empty() {
            flush(&mut para, &mut out);
        } else {
            para.push(b::esc(line));
        }
    }
    flush(&mut para, &mut out);
    out
}

/// The media of a post: pictures as `image` blocks with their alt text as the caption, a video as one frame with
/// its length, size and pixels (`ext-ui-4`); an older Katniss gets the file names as a list.
pub fn media_blocks(post: &Value, ui4: bool) -> Vec<Value> {
    let media = post["full"]["media"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    if media.is_empty() {
        return Vec::new();
    }
    let frame = |ord: i64| -> Option<String> {
        post["frames"]
            .as_array()?
            .iter()
            .find(|f| f["ord"] == ord)
            .and_then(|f| f["file"].as_str().map(str::to_string))
    };
    let caption = |m: &Value| -> String {
        let name = katniss_core::social::file_name(s(m, "path")).to_string();
        if m["kind"] == "video" {
            let mut parts = vec!["Video".to_string()];
            if let Some(d) = m["duration_ms"].as_i64() {
                parts.push(clock(d));
            }
            if let (Some(w), Some(h)) = (m["width"].as_i64(), m["height"].as_i64()) {
                parts.push(format!("{w}×{h}"));
            }
            parts.push(mb(m["bytes"].as_u64().unwrap_or(0)));
            format!("{} · {name}", parts.join(" · "))
        } else {
            m["alt"]
                .as_str()
                .filter(|a| !a.trim().is_empty())
                .map_or_else(|| format!("{name} · no alt text"), str::to_string)
        }
    };
    if !ui4 {
        let items: Vec<String> = media.iter().map(|m| b::escape_md(&caption(m))).collect();
        return vec![b::list(&items, false)];
    }
    media
        .iter()
        .map(|m| {
            let path = if m["kind"] == "video" {
                frame(m["ord"].as_i64().unwrap_or(-1)).unwrap_or_default()
            } else {
                s(m, "path").to_string()
            };
            json!({"type": "image", "path": path, "alt": caption(m), "max_height": 240})
        })
        .collect()
}

/// The checks of a post: what blocks it as `danger`, what to look at as `warning`.
pub fn check_blocks(post: &Value) -> Vec<Value> {
    let mut out = Vec::new();
    for t in post["full"]["texts"].as_array().into_iter().flatten() {
        for c in t["checks"].as_array().into_iter().flatten() {
            let msg = s(c, "message");
            if c["level"] == "block" {
                out.push(b::callout(
                    "danger",
                    None,
                    &format!("Can't post: {}", b::escape_md(msg)),
                ));
            } else {
                out.push(b::callout("warning", None, &b::escape_md(msg)));
            }
        }
    }
    out
}

/// The detail of a post in any state (`post_get`); `who` is the LinkedIn account's name.
pub fn post_preview(
    post: &Value,
    who: Option<&str>,
    ui4: bool,
    today: &str,
    local: Local<'_>,
) -> Value {
    let full = &post["full"];
    let state = s(post, "state");
    let t = &full["targets"][0];
    let text = full["texts"][0]["text"].as_str().unwrap_or("");
    let mut tags = vec![json!({"text": visibility_words(s(t, "visibility")), "tone": "muted"})];
    if let Some(w) = who {
        tags.push(json!({"text": format!("as {w}"), "tone": "muted"}));
    }
    if full["post"]["created_by"]
        .as_str()
        .is_some_and(|c| c != "human")
    {
        tags.push(json!({"text": "From an agent", "tone": "blue"}));
    }
    let mut blocks = Vec::new();
    match state {
        "failed" | "partial" => blocks.push(b::callout(
            "danger",
            None,
            &format!(
                "Not posted: {}",
                b::escape_md(t["error"].as_str().unwrap_or("LinkedIn refused it."))
            ),
        )),
        "unknown" => blocks.push(b::callout(
            "warning",
            None,
            "LinkedIn didn't answer while this was being posted, so it may be on your profile. Look before sending it again.",
        )),
        _ => {}
    }
    let mut props = Vec::new();
    if let Some(ts) = t["posted_at"].as_i64() {
        props.push(json!({"label": "Posted", "value": when_words(ts, today, local)}));
    }
    if let Some(url) = t["url"].as_str().filter(|_| state == "posted") {
        // Property values are plain text: the link itself, short; ↵ opens it.
        let short = url
            .trim_start_matches("https://")
            .trim_start_matches("www.")
            .trim_end_matches('/');
        props.push(json!({"label": "Link", "value": short, "note": "\u{21b5} opens it"}));
    }
    if state == "deleted" {
        props.push(json!({"label": "Deleted", "value": day_words(full["post"]["updated_at"].as_i64().unwrap_or(0), today, local)}));
    }
    if state == "sending" {
        let summary = &post["summary"];
        props.push(json!({"label": "Now", "value": step_words(s(t, "state"), has_kind(summary, "video"), has_kind(summary, "image"))}));
    }
    if !props.is_empty() {
        blocks.push(json!({"type": "properties", "items": props}));
    }
    blocks.extend(literal_paragraphs(text));
    blocks.extend(media_blocks(post, ui4));
    if state == "waiting" {
        blocks.extend(check_blocks(post));
        let blocked = post["blocked"].as_array().is_some_and(|a| !a.is_empty());
        blocks.push(b::paragraph(if blocked {
            "Ctrl E fixes what blocks it · Ctrl Delete throws it away"
        } else {
            "\u{21b5} posts exactly this to LinkedIn · Ctrl E changes it · Ctrl Delete throws it away"
        }));
    }
    let markdown = b::plain(&blocks);
    json!({"type": "markdown", "title": "LinkedIn post", "tags": tags, "markdown": markdown, "blocks": blocks})
}

/// The action bar's words for a selected waiting post: its length against LinkedIn's, and what it carries.
pub fn post_status(post: &Value) -> String {
    let n = post["full"]["texts"][0]["text"]
        .as_str()
        .unwrap_or("")
        .chars()
        .count();
    let mut out = format!("{} of 3,000 characters", thousands(n));
    if let Some(m) = post["summary"]["media_words"].as_str() {
        out.push_str(&format!(" · {}", m.to_lowercase()));
    }
    out
}

fn thousands(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

// ---- recent media -----------------------------------------------------------------------------------------------

/// A tile of the Recent media grid: the picture (a video: its frame), the file name, its day.
pub fn media_tile(m: &Value, today: &str, local: Local<'_>) -> Value {
    let path = s(m, "path");
    let image = if m["kind"] == "video" {
        m["frame"].as_str().unwrap_or("")
    } else {
        path
    };
    let mut r = json!({"id": format!("pm|{path}"), "title": s(m, "name"),
        "subtitle": m["modified"].as_i64().map(|t| day_words(t, today, local)).unwrap_or_default(),
        "icon": if m["kind"] == "video" { "video" } else { "image" }, "group": "",
        "actions": [{"id": "add", "label": "Add to the post", "keys": "enter", "icon": "plus"}]});
    if !image.is_empty() {
        r["image"] = json!(image);
    }
    r
}

/// A typed path offered as the first tile.
pub fn typed_tile(path: &str) -> Value {
    json!({"id": format!("pm|{path}"), "title": format!("Add {}", katniss_core::social::file_name(path)),
           "subtitle": "typed path", "icon": "plus", "group": "",
           "actions": [{"id": "add", "label": "Add to the post", "keys": "enter", "icon": "plus"}]})
}

/// Whether the filter text is a path rather than words to look for.
pub fn looks_like_path(text: &str) -> bool {
    let t = text.trim();
    (t.starts_with('/') || t.starts_with("~/")) && t.len() > 2
}

/// The preview beside a tile: the picture and what it is.
pub fn media_preview(m: &Value, today: &str, local: Local<'_>) -> Value {
    let path = s(m, "path");
    let image = if m["kind"] == "video" {
        m["frame"].as_str().unwrap_or("")
    } else {
        path
    };
    let mut props = vec![json!({"label": "Size", "value": mb(m["bytes"].as_u64().unwrap_or(0))})];
    props.push(json!({"label": "Folder", "value": s(m, "folder")}));
    if let Some(t) = m["modified"].as_i64() {
        props.push(json!({"label": "When", "value": when_words(t, today, local)}));
    }
    let blocks = vec![
        json!({"type": "image", "path": image, "alt": if m["kind"] == "video" { "A frame of the video" } else { "" }, "max_height": 360}),
        json!({"type": "properties", "items": props}),
    ];
    json!({"type": "markdown", "title": s(m, "name"), "markdown": b::plain(&blocks), "blocks": blocks})
}

// ---- Settings: the LinkedIn card and the public projects --------------------------------------------------------

/// The LinkedIn card in Settings › Integrations (`social_status`).
pub fn card_row(status: &Value) -> Value {
    let li = &status["accounts"][0];
    let state = s(li, "state");
    let days = li["days_left"].as_i64();
    let (chip, sub) = match state {
        "connected" if days.is_some_and(|d| d <= 7) => (
            json!({"text": "Sign in again", "tone": "warn"}),
            format!("as {} · the sign-in ends soon", s(li, "account")),
        ),
        "connected" => (
            json!({"text": "On", "tone": "ok"}),
            format!("as {}", s(li, "account")),
        ),
        "needs_app" => (
            json!({"text": "Needs setup", "tone": "warn"}),
            "the app's keys aren't stored yet".to_string(),
        ),
        "expired" => (
            json!({"text": "Sign in again", "tone": "warn"}),
            "the 60-day sign-in ended".to_string(),
        ),
        "not_connected" => (
            json!({"text": "Needs setup", "tone": "warn"}),
            "not signed in".to_string(),
        ),
        _ => (
            json!({"text": "Problem", "tone": "danger"}),
            li["error"]
                .as_str()
                .unwrap_or("")
                .chars()
                .take(120)
                .collect(),
        ),
    };
    let mut actions = Vec::new();
    if state == "needs_app" {
        actions
            .push(json!({"id": "copy-setup", "label": "Copy the setup command", "keys": "enter"}));
    } else {
        actions.push(json!({"id": "connect", "label": if state == "connected" { "Sign in again" } else { "Sign in" }, "keys": "enter"}));
        actions.push(json!({"id": "check", "label": "Check the sign-in", "keys": "ctrl+r"}));
    }
    if state != "needs_app" && state != "not_connected" {
        actions.push(json!({"id": "disconnect", "label": "Disconnect…", "keys": "ctrl+delete", "style": "destructive",
            "confirm": {"title": "Disconnect LinkedIn?",
                        "message": "Katniss forgets the sign-in; your posts stay on LinkedIn. Remove the app on LinkedIn's Permitted services page too.",
                        "confirm_label": "Disconnect"}}));
    }
    json!({"id": "sl|linkedin", "title": "LinkedIn", "subtitle": sub, "icon": "settings", "group": "",
           "accessories": [chip], "actions": actions})
}

/// The LinkedIn card's detail.
pub fn card_preview(status: &Value, today: &str, local: Local<'_>) -> Value {
    let li = &status["accounts"][0];
    let state = s(li, "state");
    let mut props = Vec::new();
    if let Some(a) = li["account"].as_str() {
        props.push(json!({"label": "Signed in as", "value": a}));
    }
    if let (Some(e), Some(d)) = (li["expires_at"].as_i64(), li["days_left"].as_i64()) {
        props.push(json!({"label": "Sign-in lasts", "value": local(e).format("%a %-d %b").to_string(),
            "note": format!("{d} day{} left", if d == 1 { "" } else { "s" }), "tone": if d <= 7 { "warn" } else { "" }}));
    }
    let n = |k: &str| status[k].as_i64().unwrap_or(0);
    props.push(json!({"label": "Posts", "value": format!("{} posted · {} waiting", n("posted"), n("waiting"))}));
    props.push(json!({"label": "Public projects", "value": n("public_projects").to_string()}));
    let _ = today;
    let ready = match state {
        "connected" => b::callout(
            "info",
            Some("Ready"),
            "Posts go to your own profile, only when you press ↵ on their preview.",
        ),
        "needs_app" => b::callout(
            "warning",
            Some("Not ready"),
            "Run `katniss social setup` in a terminal once: it stores the app's Client ID and secret (the secret is typed unseen) and signs you in.",
        ),
        "expired" => b::callout(
            "warning",
            Some("Not ready"),
            "LinkedIn's sign-in lasts 60 days and only the browser renews it. ↵ signs in again.",
        ),
        "not_connected" => b::callout(
            "warning",
            Some("Not ready"),
            "↵ opens LinkedIn's sign-in in your browser.",
        ),
        _ => b::callout(
            "danger",
            Some("Problem"),
            &b::escape_md(li["error"].as_str().unwrap_or("LinkedIn refused the sign-in.")),
        ),
    };
    let blocks = vec![
        json!({"type": "properties", "items": props}),
        ready,
        b::paragraph("Katniss posts to your own profile, only when you press ↵. The app's Client ID and secret stay in the keyring; to change them run `katniss social setup` in a terminal."),
    ];
    json!({"type": "markdown", "title": "LinkedIn", "markdown": b::plain(&blocks), "blocks": blocks})
}

/// A project in "Projects posts may use" (D27).
pub fn project_row(p: &Value) -> Value {
    let public = p["public"] == json!(true);
    let acc: Vec<Value> = if public {
        vec![json!({"text": "Public", "tone": "ok"})]
    } else {
        Vec::new()
    };
    json!({"id": format!("pp|{}", p["id"]), "title": s(p, "name"), "subtitle": "", "icon": "folder",
    "group": "Projects posts may use", "accessories": acc, "keywords": [s(p, "key")],
    "actions": [if public {
        json!({"id": "private", "label": "Keep private", "keys": "enter"})
    } else {
        json!({"id": "public", "label": "Make public", "keys": "enter"})
    }]})
}

pub fn project_preview(p: &Value, today: &str, local: Local<'_>) -> Value {
    let public = p["public"] == json!(true);
    let mut props = vec![
        json!({"label": "Posts", "value": if public { "May use it" } else { "Don't use it" },
                                "tone": if public { "ok" } else { "" }}),
    ];
    if let Some(t) = p["last_ts"].as_i64() {
        props.push(json!({"label": "Last worked on", "value": day_words(t, today, local)}));
    }
    let blocks = vec![
        json!({"type": "properties", "items": props}),
        b::paragraph("Posts about your work use only public projects; the names of the others are flagged before you post."),
    ];
    json!({"type": "markdown", "title": s(p, "name"), "markdown": b::plain(&blocks), "blocks": blocks})
}

// ---- the Island ------------------------------------------------------------------------------------------------

pub fn activity_id(post: i64) -> String {
    format!("katniss-post-{post}")
}

/// While a post goes out.
pub fn posting_activity(summary: &Value) -> Value {
    let t = first_target(summary);
    json!({"id": activity_id(summary["post"].as_i64().unwrap_or(0)), "icon": "send", "priority": 70,
           "title": "Posting to LinkedIn",
           "subtitle": step_words(s(t, "state"), has_kind(summary, "video"), has_kind(summary, "image")),
           "ttl": 120, "actions": []})
}

/// When it has gone out, or not.
pub fn done_activity(summary: &Value) -> Option<Value> {
    let id = summary["post"].as_i64().unwrap_or(0);
    match s(summary, "state") {
        "posted" => Some(
            json!({"id": activity_id(id), "icon": "check", "priority": 70, "alert": true,
                   "title": "Posted to LinkedIn", "subtitle": first_line(summary), "ttl": 60,
                   "actions": [{"id": "open", "label": "Open"}]}),
        ),
        "failed" | "partial" | "unknown" => Some(
            json!({"id": activity_id(id), "icon": "triangle-alert", "priority": 80, "alert": true,
                   "title": "Not posted",
                   "subtitle": if summary["state"] == "unknown" { "It may have posted".to_string() } else {
                       first_target(summary)["error"].as_str().unwrap_or("LinkedIn refused it").chars().take(80).collect()
                   },
                   "ttl": 300,
                   "actions": [{"id": "open", "label": "Open", "opens": {"ext": crate::panel_ext::EXT_ID, "view_id": "posts"}}]}),
        ),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn local(ts: i64) -> NaiveDateTime {
        chrono::DateTime::from_timestamp(ts, 0).unwrap().naive_utc()
    }

    // 2026-11-27 10:00 UTC
    const NOW: i64 = 1_795_773_600;

    fn summary(state: &str, target: &str) -> Value {
        json!({"post": 4, "state": state, "first_line": "Shipped the recorder (finally)", "media": 1,
               "media_words": "1 image", "created_by": "human", "created_at": NOW - 86_400, "updated_at": NOW,
               "blocked": false, "action": 9,
               "targets": [{"platform": "linkedin", "state": target, "url": "https://www.linkedin.com/feed/update/urn:li:share:1/",
                            "error": null, "visibility": "PUBLIC", "posted_at": if state == "posted" { json!(NOW) } else { Value::Null }}]})
    }

    #[test]
    fn rows_say_the_state_with_a_glyph_and_put_the_day_last() {
        let today = "2026-11-27";
        let w = post_row(&summary("waiting", "draft"), today, &local);
        assert_eq!(w["glyph"]["kind"], "dot");
        assert_eq!(w["accessories"][0]["text"], "1 image");
        assert_eq!(w["accessories"][1]["text"], "Yesterday");
        assert_eq!(w["actions"][0]["id"], "post");
        let mut blocked = summary("waiting", "draft");
        blocked["blocked"] = json!(true);
        let b = post_row(&blocked, today, &local);
        assert_eq!(b["accessories"][0]["text"], "Can't post");
        assert_eq!(b["actions"][0]["id"], "edit", "nothing to post: ↵ edits");
        let p = post_row(&summary("posted", "posted"), today, &local);
        assert_eq!(
            (
                p["glyph"]["kind"].as_str(),
                p["accessories"][1]["text"].as_str()
            ),
            (Some("tick"), Some("Today"))
        );
        let delete = p["actions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["id"] == "delete")
            .unwrap();
        assert_eq!(delete["confirm"]["confirm_label"], "Delete");
        let mut video = summary("sending", "media_ready");
        video["media_words"] = json!("Video");
        assert_eq!(
            post_row(&video, today, &local)["accessories"][0]["text"],
            "LinkedIn is processing the video"
        );
        let u = post_row(&summary("unknown", "unknown"), today, &local);
        assert_eq!(u["accessories"][0]["text"], "Did it post?");
        assert_eq!(u["actions"][0]["label"], "It posted");
    }

    #[test]
    fn the_text_is_shown_literally_and_the_form_turns_into_one_request() {
        let p = literal_paragraphs("Shipped *it* <b>now</b>\n#rust (finally)\n\n\nSecond");
        assert_eq!(p.len(), 2);
        assert_eq!(
            p[0]["html"],
            "Shipped *it* &lt;b&gt;now&lt;/b&gt;<br>#rust (finally)"
        );
        let r = form_request(
            &json!({"text": "hi\n", "media": ["/p/a.png", "/v/b.mp4", "/p/c.jpg"],
                                     "alt": "first\nsecond", "visibility": "connections"}),
        );
        assert_eq!(r["text"], "hi\n", "the text is kept as typed");
        assert_eq!(r["media"][0]["alt"], "first");
        assert_eq!(
            r["media"][1]["alt"],
            Value::Null,
            "a video takes no alt line"
        );
        assert_eq!(r["media"][2]["alt"], "second");
        assert_eq!(r["visibility"], "connections");
        assert_eq!(
            error_field("demo.mp4: not an image (JPG, PNG, GIF)"),
            "media"
        );
        assert_eq!(error_field("text is empty"), "text");
        let f = compose_form(
            Some(&json!({"text": "x", "media": ["/p/a.png"]})),
            Some(("media", "a.png: no such file")),
            &[],
            "PUBLIC",
        );
        assert_eq!(f["fields"][1]["error"], "a.png: no such file");
        assert_eq!(f["fields"][3]["value"], "public");
        assert_eq!(f["dirty_guard"], true);
    }

    #[test]
    fn the_preview_has_the_text_the_media_the_checks_and_what_enter_does() {
        let post = json!({"post": 4, "state": "waiting", "blocked": [], "frames": [{"ord": 1, "file": "/c/f.png"}],
            "summary": summary("waiting", "draft"),
            "full": {"post": {"created_by": "agent:claude", "updated_at": NOW},
                     "texts": [{"text": "Hello\nworld", "checks": [{"level": "warn", "code": "person", "message": "Mentions Jazer"}]}],
                     "media": [{"ord": 0, "path": "/p/a.png", "kind": "image", "alt": "The window", "bytes": 2048},
                               {"ord": 1, "path": "/v/d.mp4", "kind": "video", "duration_ms": 42_000, "width": 1280,
                                "height": 720, "bytes": 18_874_368}],
                     "targets": [{"visibility": "CONNECTIONS", "state": "draft"}]}});
        let p = post_preview(&post, Some("Sam"), true, "2026-11-27", &local);
        let tags: Vec<&str> = p["tags"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["text"].as_str().unwrap())
            .collect();
        assert_eq!(tags, ["Connections only", "as Sam", "From an agent"]);
        let types: Vec<&str> = p["blocks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|b| b["type"].as_str().unwrap())
            .collect();
        assert_eq!(
            types,
            ["paragraph", "image", "image", "callout", "paragraph"]
        );
        assert_eq!(p["blocks"][1]["alt"], "The window");
        assert_eq!(p["blocks"][2]["path"], "/c/f.png");
        assert_eq!(
            p["blocks"][2]["alt"],
            "Video · 0:42 · 1280×720 · 18 MB · d.mp4"
        );
        assert!(p["blocks"][4]["html"]
            .as_str()
            .unwrap()
            .starts_with("↵ posts exactly this"));
        // An older Katniss gets the media as a list.
        let old = post_preview(&post, None, false, "2026-11-27", &local);
        assert_eq!(old["blocks"][1]["type"], "list");
        assert_eq!(post_status(&post), "11 of 3,000 characters · 1 image");
    }

    #[test]
    fn the_card_and_the_island_say_where_linkedin_stands() {
        let st = |state: &str, days: i64| {
            json!({"accounts": [{"state": state, "account": "Sam", "days_left": days, "expires_at": NOW + days * 86_400}],
                   "posted": 3, "waiting": 1, "public_projects": 2})
        };
        assert_eq!(
            card_row(&st("connected", 52))["accessories"][0]["text"],
            "On"
        );
        assert_eq!(
            card_row(&st("connected", 5))["accessories"][0]["text"],
            "Sign in again"
        );
        let setup = card_row(&st("needs_app", 0));
        assert_eq!(setup["actions"][0]["id"], "copy-setup");
        assert!(setup["actions"]
            .as_array()
            .unwrap()
            .iter()
            .all(|a| a["id"] != "disconnect"));
        let pv = card_preview(&st("connected", 52), "2026-11-27", &local);
        assert_eq!(pv["blocks"][0]["items"][1]["note"], "52 days left");
        assert_eq!(
            status_line(&json!({"waiting": 1, "sent": 3, "problems": 1}), Some(52)),
            "1 problem · 1 waiting · 3 sent · LinkedIn sign-in lasts 52 more days"
        );
        let mut sending = summary("sending", "uploading");
        sending["media_words"] = json!("Video");
        assert_eq!(
            posting_activity(&sending)["subtitle"],
            "Uploading the video"
        );
        assert_eq!(
            done_activity(&summary("posted", "posted")).unwrap()["title"],
            "Posted to LinkedIn"
        );
        assert!(done_activity(&summary("waiting", "draft")).is_none());
        let proj =
            project_row(&json!({"id": 3, "key": "katniss", "name": "Katniss", "public": true}));
        assert_eq!(proj["actions"][0]["id"], "private");
        assert_eq!(proj["accessories"][0]["text"], "Public");
    }
}
