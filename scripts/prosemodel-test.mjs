// Unit tests for ui/qml/Katniss/ProseModel.js under node:  node scripts/prosemodel-test.mjs
// The fallback Markdown → blocks parser must produce the block JSON of the 17.C/D/E contract §1 (what katniss-paneld
// sends as preview.blocks), and the inline HTML may only carry <b> <i> <s> <code> <a href> <cite> <br>.
import { readFileSync } from "node:fs";
import vm from "node:vm";
import assert from "node:assert/strict";

const src = readFileSync(new URL("../ui/qml/Katniss/ProseModel.js", import.meta.url), "utf8")
  .replace(/^\.pragma library\s*$/m, "");
const M = {};
vm.runInNewContext(src + "\nthis.M = { parse, inline, rich, richCode, plain, blocksOf, escapeHtml, linksOf, blocksText, linkSpans, selectedPlain, joinSelection };", M);
const P = M.M;
const plain = (v) => JSON.parse(JSON.stringify(v));
const parse = (s) => plain(P.parse(s));
let n = 0;
const test = (name, f) => {
  try {
    f();
  } catch (e) {
    console.error("FAIL " + name);
    throw e;
  }
  n++;
};

test("headings, paragraphs, soft and hard breaks", () => {
  assert.deepEqual(parse("# Title\n\nOne\ntwo  \nthree\\\nfour\n\n### Small ###"), [
    { type: "heading", level: 1, html: "Title" },
    { type: "paragraph", html: "One two<br>three<br>four" },
    { type: "heading", level: 3, html: "Small" },
  ]);
  assert.deepEqual(parse("Setext\n===\n\nTwo\n---"), [
    { type: "heading", level: 1, html: "Setext" },
    { type: "heading", level: 2, html: "Two" },
  ]);
});

test("escaping: only the allowed tags survive", () => {
  assert.equal(P.inline('a < b & "c" <span>x</span>'), "a &lt; b &amp; &quot;c&quot; &lt;span&gt;x&lt;/span&gt;");
  assert.deepEqual(parse("<div>raw</div>"), [{ type: "paragraph", html: "&lt;div&gt;raw&lt;/div&gt;" }]);
  assert.equal(P.inline("\\*not em\\*"), "*not em*");
});

test("emphasis follows the delimiter rules", () => {
  assert.equal(P.inline("**bold** and *it* and _it_ and ~~gone~~"), "<b>bold</b> and <i>it</i> and <i>it</i> and <s>gone</s>");
  assert.equal(P.inline("***both***"), "<i><b>both</b></i>");
  assert.equal(P.inline("snake_case_name and 2*3*4"), "snake_case_name and 2<i>3</i>4");
  assert.equal(P.inline("**[03:12] Jazer:** hi"), "<b>[03:12] Jazer:</b> hi");
  assert.equal(P.inline("a ** b"), "a ** b");
  assert.equal(P.inline("**unclosed"), "**unclosed");
  assert.equal(P.inline("*a **b** c*"), "<i>a <b>b</b> c</i>");
});

test("code spans keep their text and are escaped", () => {
  assert.equal(P.inline("run `orbit_ingest <x>` now"), "run <code>orbit_ingest &lt;x&gt;</code> now");
  assert.equal(P.inline("`` a ` b ``"), "<code>a ` b</code>");
  assert.equal(P.inline("`*not em*`"), "<code>*not em*</code>");
  assert.equal(P.inline("a ` lone"), "a ` lone");
});

test("links, autolinks, images, wiki links", () => {
  assert.equal(P.inline("[AD-2335](https://x.atlassian.net/browse/AD-2335?a=1&b=2)"), '<a href="https://x.atlassian.net/browse/AD-2335?a=1&amp;b=2">AD-2335</a>');
  assert.equal(P.inline("[**bold** link](http://a.b \"title\")"), '<a href="http://a.b"><b>bold</b> link</a>');
  assert.equal(P.inline("<https://example.com>"), '<a href="https://example.com">https://example.com</a>');
  assert.equal(P.inline("![a chart](c.png)"), "a chart");
  assert.equal(P.inline("[[Meetings/2026-11-25 Weekly sync.md]]"), '<a href="obsidian-wiki:Meetings/2026-11-25 Weekly sync.md">2026-11-25 Weekly sync</a>');
  assert.equal(P.inline("[[Projects/ledger|Ledger]]"), '<a href="obsidian-wiki:Projects/ledger">Ledger</a>');
  assert.equal(P.inline("[not a link] stays"), "[not a link] stays");
});

test("citations: brackets and superscripts", () => {
  assert.equal(P.inline("as decided [3] and [12]."), "as decided <cite>3</cite> and <cite>12</cite>.");
  assert.equal(P.inline("both [1][2]"), "both <cite>1</cite><cite>2</cite>");
  assert.equal(P.inline("[3](http://x)"), '<a href="http://x">3</a>');
  assert.equal(P.inline("held⁶ ¹¹ today"), "held<cite>6</cite><cite>11</cite> today");
  assert.equal(P.inline("held⁶,¹¹."), "held<cite>6</cite><cite>11</cite>.");
  assert.equal(P.inline("held⁶¹¹"), "held<cite>611</cite>");
  assert.equal(P.inline("x² + y"), "x<cite>2</cite> + y");
});

test("front matter and HTML comments (Katniss region markers) are dropped", () => {
  const md = "---\ntitle: x\ntags: [a]\n---\n<!-- katniss:begin summary -->\nHello\n<!-- katniss:end summary -->\n\nBye <!-- note -->there";
  assert.deepEqual(parse(md), [{ type: "paragraph", html: "Hello" }, { type: "paragraph", html: "Bye there" }]);
  assert.deepEqual(parse("Text\n<!-- unterminated mid-stream"), [{ type: "paragraph", html: "Text" }]);
});

test("bullet lists, tight and loose alike, with nesting", () => {
  const md = "- one\n- two\n  - nested **a**\n  - nested b\n- three\n\n  more of three\n\nAfter";
  assert.deepEqual(parse(md), [
    { type: "list", ordered: false, start: 1, items: [
      { html: "one", checked: null, blocks: [] },
      { html: "two", checked: null, blocks: [{ type: "list", ordered: false, start: 1, items: [
        { html: "nested <b>a</b>", checked: null, blocks: [] },
        { html: "nested b", checked: null, blocks: [] }] }] },
      { html: "three", checked: null, blocks: [{ type: "paragraph", html: "more of three" }] }] },
    { type: "paragraph", html: "After" },
  ]);
});

test("ordered lists keep their start; a different marker starts a new list", () => {
  assert.deepEqual(parse("3. c\n4. d\n\n- x\n* y"), [
    { type: "list", ordered: true, start: 3, items: [{ html: "c", checked: null, blocks: [] }, { html: "d", checked: null, blocks: [] }] },
    { type: "list", ordered: false, start: 1, items: [{ html: "x", checked: null, blocks: [] }] },
    { type: "list", ordered: false, start: 1, items: [{ html: "y", checked: null, blocks: [] }] },
  ]);
});

test("task lists", () => {
  assert.deepEqual(parse("- [ ] Send mapping\n- [x] Book venue\n- [X] Done too"), [
    { type: "list", ordered: false, start: 1, items: [
      { html: "Send mapping", checked: false, blocks: [] },
      { html: "Book venue", checked: true, blocks: [] },
      { html: "Done too", checked: true, blocks: [] }] },
  ]);
});

test("a list item continues lazily and a paragraph is not split by an ordered 2.", () => {
  assert.deepEqual(parse("- first line\nsecond line\n- next"), [
    { type: "list", ordered: false, start: 1, items: [{ html: "first line second line", checked: null, blocks: [] }, { html: "next", checked: null, blocks: [] }] },
  ]);
  assert.deepEqual(parse("Weighed 2026\n2. not a list"), [{ type: "paragraph", html: "Weighed 2026 2. not a list" }]);
});

test("fenced code keeps raw text and language; unclosed fence runs to the end", () => {
  assert.deepEqual(parse("```rust\nfn main() {\n    println!(\"<hi>\");\n}\n```\nafter"), [
    { type: "code", lang: "rust", text: 'fn main() {\n    println!("<hi>");\n}\n' },
    { type: "paragraph", html: "after" },
  ]);
  assert.deepEqual(parse("~~~\nplain\n"), [{ type: "code", lang: "", text: "plain\n" }]);
  assert.deepEqual(parse("Text\n\n    indented code\n    more"), [{ type: "paragraph", html: "Text" }, { type: "code", lang: "", text: "indented code\nmore\n" }]);
});

test("quotes nest blocks and continue lazily", () => {
  assert.deepEqual(parse("> \"We can't credit anyone\n> until the works are registered.\"\n> - a\n\nafter"), [
    { type: "quote", blocks: [
      { type: "paragraph", html: "&quot;We can't credit anyone until the works are registered.&quot;" },
      { type: "list", ordered: false, start: 1, items: [{ html: "a", checked: null, blocks: [] }] }] },
    { type: "paragraph", html: "after" },
  ]);
  assert.deepEqual(parse("> one\nlazy"), [{ type: "quote", blocks: [{ type: "paragraph", html: "one lazy" }] }]);
});

test("GFM tables: alignment, inline cells, padded rows, escaped pipes", () => {
  const md = "| Song | Plays | Share |\n|:-----|------:|:----:|\n| **Tum Hi Ho** | 1,204 | `a\\|b` |\n| Kesariya | 98 |\n\nAfter";
  assert.deepEqual(parse(md), [
    { type: "table", align: ["left", "right", "center"], header: ["Song", "Plays", "Share"],
      rows: [["<b>Tum Hi Ho</b>", "1,204", "<code>a|b</code>"], ["Kesariya", "98", ""]] },
    { type: "paragraph", html: "After" },
  ]);
  // A pipe line without a delimiter row is a paragraph.
  assert.deepEqual(parse("a | b\nc | d"), [{ type: "paragraph", html: "a | b c | d" }]);
});

test("dividers, and --- under text is a heading", () => {
  assert.deepEqual(parse("a\n\n---\n\n***\nb"), [{ type: "paragraph", html: "a" }, { type: "divider" }, { type: "divider" }, { type: "paragraph", html: "b" }]);
});

test("a meeting note: summary bullets, decisions, transcript lines", () => {
  const md = "## Summary\n\n- Orbit royalty reports have started arriving.\n- Jazer asked for a royalty system scoped in three steps.\n\n## Transcript\n\n[03:12] **Jazer:** We can't credit anyone yet.\n[03:20] **You:** Then we hold the statements.";
  const b = parse(md);
  assert.equal(b.length, 4);
  assert.equal(b[3].type, "paragraph");
  assert.equal(b[3].html, "[03:12] <b>Jazer:</b> We can't credit anyone yet. [03:20] <b>You:</b> Then we hold the statements.");
});

test("streaming prefixes never throw and keep structure", () => {
  const full = "## Answer\n\nThe webhook was down [1] for **two hours**.\n\n- step one\n- step `two`\n\n```sh\ncurl -s x\n```\n\n| a | b |\n|---|---|\n| 1 | 2 |\n";
  for (let i = 0; i <= full.length; i++) P.parse(full.slice(0, i));
  assert.deepEqual(parse("- step one\n- st").map((x) => x.type), ["list"]);
});

test("blocksOf prefers katniss-paneld's blocks", () => {
  const given = [{ type: "paragraph", html: "from katniss-paneld" }];
  assert.equal(P.blocksOf(given, "# other"), given);
  assert.deepEqual(plain(P.blocksOf(undefined, "hi")), [{ type: "paragraph", html: "hi" }]);
  assert.deepEqual(plain(P.blocksOf(null, "")), []);
});

test("rich text: token colours on links, code and citations, no default blue", () => {
  const st = { accentText: "#aabbcc", accentSoft: "#33aabbcc", codeBg: "#222222", mono: "JetBrains Mono", codeSize: 12, citeSize: 10, lineHeight: 20 };
  const r = P.rich('<b>x</b> <code>y</code> <a href="http://a">l</a> <cite>2</cite>', st);
  assert.match(r, /^<div style="line-height:20px">/);
  assert.match(r, /font-weight:600/);
  assert.match(r, /font-family:'JetBrains Mono'; font-size:12px; background-color:#222222/);
  assert.match(r, /<a href="http:\/\/a" style="color:#aabbcc; text-decoration:none">l<\/a>/);
  assert.match(r, /<a href="cite:2" style="color:#aabbcc; text-decoration:none"><span style="background-color:#33aabbcc; font-size:10px; font-weight:600">&nbsp;2&nbsp;<\/span><\/a>/);
  assert.doesNotMatch(P.rich("x", st), /▍/);
  assert.match(P.rich("x", Object.assign({ caret: true, caretOn: true }, st)), /color:#aabbcc">▍/);
  assert.match(P.rich("x", Object.assign({ caret: true, caretOn: false }, st)), /color:transparent">▍/);
});

test("rich code: one fixed-height line per source line, escaped, whitespace kept", () => {
  assert.equal(P.richCode("a <b>\n\n  c\n", { lineHeight: 18 }),
    '<p style="margin:0; white-space:pre; line-height:18px">a &lt;b&gt;</p><p style="margin:0; white-space:pre; line-height:18px">&nbsp;</p><p style="margin:0; white-space:pre; line-height:18px">  c</p>');
});

test("plain text for copying", () => {
  assert.equal(P.plain('<b>a</b> &amp; <code>&lt;x&gt;</code> <cite>3</cite><br>next'), "a & <x> [3]\nnext");
});

test("17.G: links and citations in reading order, for Tab in the reading zone", () => {
  assert.deepEqual(plain(P.linksOf('See <a href="https://x.y/?a=1&amp;b=2">the <b>PR</b></a> and <cite>4</cite>, then <a href="obsidian-wiki:notes/a.md">a</a>')), [
    { href: "https://x.y/?a=1&b=2", label: "the PR" },
    { href: "cite:4", label: "4" },
    { href: "obsidian-wiki:notes/a.md", label: "a" },
  ]);
  assert.deepEqual(plain(P.linksOf("no links")), []);
});

test("17.G: the whole detail as plain text (Ctrl A, Ctrl C)", () => {
  const blocks = [
    { type: "turn", question: "Which providers?" },
    { type: "paragraph", html: "You use <b>Stripe</b> <cite>1</cite>." },
    { type: "list", ordered: false, start: 1, items: [{ html: "Ship", checked: true, blocks: [] }, { html: "Nest", checked: null, blocks: [{ type: "list", ordered: true, start: 1, items: [{ html: "a", checked: null, blocks: [] }] }] }] },
    { type: "code", lang: "rs", text: "fn x() {}\n" },
    { type: "table", align: ["none", "none"], header: ["A", "B"], rows: [["1", "2"]] },
    { type: "sources", items: [{ n: 1, title: "Paygate", meta: "PR · 25 Aug" }] },
    { type: "transcript", segments: [{ t: "03:12", speaker: "Jazer", html: "The <b>royalty</b> reports" }] },
    { type: "diff", rows: [{ label: "Status", old: "In Progress", new: "Done" }, { label: "Due", new: "Fri" }] },
    { type: "mail", from: "Mara", to: ["Ronan"], cc: [], subject: "Invoice", date: "Tue", blocks: [{ type: "paragraph", html: "Hi" }] },
    { type: "callout", tone: "info", title: "Note", html: "Careful" },
    { type: "properties", items: [{ label: "Due", value: "Fri", note: "2 days" }] },
  ];
  assert.equal(P.blocksText(blocks), [
    "Which providers?", "You use Stripe [1].", "- [x] Ship\n- Nest\n  1. a", "```rs\nfn x() {}\n```", "| A | B |\n| --- | --- |\n| 1 | 2 |",
    "[1] Paygate · PR · 25 Aug", "03:12 Jazer: The royalty reports", "Status: In Progress → Done\nDue: Fri",
    "From: Mara\nTo: Ronan\nSubject: Invoice\nDate: Tue\n\nHi", "Note: Careful", "Due: Fri (2 days)",
  ].join("\n\n"));
});

test("17.G: link spans count characters as Qt draws them", () => {
  const h = 'You use <b>Stripe</b>  &amp; <a href="https://x.y">the PR</a><cite>12</cite><br>next <a href="b">b</a>';
  // "You use Stripe & the PR" = 23 chars, then the chip "\u00a012\u00a0" (4), the break (1), "next " (5), "b".
  assert.deepEqual(plain(P.linkSpans(h)), [
    { href: "https://x.y", start: 17, end: 23 },
    { href: "cite:12", start: 23, end: 27 },
    { href: "b", start: 33, end: 34 },
  ]);
  const shown = "You use Stripe & the PR\u00a012\u00a0\u2029next b";
  for (const s of P.linkSpans(h)) assert.ok(s.end <= shown.length);
});

test("17.Q: a selection across blocks joins as plain text", () => {
  // A heading, two list items (the first one's marker kept: its start is selected), a table's two cells of one row
  // and part of the next, a code block verbatim (an empty line drawn as a no-break space), a transcript line.
  const got = P.joinSelection([
    { text: "Summary", code: false, prefix: "", block: 0, row: -1 },
    { text: "Orbit reports\u00a04\u00a0 arrive", code: false, prefix: "- ", block: 1, row: -1 },
    { text: "Jazer asked", code: false, prefix: "", block: 1, row: -1 },
    { text: "When", code: false, prefix: "", block: 2, row: 0 },
    { text: "What", code: false, prefix: "", block: 2, row: 0 },
    { text: "18:40", code: false, prefix: "", block: 2, row: 1 },
    { text: "fn main() {\u2029\u00a0\u2029    x\u00a0y\u2029}", code: true, prefix: "", block: 3, row: -1 },
    { text: "The reports", code: false, prefix: "03:12 Jazer: ", block: 4, row: -1 },
  ]);
  assert.equal(got, "Summary\n\n- Orbit reports[4] arrive\nJazer asked\n\nWhen\tWhat\n18:40\n\nfn main() {\n\n    x\u00a0y\n}\n\n03:12 Jazer: The reports");
  assert.equal(P.joinSelection([]), "");
  assert.equal(P.selectedPlain("a\u2028b\u00a0c"), "a\nb c");
});

test("17.Q: timeline, metrics and image blocks copy as text", () => {
  assert.equal(P.blocksText([
    { type: "timeline", items: [{ time: "09:12", html: "Session on <b>subscription</b>", meta: "42 min" }, { time: "10:00", html: "Standup" }], more: 3 },
    { type: "metrics", items: [{ label: "CPU", value: "12 %", hint: "8 cores" }, { label: "Calls", value: "41" }] },
    { type: "image", path: "/x.png", alt: "The picker" },
    { type: "image", path: "", alt: "" },
  ]), "09:12  Session on subscription · 42 min\n10:00  Standup\n3 more\n\nCPU: 12 % (8 cores)\nCalls: 41\n\n[The picker]");
});

console.log(`prosemodel: ${n} tests passed`);
