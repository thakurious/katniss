//! Typed blocks for Katniss's protocol v5 (the design system's "Content rendering"): what a detail view or a preview
//! draws when Katniss sends `blocks` itself. Katniss parses Markdown into blocks only when a preview has none, so a
//! preview that needs a block Markdown can't say (a conversation's `turn`, `sources`, a `transcript`, a `diff`, a
//! `mail`) carries every block, its prose converted here. No Markdown crate: only what Katniss's own text uses
//! (headings, paragraphs, nested and task lists, fenced code, quotes, GFM tables, dividers) and the contract's inline
//! HTML (`<b> <i> <s> <code> <a href> <cite> <br>`, everything else escaped). Pure functions over strings and JSON.

use serde_json::{json, Value};

/// `& < > "` escaped: text that is safe inside the inline HTML Katniss draws.
pub fn esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            c => o.push(c),
        }
    }
    o
}

const HARD_BREAK: char = '\u{0}';

fn superscript_digit(c: char) -> Option<char> {
    let i = "⁰¹²³⁴⁵⁶⁷⁸⁹".chars().position(|d| d == c)?;
    char::from_digit(i as u32, 10)
}

/// Inline Markdown as the contract's inline HTML: emphasis, strong, strikethrough, code spans, links, Obsidian wiki
/// links (`obsidian-wiki:` targets), `[3]` and superscript citations (`<cite>`), images as their alt text, a soft line
/// break as a space and a hard one (two spaces or `\` at the end of a line) as `<br>`.
pub fn inline(md: &str) -> String {
    let lines: Vec<&str> = md.split('\n').collect();
    let mut s = String::with_capacity(md.len());
    for (i, l) in lines.iter().enumerate() {
        if i + 1 == lines.len() {
            s.push_str(l.trim_end());
        } else if l.ends_with("  ") || l.ends_with('\\') {
            s.push_str(l.trim_end().trim_end_matches('\\'));
            s.push(HARD_BREAK);
        } else {
            s.push_str(l.trim_end());
            s.push(' ');
        }
    }
    let chars: Vec<char> = s.trim().chars().collect();
    render(&chars)
}

/// Where the run `pat` next starts in `c` at or after `from`.
fn find(c: &[char], from: usize, pat: &[char]) -> Option<usize> {
    (from..=c.len().saturating_sub(pat.len())).find(|&i| c[i..].starts_with(pat))
}

fn word(c: Option<&char>) -> bool {
    c.is_some_and(|c| c.is_alphanumeric())
}

fn render(c: &[char]) -> String {
    let mut out = String::new();
    let mut i = 0;
    while i < c.len() {
        let ch = c[i];
        match ch {
            HARD_BREAK => {
                out.push_str("<br>");
                i += 1;
            }
            '\\' if c.get(i + 1).is_some_and(|n| n.is_ascii_punctuation()) => {
                out.push_str(&esc(&c[i + 1].to_string()));
                i += 2;
            }
            '`' => {
                let n = c[i..].iter().take_while(|&&x| x == '`').count();
                let fence: Vec<char> = std::iter::repeat_n('`', n).collect();
                match find(c, i + n, &fence) {
                    Some(end) => {
                        let inner: String = c[i + n..end].iter().collect();
                        out.push_str(&format!("<code>{}</code>", esc(inner.trim())));
                        i = end + n;
                    }
                    None => {
                        out.push_str(&fence.iter().collect::<String>());
                        i += n;
                    }
                }
            }
            '~' if c.get(i + 1) == Some(&'~') => match find(c, i + 2, &['~', '~']) {
                Some(end) if end > i + 2 => {
                    out.push_str(&format!("<s>{}</s>", render(&c[i + 2..end])));
                    i = end + 2;
                }
                _ => {
                    out.push_str("~~");
                    i += 2;
                }
            },
            '*' | '_' => {
                // `_` only at a word's edge: `snake_case` stays as it is.
                let opens = ch == '*' || !word(i.checked_sub(1).and_then(|p| c.get(p)));
                let double = c.get(i + 1) == Some(&ch);
                let (n, tag) = if double { (2, "b") } else { (1, "i") };
                let pat: Vec<char> = std::iter::repeat_n(ch, n).collect();
                let close = opens
                    .then(|| {
                        let mut from = i + n;
                        loop {
                            let end = find(c, from, &pat)?;
                            // A single mark is not half of a double one; `_` closes at a word's edge.
                            let doubled = !double && c.get(end + 1) == Some(&ch);
                            let edge = ch == '*' || !word(c.get(end + n));
                            if end > i + n && !doubled && edge && !c[end - 1].is_whitespace() {
                                return Some(end);
                            }
                            from = end + if doubled { 2 } else { 1 };
                        }
                    })
                    .flatten()
                    .filter(|_| c.get(i + n).is_some_and(|x| !x.is_whitespace()));
                match close {
                    Some(end) => {
                        out.push_str(&format!("<{tag}>{}</{tag}>", render(&c[i + n..end])));
                        i = end + n;
                    }
                    None => {
                        out.push(ch);
                        i += 1;
                    }
                }
            }
            '!' if c.get(i + 1) == Some(&'[') => match link_at(c, i + 1) {
                Some((label, _, end)) => {
                    out.push_str(&esc(&label.iter().collect::<String>()));
                    i = end;
                }
                None => {
                    out.push('!');
                    i += 1;
                }
            },
            '[' if c.get(i + 1) == Some(&'[') => match find(c, i + 2, &[']', ']']) {
                Some(end) => {
                    let inner: String = c[i + 2..end].iter().collect();
                    let (path, label) = match inner.split_once('|') {
                        Some((p, l)) => (p.trim().to_string(), l.trim().to_string()),
                        None => {
                            let last = inner.rsplit('/').next().unwrap_or(&inner);
                            let label = last.strip_suffix(".md").unwrap_or(last).to_string();
                            (inner.trim().to_string(), label)
                        }
                    };
                    out.push_str(&format!(
                        "<a href=\"obsidian-wiki:{}\">{}</a>",
                        esc(&path),
                        esc(&label)
                    ));
                    i = end + 2;
                }
                None => {
                    out.push('[');
                    i += 1;
                }
            },
            '[' => {
                if let Some((label, url, end)) = link_at(c, i) {
                    out.push_str(&format!("<a href=\"{}\">{}</a>", esc(&url), render(label)));
                    i = end;
                } else if let Some(end) = find(c, i + 1, &[']']).filter(|&e| {
                    e > i + 1
                        && c[i + 1..e].iter().all(char::is_ascii_digit)
                        && c.get(e + 1) != Some(&'(')
                }) {
                    let n: String = c[i + 1..end].iter().collect();
                    out.push_str(&format!("<cite>{n}</cite>"));
                    i = end + 1;
                } else {
                    out.push('[');
                    i += 1;
                }
            }
            c0 if superscript_digit(c0).is_some() => {
                // `⁶ ¹¹` cites 6 and 11; `⁶¹¹` is one number.
                let mut n = String::new();
                let mut cites = Vec::new();
                let mut j = i;
                while j < c.len() {
                    if let Some(d) = superscript_digit(c[j]) {
                        n.push(d);
                        j += 1;
                    } else if matches!(c[j], ' ' | ',')
                        && !n.is_empty()
                        && c[j + 1..]
                            .iter()
                            .find(|x| !matches!(x, ' ' | ','))
                            .is_some_and(|x| superscript_digit(*x).is_some())
                    {
                        cites.push(std::mem::take(&mut n));
                        j += 1;
                    } else {
                        break;
                    }
                }
                cites.push(n);
                for n in cites.into_iter().filter(|n| !n.is_empty()) {
                    out.push_str(&format!("<cite>{n}</cite>"));
                }
                i = j;
            }
            '&' | '<' | '>' | '"' => {
                out.push_str(&esc(&ch.to_string()));
                i += 1;
            }
            _ => {
                out.push(ch);
                i += 1;
            }
        }
    }
    out
}

/// `[label](url)` starting at `c[i] == '['`: the label, the URL and where the link ends.
fn link_at(c: &[char], i: usize) -> Option<(&[char], String, usize)> {
    let mut depth = 0;
    let mut close = None;
    for (j, &x) in c.iter().enumerate().skip(i) {
        match x {
            '[' => depth += 1,
            ']' => {
                depth -= 1;
                if depth == 0 {
                    close = Some(j);
                    break;
                }
            }
            _ => {}
        }
    }
    let close = close?;
    if c.get(close + 1) != Some(&'(') {
        return None;
    }
    let end = find(c, close + 2, &[')'])?;
    let target: String = c[close + 2..end].iter().collect();
    // `(url "title")`: the title is dropped.
    let url = target.split_whitespace().next().unwrap_or("").to_string();
    Some((&c[i + 1..close], url, end + 1))
}

// ---------------------------------------------------------------- blocks

/// Markdown made into blocks: front matter and HTML comments (Katniss's region markers) dropped first.
pub fn from_markdown(md: &str) -> Vec<Value> {
    let body = match md.strip_prefix("---\n") {
        Some(rest) => rest.split_once("\n---").map_or(md, |(_, b)| b),
        None => md,
    };
    let mut clean = String::with_capacity(body.len());
    let mut rest = body;
    while let Some(start) = rest.find("<!--") {
        clean.push_str(&rest[..start]);
        rest = rest[start..]
            .find("-->")
            .map_or("", |end| &rest[start + end + 3..]);
    }
    clean.push_str(rest);
    let lines: Vec<String> = clean.lines().map(|l| l.replace('\t', "    ")).collect();
    let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
    parse(&refs)
}

fn indent(l: &str) -> usize {
    l.len() - l.trim_start_matches(' ').len()
}

fn blank(l: &str) -> bool {
    l.chars().all(|c| c.is_whitespace() || c == '\u{a0}')
}

/// `(ordered, start, marker width)` when `t` (a trimmed line) starts a list item.
fn marker(t: &str) -> Option<(bool, u64, usize)> {
    for m in ["- ", "* ", "+ "] {
        if t.starts_with(m) || t == m.trim_end() {
            return Some((false, 1, 2));
        }
    }
    let digits = t.chars().take_while(char::is_ascii_digit).count();
    if (1..=9).contains(&digits) {
        let after = &t[digits..];
        if after.starts_with(". ") || after.starts_with(") ") || after == "." || after == ")" {
            return Some((true, t[..digits].parse().unwrap_or(1), digits + 2));
        }
    }
    None
}

fn fence(t: &str) -> Option<&str> {
    ["```", "~~~"].into_iter().find(|f| t.starts_with(f))
}

fn heading(t: &str) -> Option<(usize, &str)> {
    let n = t.chars().take_while(|&c| c == '#').count();
    let rest = &t[n..];
    ((1..=6).contains(&n) && (rest.is_empty() || rest.starts_with(' ')))
        .then(|| (n, rest.trim().trim_end_matches('#').trim_end()))
}

fn divider(t: &str) -> bool {
    let s: String = t.chars().filter(|c| !c.is_whitespace()).collect();
    s.len() >= 3 && ['-', '*', '_'].iter().any(|m| s.chars().all(|c| c == *m))
}

fn table_sep(l: &str) -> bool {
    let t = l.trim();
    t.contains('-')
        && t.contains('|') | t.starts_with(':') | t.starts_with('-')
        && t.chars().all(|c| matches!(c, '|' | '-' | ':' | ' '))
}

fn cells(l: &str) -> Vec<String> {
    let t = l.trim();
    let t = t.strip_prefix('|').unwrap_or(t);
    let t = t.strip_suffix('|').unwrap_or(t);
    t.split('|').map(|c| c.trim().to_string()).collect()
}

/// A line that ends a paragraph: a heading, a fence, a quote, a divider or a list item.
fn starts_block(l: &str) -> bool {
    let t = l.trim_start();
    heading(t).is_some()
        || fence(t).is_some()
        || t.starts_with('>')
        || divider(t)
        || marker(t).is_some_and(|(ordered, start, _)| !ordered || start == 1)
}

fn parse(lines: &[&str]) -> Vec<Value> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        let t = line.trim_start();
        if blank(line) {
            i += 1;
            continue;
        }
        if let Some(f) = fence(t) {
            let lang = t[3..].split_whitespace().next().unwrap_or("").to_string();
            let pad = indent(line);
            let mut text = Vec::new();
            i += 1;
            while i < lines.len() && !lines[i].trim_start().starts_with(f) {
                let l = lines[i];
                text.push(&l[indent(l).min(pad)..]);
                i += 1;
            }
            i += 1;
            out.push(json!({"type": "code", "lang": lang, "text": text.join("\n")}));
            continue;
        }
        if let Some((level, text)) = heading(t) {
            out.push(json!({"type": "heading", "level": level, "html": inline(text)}));
            i += 1;
            continue;
        }
        if divider(t) && marker(t).is_none_or(|_| !t.contains(char::is_alphanumeric)) {
            out.push(json!({"type": "divider"}));
            i += 1;
            continue;
        }
        if t.starts_with('>') {
            let mut inner = Vec::new();
            while i < lines.len() && lines[i].trim_start().starts_with('>') {
                let q = &lines[i].trim_start()[1..];
                inner.push(q.strip_prefix(' ').unwrap_or(q));
                i += 1;
            }
            out.push(json!({"type": "quote", "blocks": parse(&inner)}));
            continue;
        }
        if line.contains('|') && lines.get(i + 1).is_some_and(|n| table_sep(n)) {
            let header: Vec<String> = cells(line).iter().map(|c| inline(c)).collect();
            let align: Vec<&str> = cells(lines[i + 1])
                .iter()
                .map(|c| match (c.starts_with(':'), c.ends_with(':')) {
                    (true, true) => "center",
                    (true, false) => "left",
                    (false, true) => "right",
                    _ => "none",
                })
                .collect();
            i += 2;
            let mut rows = Vec::new();
            while i < lines.len() && !blank(lines[i]) && lines[i].contains('|') {
                let mut r: Vec<String> = cells(lines[i]).iter().map(|c| inline(c)).collect();
                r.resize(header.len(), String::new());
                rows.push(r);
                i += 1;
            }
            out.push(json!({"type": "table", "align": align, "header": header, "rows": rows}));
            continue;
        }
        if let Some((ordered, start, _)) = marker(t) {
            let (list, next) = list_at(lines, i, ordered);
            out.push(json!({"type": "list", "ordered": ordered, "start": start, "items": list}));
            i = next;
            continue;
        }
        let mut para = vec![line.trim()];
        i += 1;
        while i < lines.len() && !blank(lines[i]) && !starts_block(lines[i]) {
            if lines[i].contains('|') && lines.get(i + 1).is_some_and(|n| table_sep(n)) {
                break;
            }
            para.push(lines[i].trim_start());
            i += 1;
        }
        out.push(json!({"type": "paragraph", "html": inline(&para.join("\n"))}));
    }
    out
}

/// The items of the list whose first item is `lines[at]`, and the line after it.
fn list_at(lines: &[&str], at: usize, ordered: bool) -> (Vec<Value>, usize) {
    let base = indent(lines[at]);
    let mut items = Vec::new();
    let mut i = at;
    while i < lines.len() {
        let line = lines[i];
        let t = line.trim_start();
        let Some((o, _, width)) = marker(t).filter(|(o, ..)| *o == ordered) else {
            break;
        };
        if indent(line) != base || o != ordered {
            break;
        }
        let col = base + width;
        let mut body: Vec<&str> = vec![t.get(width..).unwrap_or("")];
        i += 1;
        while i < lines.len() {
            let l = lines[i];
            if blank(l) {
                // A blank line belongs to the item when what follows is indented under it.
                match lines[i..].iter().position(|x| !blank(x)) {
                    Some(k) if indent(lines[i + k]) >= col.min(base + 2) => {
                        body.push("");
                        i += 1;
                        continue;
                    }
                    _ => break,
                }
            }
            let li = indent(l);
            if li > base {
                body.push(&l[li.min(col)..]);
                i += 1;
            } else if !starts_block(l) && !body.last().is_some_and(|b| b.is_empty()) {
                // A lazy continuation of the item's paragraph.
                body.push(l.trim_start());
                i += 1;
            } else {
                break;
            }
        }
        let mut checked = Value::Null;
        if let Some(first) = body.first_mut() {
            for (box_, state) in [("[ ] ", false), ("[x] ", true), ("[X] ", true)] {
                if let Some(rest) = first.strip_prefix(box_) {
                    *first = rest;
                    checked = json!(state);
                }
            }
        }
        let mut blocks = parse(&body);
        let html = if blocks.first().is_some_and(|b| b["type"] == "paragraph") {
            blocks.remove(0)["html"].as_str().unwrap_or("").to_string()
        } else {
            String::new()
        };
        items.push(json!({"html": html, "checked": checked, "blocks": blocks}));
        // Blank lines between items keep the list going.
        while i < lines.len() && blank(lines[i]) {
            match lines[i..].iter().position(|x| !blank(x)) {
                Some(k)
                    if indent(lines[i + k]) == base
                        && marker(lines[i + k].trim_start())
                            .is_some_and(|(o, ..)| o == ordered) =>
                {
                    i += k;
                }
                _ => break,
            }
        }
    }
    (items, i)
}

// ---------------------------------------------------------------- the other blocks

/// A v4 tone (`ok warn blue muted accent danger`) as a v5 one (`success warning info accent danger`, `""` neutral).
pub fn tone(t: &str) -> &'static str {
    match t {
        "ok" | "success" => "success",
        "warn" | "warning" => "warning",
        "blue" | "info" => "info",
        "accent" => "accent",
        "danger" => "danger",
        _ => "",
    }
}

/// A `properties` block from v4 property objects `{label, value, tone?, note?}` (values stay plain text).
pub fn properties(items: &[Value]) -> Value {
    let items: Vec<Value> = items
        .iter()
        .filter(|p| p["label"].is_string() && !p["value"].is_null())
        .map(|p| {
            let mut x = json!({"label": p["label"], "value": p["value"]});
            if let Some(t) = p["tone"].as_str().map(tone).filter(|t| !t.is_empty()) {
                x["tone"] = json!(t);
            }
            if let Some(n) = p["note"].as_str() {
                x["note"] = json!(n);
            }
            x
        })
        .collect();
    json!({"type": "properties", "items": items})
}

pub fn callout(tone: &str, title: Option<&str>, text: &str) -> Value {
    let mut c = json!({"type": "callout", "tone": tone, "html": inline(text)});
    if let Some(t) = title {
        c["title"] = json!(inline(t));
    }
    c
}

pub fn paragraph(text: &str) -> Value {
    json!({"type": "paragraph", "html": inline(text)})
}

pub fn heading_block(level: u8, text: &str) -> Value {
    json!({"type": "heading", "level": level, "html": inline(text)})
}

/// A list of plain items (each inline Markdown); `task`: unchecked task items.
pub fn list(items: &[String], task: bool) -> Value {
    let items: Vec<Value> = items
        .iter()
        .map(|t| json!({"html": inline(t), "checked": if task { json!(false) } else { Value::Null }, "blocks": []}))
        .collect();
    json!({"type": "list", "ordered": false, "start": 1, "items": items})
}

pub fn turn(question: &str) -> Value {
    json!({"type": "turn", "question": question})
}

/// `[{n, title, meta, target?}]` as a `sources` block.
pub fn sources(items: Vec<Value>) -> Value {
    json!({"type": "sources", "items": items})
}

/// `mm:ss`, or `h:mm:ss` past an hour.
pub fn clock(ms: i64) -> String {
    let s = ms.max(0) / 1000;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{:02}:{:02}", s / 60, s % 60)
    }
}

/// Whether every word of `query` is in `text` (case-insensitive); an empty query matches nothing.
pub fn matches(text: &str, query: &str) -> bool {
    let t = text.to_lowercase();
    let mut words = query.split_whitespace().peekable();
    words.peek().is_some() && words.all(|w| t.contains(&w.to_lowercase()))
}

/// The plain text of the blocks, for a v4 Katniss's `markdown` beside them and for tests.
pub fn plain(blocks: &[Value]) -> String {
    fn strip(h: &str) -> String {
        let mut o = String::new();
        let mut tag = false;
        let h = h.replace("<cite>", "[").replace("</cite>", "]");
        for c in h.chars() {
            match c {
                '<' => tag = true,
                '>' if tag => tag = false,
                c if !tag => o.push(c),
                _ => {}
            }
        }
        o.replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&amp;", "&")
    }
    let mut out = Vec::new();
    for b in blocks {
        let h = b["html"].as_str().map(strip);
        match b["type"].as_str().unwrap_or("") {
            "heading" => out.push(format!("## {}", h.unwrap_or_default())),
            "list" => {
                for it in b["items"].as_array().into_iter().flatten() {
                    out.push(format!("- {}", strip(it["html"].as_str().unwrap_or(""))));
                }
            }
            "code" => out.push(b["text"].as_str().unwrap_or("").to_string()),
            "quote" | "mail" => out.push(plain(b["blocks"].as_array().map_or(&[][..], |a| a))),
            "turn" => out.push(format!("## {}", b["question"].as_str().unwrap_or(""))),
            "sources" => {
                for s in b["items"].as_array().into_iter().flatten() {
                    out.push(format!(
                        "- [{}] {} · {}",
                        s["n"],
                        s["title"].as_str().unwrap_or(""),
                        s["meta"].as_str().unwrap_or("")
                    ));
                }
            }
            "transcript" => {
                for s in b["segments"].as_array().into_iter().flatten() {
                    out.push(format!(
                        "{} · {} — {}",
                        s["speaker"].as_str().unwrap_or(""),
                        s["t"].as_str().unwrap_or(""),
                        strip(s["html"].as_str().unwrap_or(""))
                    ));
                }
            }
            "properties" | "diff" => {
                for p in b["items"]
                    .as_array()
                    .or(b["rows"].as_array())
                    .into_iter()
                    .flatten()
                {
                    out.push(format!(
                        "- {}: {}",
                        p["label"].as_str().unwrap_or(""),
                        p["value"].as_str().or(p["new"].as_str()).unwrap_or("")
                    ));
                }
            }
            "timeline" => {
                for it in b["items"].as_array().into_iter().flatten() {
                    let mut line = format!(
                        "- {} {}",
                        it["time"].as_str().unwrap_or(""),
                        it["title"].as_str().unwrap_or("")
                    );
                    if let Some(m) = it["meta"].as_str().filter(|m| !m.is_empty()) {
                        line.push_str(&format!(" · {m}"));
                    }
                    out.push(line);
                }
            }
            "metrics" => {
                for it in b["items"].as_array().into_iter().flatten() {
                    out.push(format!(
                        "- {}: {}",
                        it["label"].as_str().unwrap_or(""),
                        it["value"].as_str().unwrap_or("")
                    ));
                }
            }
            _ => out.extend(h),
        }
    }
    out.join("\n\n")
}

/// The `timeline` block of protocol `ext-ui-4` (a Daybook's day): `{time, title, meta?, icon?, tone?}` rows, `title`
/// inline Markdown (Katniss's titles are escaped so they draw as written), at most 500 (Katniss's limit).
pub fn timeline(items: Vec<Value>) -> Value {
    let items: Vec<Value> = items.into_iter().take(500).collect();
    json!({"type": "timeline", "items": items})
}

/// One row of a `timeline`.
pub fn timeline_item(time: &str, title: &str, meta: &str, icon: &str) -> Value {
    let mut it = json!({"time": time, "title": escape_md(title)});
    if !meta.is_empty() {
        it["meta"] = json!(meta);
    }
    if !icon.is_empty() {
        it["icon"] = json!(icon);
    }
    it
}

/// The `metrics` block of protocol `ext-ui-4`: 1–4 tiles `{label, value, tone?, hint?, sparkline?}`, values plain text.
pub fn metrics(items: Vec<Value>) -> Value {
    json!({"type": "metrics", "items": items})
}

/// Plain text that an inline Markdown renderer draws as written: the punctuation that opens emphasis, code, a link,
/// strikethrough or HTML is backslashed (CommonMark escapes).
pub fn escape_md(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        if matches!(c, '\\' | '*' | '_' | '`' | '[' | ']' | '<' | '~') {
            o.push('\\');
        }
        o.push(c);
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inline_markdown_becomes_the_contracts_inline_html_and_nothing_else() {
        assert_eq!(
            inline("**25 Aug** Paygate was *added* [1] with `a<b` & ~~old~~"),
            "<b>25 Aug</b> Paygate was <i>added</i> <cite>1</cite> with <code>a&lt;b</code> &amp; <s>old</s>"
        );
        assert_eq!(
            inline("see [the PR](https://x/1?a=1&b=\"2\") and [[Katniss/Features/x.md]] or [[a/b|Bee]]"),
            "see <a href=\"https://x/1?a=1&amp;b=&quot;2&quot;\">the PR</a> and \
             <a href=\"obsidian-wiki:Katniss/Features/x.md\">x</a> or <a href=\"obsidian-wiki:a/b\">Bee</a>"
        );
        // Superscripts: separated runs are several citations, a run is one number.
        assert_eq!(inline("done⁶ ¹¹"), "done<cite>6</cite><cite>11</cite>");
        assert_eq!(inline("done⁶¹¹"), "done<cite>611</cite>");
        // snake_case and a lone star stay text; a soft break is a space, two spaces a hard one.
        assert_eq!(
            inline("set meetings.delete_old_audio * 2"),
            "set meetings.delete_old_audio * 2"
        );
        assert_eq!(inline("one\ntwo  \nthree"), "one two<br>three");
        assert_eq!(
            inline("<script>x</script>"),
            "&lt;script&gt;x&lt;/script&gt;"
        );
        assert_eq!(
            inline("![a chart](x.png) and [3](x)"),
            "a chart and <a href=\"x\">3</a>"
        );
        assert_eq!(inline("__strong__ and _em_"), "<b>strong</b> and <i>em</i>");
    }

    #[test]
    fn markdown_becomes_headings_paragraphs_lists_code_quotes_tables_and_dividers() {
        let md = "---\nkind: daybook\n---\n<!-- katniss:begin x -->\n# Tue 24 Nov\n\nWorked on\nthe mandate flow [1].\n\n\
                  - one\n  - nested\n- [x] two\n\n3. three\n4. four\n\n```rust\nfn x() {}\n```\n\n> quoted\n> more\n\n\
                  | A | B |\n|:--|--:|\n| 1 | 2 |\n\n---\n<!-- katniss:end x -->";
        let b = from_markdown(md);
        let types: Vec<&str> = b.iter().map(|x| x["type"].as_str().unwrap()).collect();
        assert_eq!(
            types,
            [
                "heading",
                "paragraph",
                "list",
                "list",
                "code",
                "quote",
                "table",
                "divider"
            ]
        );
        assert_eq!(
            b[0],
            json!({"type": "heading", "level": 1, "html": "Tue 24 Nov"})
        );
        assert_eq!(b[1]["html"], "Worked on the mandate flow <cite>1</cite>.");
        assert_eq!(b[2]["items"][0]["html"], "one");
        assert_eq!(b[2]["items"][0]["checked"], Value::Null);
        assert_eq!(b[2]["items"][0]["blocks"][0]["items"][0]["html"], "nested");
        assert_eq!(
            b[2]["items"][1],
            json!({"html": "two", "checked": true, "blocks": []})
        );
        assert_eq!(
            (b[3]["ordered"].clone(), b[3]["start"].clone()),
            (json!(true), json!(3))
        );
        assert_eq!(
            b[4],
            json!({"type": "code", "lang": "rust", "text": "fn x() {}"})
        );
        assert_eq!(b[5]["blocks"][0]["html"], "quoted more");
        assert_eq!(b[6]["align"], json!(["left", "right"]));
        assert_eq!(b[6]["rows"], json!([["1", "2"]]));
    }

    #[test]
    fn a_loose_list_is_one_list_and_a_paragraph_after_it_is_its_own() {
        let b = from_markdown("- a\n\n- b\n\nAfter.");
        assert_eq!(b.len(), 2, "{b:?}");
        assert_eq!(b[0]["items"].as_array().unwrap().len(), 2);
        assert_eq!(b[1]["html"], "After.");
        // A list straight after a paragraph line starts a list.
        let b = from_markdown("Decisions:\n- keep it\n- ship it");
        assert_eq!(b[0]["html"], "Decisions:");
        assert_eq!(b[1]["items"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn the_other_blocks_have_the_contracts_shapes() {
        let p = properties(&[
            json!({"label": "State", "value": "merged", "tone": "ok"}),
            json!({"label": "Due", "value": "Fri", "tone": "muted", "note": "2 days"}),
        ]);
        assert_eq!(
            p,
            json!({"type": "properties", "items": [{"label": "State", "value": "merged", "tone": "success"},
                   {"label": "Due", "value": "Fri", "note": "2 days"}]})
        );
        assert_eq!(
            callout("info", None, "↵ asks **Claude**")["html"],
            "↵ asks <b>Claude</b>"
        );
        assert_eq!(clock(192_000), "03:12");
        assert_eq!(clock(3_723_000), "1:02:03");
        assert!(matches("We ship the Mandate flow", "mandate ship"));
        assert!(!matches("We ship", ""));
        assert_eq!(
            list(&["a".into()], true)["items"][0]["checked"],
            json!(false)
        );
    }

    #[test]
    fn plain_text_reads_back_what_the_blocks_say() {
        let b = from_markdown("## Summary\n\n- a **b**\n\nText & more [2].");
        assert_eq!(plain(&b), "## Summary\n\n- a b\n\nText & more [2].");
    }
}
