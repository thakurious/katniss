//! Markdown → blocks (Phase 17.D, P-D45 / D6). An extension's Markdown preview, or a streamed answer, becomes a list of
//! typed blocks the panel draws with native delegates (`Prose`), so legacy previews look like block previews. The
//! block and inline-HTML shapes are the contract in `EXTENSIONS.md` §Blocks; anything outside them is escaped text.
//!
//! Before parsing, YAML front matter and HTML comments (Katniss region markers among them) are dropped and Obsidian
//! wiki links become ordinary links; fenced code and code spans are left alone. Citations (`¹`, `⁶ ¹¹`, `[3]`) are
//! recognised in the parsed text rather than the source, so code never grows citations and `[3](x)` stays a link.

use pulldown_cmark::{Alignment, CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
use serde_json::{json, Value};

type Events<'a> = std::iter::Peekable<Parser<'a>>;

/// Markdown to a JSON array of blocks: heading, paragraph, list, code, quote, table, divider.
pub fn markdown_to_blocks(md: &str) -> Value {
    let text = prepare(md);
    let mut opts = Options::empty();
    opts.insert(Options::ENABLE_TABLES);
    opts.insert(Options::ENABLE_TASKLISTS);
    opts.insert(Options::ENABLE_STRIKETHROUGH);
    let mut ev = Parser::new_ext(&text, opts).peekable();
    Value::Array(blocks_until(&mut ev, None))
}

// ---- pre-pass -------------------------------------------------------------------------------------------------

/// Drops front matter and HTML comments and rewrites wiki links, outside fenced code and code spans.
fn prepare(md: &str) -> String {
    let md = md.strip_prefix('\u{feff}').unwrap_or(md);
    let md = strip_front_matter(md);
    let mut out = String::with_capacity(md.len());
    let mut fence: Option<(char, usize)> = None;
    let mut in_comment = false;
    for line in md.split_inclusive('\n') {
        let mut rest = line;
        let mut had_comment = false;
        if in_comment {
            match rest.find("-->") {
                Some(end) => {
                    rest = &rest[end + 3..];
                    in_comment = false;
                    had_comment = true;
                }
                None => continue,
            }
        } else if let Some((ch, n)) = fence {
            out.push_str(line);
            let t = line.trim();
            let run = t.chars().take_while(|c| *c == ch).count();
            if run >= n && run == t.chars().count() {
                fence = None;
            }
            continue;
        } else if let Some(open) = fence_open(line) {
            fence = Some(open);
            out.push_str(line);
            continue;
        }
        let (text, comment) = inline_pass(rest, &mut in_comment);
        if (had_comment || comment) && text.trim().is_empty() {
            // A line that only held a comment (a region marker) disappears entirely.
            continue;
        }
        out.push_str(&text);
        if in_comment && !text.ends_with('\n') {
            out.push('\n');
        }
    }
    out
}

/// A leading `---` … `---` (or `...`) block; without a closing line the text is left as it is.
fn strip_front_matter(md: &str) -> &str {
    let mut lines = md.split_inclusive('\n');
    let Some(first) = lines.next() else {
        return md;
    };
    if first.trim_end() != "---" {
        return md;
    }
    let mut off = first.len();
    for l in lines {
        off += l.len();
        let t = l.trim_end();
        if t == "---" || t == "..." {
            return &md[off..];
        }
    }
    md
}

/// ```` ``` ```` or `~~~` (three or more) opens a fence; a backtick fence's info string has no backtick.
fn fence_open(line: &str) -> Option<(char, usize)> {
    let t = line.trim_start();
    let ch = t.chars().next().filter(|c| *c == '`' || *c == '~')?;
    let n = t.chars().take_while(|c| *c == ch).count();
    if n < 3 || (ch == '`' && t[n..].contains('`')) {
        return None;
    }
    Some((ch, n))
}

/// One line (or the rest of one): drops comments, rewrites wiki links, copies code spans verbatim. Returns the text and
/// whether a comment was removed.
fn inline_pass(s: &str, in_comment: &mut bool) -> (String, bool) {
    let mut out = String::with_capacity(s.len());
    let mut had = false;
    let mut i = 0;
    while i < s.len() {
        let rest = &s[i..];
        if let Some(body) = rest.strip_prefix("<!--") {
            had = true;
            match body.find("-->") {
                Some(end) => {
                    i += 4 + end + 3;
                    continue;
                }
                None => {
                    *in_comment = true;
                    break;
                }
            }
        }
        if rest.starts_with('`') {
            let n = rest.bytes().take_while(|b| *b == b'`').count();
            if let Some(close) = closing_backticks(&rest[n..], n) {
                let end = n + close + n;
                out.push_str(&rest[..end]);
                i += end;
            } else {
                out.push_str(&rest[..n]);
                i += n;
            }
            continue;
        }
        if let Some(body) = rest.strip_prefix("[[") {
            if let Some(end) = body.find("]]") {
                if let Some(link) = wiki_link(&body[..end]) {
                    out.push_str(&link);
                    i += 2 + end + 2;
                    continue;
                }
            }
        }
        let c = rest.chars().next().expect("non-empty");
        out.push(c);
        i += c.len_utf8();
    }
    (out, had)
}

/// The offset of a run of exactly `n` backticks in `s`.
fn closing_backticks(s: &str, n: usize) -> Option<usize> {
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'`' {
            let run = b[i..].iter().take_while(|c| **c == b'`').count();
            if run == n {
                return Some(i);
            }
            i += run;
        } else {
            i += 1;
        }
    }
    None
}

/// `[[path|label]]` → `[label](<obsidian-wiki:path>)`; `[[path]]` is labelled with its last segment without `.md`.
fn wiki_link(inner: &str) -> Option<String> {
    if inner.contains(['[', ']', '\n']) {
        return None;
    }
    let (path, label) = match inner.split_once('|') {
        // `\|` is how a wiki link is written inside a table.
        Some((p, l)) => (p.strip_suffix('\\').unwrap_or(p).trim(), l.trim()),
        None => (inner.trim(), ""),
    };
    if path.is_empty() || path.contains(['<', '>']) {
        return None;
    }
    let label = if label.is_empty() {
        let seg = path.rsplit('/').next().unwrap_or(path);
        seg.strip_suffix(".md").unwrap_or(seg)
    } else {
        label
    };
    let mut text = String::with_capacity(label.len() + 8);
    for c in label.chars() {
        if c.is_ascii_punctuation() {
            text.push('\\');
        }
        text.push(c);
    }
    Some(format!("[{text}](<obsidian-wiki:{path}>)"))
}

// ---- blocks ---------------------------------------------------------------------------------------------------

/// Blocks until `end` (consumed) or the end of input.
fn blocks_until(ev: &mut Events, end: Option<TagEnd>) -> Vec<Value> {
    let mut out = Vec::new();
    loop {
        match ev.peek() {
            None => break,
            Some(Event::End(e)) => {
                let done = Some(*e) == end;
                ev.next();
                if done {
                    break;
                }
            }
            Some(e) if is_inline(e) => {
                let (h, _) = inline(ev, None);
                if !h.is_empty() {
                    out.push(json!({"type": "paragraph", "html": h}));
                }
            }
            Some(_) => out.extend(block(ev)),
        }
    }
    out
}

/// One block-level element (several when an unknown container is flattened).
fn block(ev: &mut Events) -> Vec<Value> {
    let Some(e) = ev.next() else {
        return Vec::new();
    };
    match e {
        Event::Start(Tag::Paragraph) => {
            let (h, _) = inline(ev, Some(TagEnd::Paragraph));
            if h.is_empty() {
                Vec::new()
            } else {
                vec![json!({"type": "paragraph", "html": h})]
            }
        }
        Event::Start(Tag::Heading { level, .. }) => {
            let (h, _) = inline(ev, Some(TagEnd::Heading(level)));
            vec![json!({"type": "heading", "level": level as u8, "html": h})]
        }
        Event::Start(Tag::BlockQuote(kind)) => {
            let blocks = blocks_until(ev, Some(TagEnd::BlockQuote(kind)));
            vec![json!({"type": "quote", "blocks": blocks})]
        }
        Event::Start(Tag::CodeBlock(kind)) => {
            let lang = match &kind {
                CodeBlockKind::Fenced(info) => info.split_whitespace().next().unwrap_or(""),
                CodeBlockKind::Indented => "",
            }
            .to_string();
            let mut text = String::new();
            for e in ev.by_ref() {
                match e {
                    Event::Text(t) | Event::Html(t) => text.push_str(&t),
                    Event::End(TagEnd::CodeBlock) => break,
                    _ => {}
                }
            }
            if text.ends_with('\n') {
                text.pop();
            }
            vec![json!({"type": "code", "lang": lang, "text": text})]
        }
        Event::Start(Tag::List(start)) => vec![list(ev, start)],
        Event::Start(Tag::Table(align)) => vec![table(ev, &align)],
        Event::Start(Tag::HtmlBlock) => {
            let mut raw = String::new();
            for e in ev.by_ref() {
                match e {
                    Event::Html(t) | Event::Text(t) => raw.push_str(&t),
                    Event::End(TagEnd::HtmlBlock) => break,
                    _ => {}
                }
            }
            raw_paragraph(&raw)
        }
        Event::Html(t) => raw_paragraph(&t),
        Event::Rule => vec![json!({"type": "divider"})],
        // Footnote definitions, definition lists and the like are not enabled; keep what they hold.
        Event::Start(tag) => blocks_until(ev, Some(tag.to_end())),
        _ => Vec::new(),
    }
}

/// Raw HTML outside the allowed inline tags is shown as escaped text.
fn raw_paragraph(raw: &str) -> Vec<Value> {
    let text = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() {
        Vec::new()
    } else {
        vec![json!({"type": "paragraph", "html": escape(&text)})]
    }
}

fn list(ev: &mut Events, start: Option<u64>) -> Value {
    let mut items = Vec::new();
    while let Some(e) = ev.next() {
        match e {
            Event::Start(Tag::Item) => items.push(item(ev)),
            Event::End(TagEnd::List(_)) => break,
            _ => {}
        }
    }
    json!({"type": "list", "ordered": start.is_some(), "start": start.unwrap_or(1), "items": items})
}

/// A list item: its first paragraph (or leading inline text, in a tight list) is `html`; everything after is `blocks`.
fn item(ev: &mut Events) -> Value {
    let mut html: Option<String> = None;
    let mut checked: Option<bool> = None;
    let mut blocks = Vec::new();
    loop {
        match ev.peek() {
            None => break,
            Some(Event::End(TagEnd::Item)) => {
                ev.next();
                break;
            }
            Some(Event::Start(Tag::Paragraph)) if html.is_none() && blocks.is_empty() => {
                ev.next();
                let (h, c) = inline(ev, Some(TagEnd::Paragraph));
                checked = checked.or(c);
                html = Some(h);
            }
            Some(e) if is_inline(e) => {
                let (h, c) = inline(ev, None);
                checked = checked.or(c);
                if html.is_none() && blocks.is_empty() {
                    // A task marker alone (before a loose item's paragraph) does not take the item's text.
                    if !h.is_empty() {
                        html = Some(h);
                    }
                } else if !h.is_empty() {
                    blocks.push(json!({"type": "paragraph", "html": h}));
                }
            }
            Some(Event::End(_)) => {
                ev.next();
            }
            Some(_) => blocks.extend(block(ev)),
        }
    }
    json!({"html": html.unwrap_or_default(), "checked": checked, "blocks": blocks})
}

fn table(ev: &mut Events, align: &[Alignment]) -> Value {
    let align: Vec<&str> = align
        .iter()
        .map(|a| match a {
            Alignment::Left => "left",
            Alignment::Center => "center",
            Alignment::Right => "right",
            Alignment::None => "none",
        })
        .collect();
    let mut header = Vec::new();
    let mut rows = Vec::new();
    let mut row = Vec::new();
    while let Some(e) = ev.next() {
        match e {
            Event::Start(Tag::TableHead) | Event::Start(Tag::TableRow) => row = Vec::new(),
            Event::Start(Tag::TableCell) => row.push(inline(ev, Some(TagEnd::TableCell)).0),
            Event::End(TagEnd::TableHead) => header = std::mem::take(&mut row),
            Event::End(TagEnd::TableRow) => rows.push(std::mem::take(&mut row)),
            Event::End(TagEnd::Table) => break,
            _ => {}
        }
    }
    json!({"type": "table", "align": align, "header": header, "rows": rows})
}

// ---- inline ---------------------------------------------------------------------------------------------------

fn is_inline(e: &Event) -> bool {
    match e {
        Event::Text(_)
        | Event::Code(_)
        | Event::InlineMath(_)
        | Event::DisplayMath(_)
        | Event::InlineHtml(_)
        | Event::FootnoteReference(_)
        | Event::SoftBreak
        | Event::HardBreak
        | Event::TaskListMarker(_) => true,
        Event::Start(t) => matches!(
            t,
            Tag::Emphasis
                | Tag::Strong
                | Tag::Strikethrough
                | Tag::Superscript
                | Tag::Subscript
                | Tag::Link { .. }
                | Tag::Image { .. }
        ),
        Event::End(t) => matches!(
            t,
            TagEnd::Emphasis
                | TagEnd::Strong
                | TagEnd::Strikethrough
                | TagEnd::Superscript
                | TagEnd::Subscript
                | TagEnd::Link
                | TagEnd::Image
        ),
        _ => false,
    }
}

/// Inline HTML until `end` (consumed), or, with no `end`, until the next non-inline event (left in place). Returns the
/// trimmed HTML and a task item's checkbox if one was seen.
fn inline(ev: &mut Events, end: Option<TagEnd>) -> (String, Option<bool>) {
    let mut out = String::new();
    // Consecutive text events are joined first so `[`, `3`, `]` (pulldown splits brackets) read as one citation.
    let mut text = String::new();
    let mut checked = None;
    let mut image = 0usize;
    while let Some(e) = ev.peek() {
        if let Event::End(t) = e {
            if Some(*t) == end {
                ev.next();
                break;
            }
        }
        if !is_inline(e) {
            break;
        }
        let e = ev.next().expect("peeked");
        if let Event::Text(t) = e {
            text.push_str(&t);
            continue;
        }
        cite_html(&text, &mut out);
        text.clear();
        let tags = image == 0;
        match e {
            Event::Code(c) | Event::InlineMath(c) | Event::DisplayMath(c) => {
                if tags {
                    out.push_str("<code>");
                    out.push_str(&escape(&c));
                    out.push_str("</code>");
                } else {
                    out.push_str(&escape(&c));
                }
            }
            Event::InlineHtml(h) => out.push_str(&escape(&h)),
            Event::FootnoteReference(f) => out.push_str(&escape(&format!("[^{f}]"))),
            Event::SoftBreak => out.push(' '),
            Event::HardBreak => out.push_str(if tags { "<br>" } else { " " }),
            Event::TaskListMarker(b) => checked = Some(b),
            Event::Start(Tag::Emphasis) if tags => out.push_str("<i>"),
            Event::End(TagEnd::Emphasis) if tags => out.push_str("</i>"),
            Event::Start(Tag::Strong) if tags => out.push_str("<b>"),
            Event::End(TagEnd::Strong) if tags => out.push_str("</b>"),
            Event::Start(Tag::Strikethrough) if tags => out.push_str("<s>"),
            Event::End(TagEnd::Strikethrough) if tags => out.push_str("</s>"),
            Event::Start(Tag::Link { dest_url, .. }) if tags => {
                out.push_str("<a href=\"");
                out.push_str(&escape(&dest_url));
                out.push_str("\">");
            }
            Event::End(TagEnd::Link) if tags => out.push_str("</a>"),
            // An image is its alt text: what's inside is kept, its tags are not.
            Event::Start(Tag::Image { .. }) => image += 1,
            Event::End(TagEnd::Image) => image = image.saturating_sub(1),
            _ => {}
        }
    }
    cite_html(&text, &mut out);
    (out.trim().to_string(), checked)
}

fn superscript_digit(c: char) -> Option<char> {
    Some(match c {
        '⁰' => '0',
        '¹' => '1',
        '²' => '2',
        '³' => '3',
        '⁴' => '4',
        '⁵' => '5',
        '⁶' => '6',
        '⁷' => '7',
        '⁸' => '8',
        '⁹' => '9',
        _ => return None,
    })
}

/// Escapes text and turns citations into `<cite>N</cite>`: a run of superscript digits is one number ("⁶¹¹" = 611,
/// "⁶ ¹¹" = 6 and 11, the space kept), and `[N]` with only digits inside is one too.
fn cite_html(text: &str, out: &mut String) {
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if superscript_digit(c).is_some() {
            let n: String = chars[i..]
                .iter()
                .map_while(|c| superscript_digit(*c))
                .collect();
            i += n.chars().count();
            out.push_str("<cite>");
            out.push_str(&n);
            out.push_str("</cite>");
            continue;
        }
        if c == '[' {
            let digits = chars[i + 1..]
                .iter()
                .take_while(|c| c.is_ascii_digit())
                .count();
            if digits > 0 && chars.get(i + 1 + digits) == Some(&']') {
                out.push_str("<cite>");
                out.extend(&chars[i + 1..i + 1 + digits]);
                out.push_str("</cite>");
                i += digits + 2;
                continue;
            }
        }
        escape_into(c, out);
        i += 1;
    }
}

fn escape_into(c: char, out: &mut String) {
    match c {
        '&' => out.push_str("&amp;"),
        '<' => out.push_str("&lt;"),
        '>' => out.push_str("&gt;"),
        '"' => out.push_str("&quot;"),
        c => out.push(c),
    }
}

fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        escape_into(c, &mut out);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b(md: &str) -> Vec<Value> {
        match markdown_to_blocks(md) {
            Value::Array(v) => v,
            other => panic!("not an array: {other}"),
        }
    }

    fn one(md: &str) -> Value {
        let v = b(md);
        assert_eq!(v.len(), 1, "{md:?} → {v:?}");
        v.into_iter().next().unwrap()
    }

    #[test]
    fn headings_paragraphs_and_dividers() {
        assert_eq!(
            Value::Array(b("# One\n\n### Three\n\nBody text.\n\n---\n\n###### Six")),
            json!([
                {"type": "heading", "level": 1, "html": "One"},
                {"type": "heading", "level": 3, "html": "Three"},
                {"type": "paragraph", "html": "Body text."},
                {"type": "divider"},
                {"type": "heading", "level": 6, "html": "Six"},
            ])
        );
        assert_eq!(b(""), Vec::<Value>::new());
    }

    #[test]
    fn inline_marks_links_and_code() {
        assert_eq!(
            one("**bold** *it* ~~gone~~ `a<b>` [site](https://x.y/?a=1&b=\"2\") ![a cat](c.png)")
                ["html"],
            "<b>bold</b> <i>it</i> <s>gone</s> <code>a&lt;b&gt;</code> \
             <a href=\"https://x.y/?a=1&amp;b=&quot;2&quot;\">site</a> a cat"
        );
        assert_eq!(
            one("[**strong** link](x)")["html"],
            "<a href=\"x\"><b>strong</b> link</a>"
        );
        assert_eq!(
            one("a & b < c > d \"q\"")["html"],
            "a &amp; b &lt; c &gt; d &quot;q&quot;"
        );
    }

    #[test]
    fn soft_breaks_are_spaces_and_hard_breaks_are_br() {
        assert_eq!(one("one\ntwo")["html"], "one two");
        assert_eq!(one("one  \ntwo\\\nthree")["html"], "one<br>two<br>three");
    }

    #[test]
    fn lists_nest_and_keep_their_start() {
        let l = one("- a\n  - a1\n  - a2\n- b");
        assert_eq!(
            l,
            json!({"type": "list", "ordered": false, "start": 1, "items": [
                {"html": "a", "checked": null, "blocks": [
                    {"type": "list", "ordered": false, "start": 1, "items": [
                        {"html": "a1", "checked": null, "blocks": []},
                        {"html": "a2", "checked": null, "blocks": []}]}]},
                {"html": "b", "checked": null, "blocks": []}]})
        );
        let o = one("3. three\n4. four");
        assert_eq!(o["ordered"], true);
        assert_eq!(o["start"], 3);
        assert_eq!(o["items"][1]["html"], "four");
    }

    #[test]
    fn loose_and_tight_lists_have_the_same_shape() {
        let tight = one("- a\n- b");
        let loose = one("- a\n\n- b");
        assert_eq!(tight, loose);
        let more = one("- first para\n\n  second para\n- b");
        assert_eq!(more["items"][0]["html"], "first para");
        assert_eq!(
            more["items"][0]["blocks"],
            json!([{"type": "paragraph", "html": "second para"}])
        );
    }

    #[test]
    fn task_items_carry_checked() {
        let l = one("- [ ] open\n- [x] done\n- plain");
        assert_eq!(l["items"][0]["checked"], false);
        assert_eq!(l["items"][0]["html"], "open");
        assert_eq!(l["items"][1]["checked"], true);
        assert_eq!(l["items"][1]["html"], "done");
        assert!(l["items"][2]["checked"].is_null());
        let loose = one("- [x] done\n\n- [ ] open");
        assert_eq!(loose["items"][0]["checked"], true);
        assert_eq!(loose["items"][0]["html"], "done");
        assert_eq!(loose["items"][1]["checked"], false);
    }

    #[test]
    fn quotes_hold_blocks_and_lists() {
        assert_eq!(
            one("> said **this**\n>\n> - x\n> - y"),
            json!({"type": "quote", "blocks": [
                {"type": "paragraph", "html": "said <b>this</b>"},
                {"type": "list", "ordered": false, "start": 1, "items": [
                    {"html": "x", "checked": null, "blocks": []},
                    {"html": "y", "checked": null, "blocks": []}]}]})
        );
        let nested = one("> outer\n>\n> > inner");
        assert_eq!(nested["blocks"][1]["type"], "quote");
        assert_eq!(nested["blocks"][1]["blocks"][0]["html"], "inner");
    }

    #[test]
    fn code_fences_keep_raw_text_and_lang() {
        assert_eq!(
            one("```rust title=x\nlet a = b < c && \"d\";\n```"),
            json!({"type": "code", "lang": "rust", "text": "let a = b < c && \"d\";"})
        );
        assert_eq!(
            one("~~~\n<!-- kept -->\n[[not a link]] ¹ [3]\n~~~"),
            json!({"type": "code", "lang": "", "text": "<!-- kept -->\n[[not a link]] ¹ [3]"})
        );
        assert_eq!(one("    indented\n")["lang"], "");
        assert_eq!(
            one("Use `[[x]] <!-- y --> ¹ [2]` here")["html"],
            "Use <code>[[x]] &lt;!-- y --&gt; ¹ [2]</code> here"
        );
    }

    #[test]
    fn tables_keep_alignment_and_inline_cells() {
        assert_eq!(
            one("| Name | Qty | Note | x |\n|:-----|:---:|-----:|---|\n| **a** | 1 | [l](u) | |\n| b | 2 | c | d |"),
            json!({"type": "table", "align": ["left", "center", "right", "none"],
                   "header": ["Name", "Qty", "Note", "x"],
                   "rows": [["<b>a</b>", "1", "<a href=\"u\">l</a>", ""], ["b", "2", "c", "d"]]})
        );
    }

    #[test]
    fn wiki_links_become_links() {
        assert_eq!(
            one("See [[Projects/Katniss/Plan.md]] and [[people/ada|Ada L.]] or [[a_b]].")["html"],
            "See <a href=\"obsidian-wiki:Projects/Katniss/Plan.md\">Plan</a> and \
             <a href=\"obsidian-wiki:people/ada\">Ada L.</a> or <a href=\"obsidian-wiki:a_b\">a_b</a>."
        );
        assert_eq!(
            one("[[My Note]]")["html"],
            "<a href=\"obsidian-wiki:My Note\">My Note</a>"
        );
        let t = one("| who |\n|---|\n| [[people/ada\\|Ada]] |");
        assert_eq!(
            t["rows"][0][0],
            "<a href=\"obsidian-wiki:people/ada\">Ada</a>"
        );
    }

    #[test]
    fn citations_from_superscripts_and_brackets() {
        assert_eq!(one("Added¹.")["html"], "Added<cite>1</cite>.");
        assert_eq!(
            one("Two⁶ ¹¹ and one⁶¹¹")["html"],
            "Two<cite>6</cite> <cite>11</cite> and one<cite>611</cite>"
        );
        assert_eq!(
            one("See [3] and [12][4], not [link](x) or [a3] or [3](y)")["html"],
            "See <cite>3</cite> and <cite>12</cite><cite>4</cite>, not <a href=\"x\">link</a> or [a3] or \
             <a href=\"y\">3</a>"
        );
    }

    #[test]
    fn front_matter_and_comments_are_dropped() {
        let md = "---\ntitle: x\ntags: [a]\n---\n<!-- katniss:begin summary -->\n## Summary\n\nText <!-- inline --> here\n<!--\nmulti\nline\n-->\nafter\n<!-- katniss:end summary -->\n";
        assert_eq!(
            Value::Array(b(md)),
            json!([
                {"type": "heading", "level": 2, "html": "Summary"},
                {"type": "paragraph", "html": "Text  here after"},
            ])
        );
        // An unclosed front matter is not front matter.
        assert_eq!(b("---\nno close")[0]["type"], "divider");
    }

    #[test]
    fn raw_html_is_escaped() {
        assert_eq!(
            Value::Array(b(
                "<div class=\"x\">\nhi\n</div>\n\nInline <span>x</span> <script>y</script>"
            )),
            json!([
                {"type": "paragraph", "html": "&lt;div class=&quot;x&quot;&gt; hi &lt;/div&gt;"},
                {"type": "paragraph",
                 "html": "Inline &lt;span&gt;x&lt;/span&gt; &lt;script&gt;y&lt;/script&gt;"},
            ])
        );
    }

    #[test]
    fn a_meeting_note_with_a_region_marker() {
        let md = "<!-- katniss:region meeting-summary -->\n## Summary\n\n- Agreed to ship **v2** on Friday\n- [[people/ravi|Remy]] owns the rollout\n  - staging first\n\n## Action items\n\n- [ ] Remy: write the runbook\n<!-- /katniss:region -->\n";
        assert_eq!(
            markdown_to_blocks(md),
            json!([
                {"type": "heading", "level": 2, "html": "Summary"},
                {"type": "list", "ordered": false, "start": 1, "items": [
                    {"html": "Agreed to ship <b>v2</b> on Friday", "checked": null, "blocks": []},
                    {"html": "<a href=\"obsidian-wiki:people/ravi\">Remy</a> owns the rollout", "checked": null,
                     "blocks": [{"type": "list", "ordered": false, "start": 1, "items": [
                        {"html": "staging first", "checked": null, "blocks": []}]}]}]},
                {"type": "heading", "level": 2, "html": "Action items"},
                {"type": "list", "ordered": false, "start": 1, "items": [
                    {"html": "Remy: write the runbook", "checked": false, "blocks": []}]},
            ])
        );
    }

    #[test]
    fn an_ask_answer_with_superscript_citations() {
        let md = "**25 Aug 2026** Paygate was added …¹.\n\n- **12 Oct** Removed …² ⁸.";
        assert_eq!(
            markdown_to_blocks(md),
            json!([
                {"type": "paragraph", "html": "<b>25 Aug 2026</b> Paygate was added …<cite>1</cite>."},
                {"type": "list", "ordered": false, "start": 1, "items": [
                    {"html": "<b>12 Oct</b> Removed …<cite>2</cite> <cite>8</cite>.", "checked": null,
                     "blocks": []}]},
            ])
        );
    }

    #[test]
    fn a_partial_stream_still_parses() {
        // Mid-stream text: an unclosed fence and a half-typed list are still blocks.
        let v = b("Intro\n\n- one\n- tw");
        assert_eq!(v[1]["items"][1]["html"], "tw");
        let v = b("```py\nprint(");
        assert_eq!(
            v[0],
            json!({"type": "code", "lang": "py", "text": "print("})
        );
        let v = b("Half **bold");
        assert_eq!(v[0]["html"], "Half **bold");
    }
}
