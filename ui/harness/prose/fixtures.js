.pragma library

// Realistic content for the Prose harness (Phase 17.D): what Katniss's meeting notes, Ask answers and a code-heavy
// note look like, as Markdown (parsed by ProseModel, the fallback) and as katniss-paneld-style blocks.

var meeting = "---\ndate: 2026-11-25\ntags: [meeting]\n---\n<!-- katniss:begin summary -->\n" +
  "## Summary\n\n" +
  "- Orbit royalty reports have started arriving, but the account holders for those songs don't exist in Madworks yet.\n" +
  "- Jazer asked for a royalty system scoped in three steps: create accounts, register works, then design the royalty flow.\n" +
  "- The Metrix webhook was down for about two hours yesterday evening.\n\n" +
  "## Decisions\n\n" +
  "Ingest the reports now and hold the statements until the accounts exist. See [AD-2335](https://example.atlassian.net/browse/AD-2335) and the `orbit_ingest` job.\n\n" +
  "> \"We can't credit anyone until the works are registered.\"\n\n" +
  "## Action items\n\n" +
  "- [ ] Send the revised mapping to Ronan\n- [x] Book the offsite venue\n- [ ] Draft the royalty flow for [[Projects/acme-platform|Acme]]\n" +
  "<!-- katniss:end summary -->\n\n" +
  "### Transcript\n\n" +
  "[03:12] **Jazer:** We can't credit anyone until the works are registered.\n\n" +
  "[03:20] **You:** Then we ingest now and hold the statements until the accounts exist.\n\n" +
  "[04:02] **Jazer:** Fine, but the webhook has to stay up this time.\n"

var answer = "The Metrix webhook went down at 18:40 on Tuesday and came back at 20:45 [1]. Jazer traced it to an expired signing secret⁶ ¹¹ and rotated it the same night [2].\n\n" +
  "**What changed afterwards**\n\n" +
  "1. The secret now lives in Vault with a *90-day* rotation [3].\n" +
  "2. `webhook-watch` pages on two missed deliveries instead of five.\n" +
  "3. A replay job back-fills anything missed:\n\n" +
  "```sh\nkatniss replay --source metrix --since \"2026-11-24 18:40\" --dry-run\n```\n\n" +
  "| When | What | Who |\n|:--|:--|--:|\n| 18:40 | Deliveries start failing | Metrix |\n| 19:55 | Expired secret found [2] | Jazer |\n| 20:45 | Secret rotated, deliveries resume | Jazer |\n"

var code = "# Release checklist\n\nRun the gates before tagging. Nested steps:\n\n" +
  "1. Build\n   - `cargo build --release`\n   - strip the binary\n2. Test\n   1. unit\n   2. harness\n\n" +
  "```rust\n// The FTS tokenizer string is a fidelity invariant: never change it to pass a test.\npub const TOKENIZER: &str = \"unicode61 remove_diacritics 2 tokenchars '-_'\";\nfn main() { println!(\"{}\", TOKENIZER.len()); }\n```\n\n" +
  "| Gate | Command | Budget | Owner | Status | Notes |\n|---|---|---|---|---|---|\n" +
  "| Parity | `scripts/parity.sh` | cosine ≥ 0.999 | Katniss | ~~red~~ green | after the llama.cpp bump |\n" +
  "| Evals | `cargo test -p evals` | MRR ≥ 0.82 | Katniss | green | |\n\n---\n\nLast run: Wed 25 Nov."

// What katniss-paneld sends (contract §1): a quote with a nested list, a heading level 4, inline marks.
var blocks = [
  { "type": "heading", "level": 2, "html": "From katniss-paneld" },
  { "type": "paragraph", "html": "These blocks came <b>pre-parsed</b>, with <i>emphasis</i>, <s>struck</s> text, a <a href=\"https://example.com\">link</a> and a cite <cite>4</cite>.<br>A hard break." },
  { "type": "quote", "blocks": [{ "type": "paragraph", "html": "Quoted paragraph." }, { "type": "list", "ordered": false, "start": 1, "items": [{ "html": "quoted item", "checked": null, "blocks": [] }] }] },
  { "type": "heading", "level": 4, "html": "A small heading" },
  { "type": "list", "ordered": true, "start": 9, "items": [{ "html": "nine", "checked": null, "blocks": [] }, { "html": "ten", "checked": null, "blocks": [] }] },
  { "type": "divider" }
]

var stream = "## Answer\n\nThe webhook was down for **two hours** [1], from 18:40.\n\n- Secret expired\n- Rotated at 20:45 by Jazer"

// Phase 17.Q (`ext-ui-4`): what katniss-paneld hands on for a Daybook-like detail: a metrics row, the day's timeline (an icon
// that is not Lucide's draws a dot), a transcript with two query hits, an image from the repo (`repo` is its absolute
// path) and one that cannot be read (the error state with its alt text).
function q(repo) {
  return [
    { "type": "metrics", "items": [
      { "label": "Claude subscription", "value": "62 %", "tone": "warning", "hint": "resets Fri 09:00", "sparkline": [12, 18, 22, 31, 30, 44, 51, 58, 62] },
      { "label": "Calls today", "value": "41", "sparkline": [2, 5, 3, 8, 6, 9, 4, 7] },
      { "label": "Failures today", "value": "0", "tone": "success", "hint": "last one Tue" }] },
    { "type": "heading", "level": 2, "html": "Wed 25 Nov" },
    { "type": "timeline", "items": [
      { "time": "09:12", "html": "Session on <b>subscription</b> in <code>acme</code>", "meta": "Claude Code · 42 min", "icon": "terminal" },
      { "time": "10:00", "html": "Standup with Jazer and Ronan", "meta": "18 min", "icon": "mic", "tone": "info" },
      { "time": "11:47", "html": "Commit <code>a9fef50</code> panel-ext: e2e for protocol v5", "icon": "git-commit-horizontal" },
      { "time": "14:05", "html": "PR <a href=\"https://example.com/pr/1479\">#1479</a> merged: Paygate provider", "meta": "acme-platform", "icon": "git-pull-request", "tone": "success" },
      { "time": "16:30", "html": "Orbit royalty ingestion scope and webhook outage, a long title that wraps onto a second line in the card", "meta": "1 h 8 min", "icon": "no-such-icon" },
      { "time": "18:40", "html": "Webhook alert fired", "tone": "danger" }], "more": 37 },
    { "type": "transcript", "segments": [
      { "t": "03:12", "speaker": "Jazer", "speaker_index": 1, "html": "The <b>royalty</b> reports are coming in from Orbit already.", "hit": true },
      { "t": "03:19", "speaker": "Jazer", "speaker_index": 1, "html": "But none of the writers have Madworks accounts yet.", "hit": false },
      { "t": "03:26", "speaker": "Alex", "speaker_index": 2, "html": "So we hold the statements until the <b>royalty</b> accounts exist.", "hit": true }] },
    { "type": "image", "path": repo + "/reference/screen.png", "alt": "The search window, 1440 × 900", "max_height": 220 },
    { "type": "image", "path": repo + "/reference/photo.jpg", "alt": "", "max_height": 120 },
    { "type": "image", "path": "", "alt": "the whiteboard photo" }
  ]
}
