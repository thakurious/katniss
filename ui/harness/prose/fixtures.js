.pragma library

// Realistic content for the Prose harness (Phase 17.D): what Almanac's meeting notes, Ask answers and a code-heavy
// note look like, as Markdown (parsed by ProseModel, the fallback) and as troweld-style blocks.

var meeting = "---\ndate: 2026-11-25\ntags: [meeting]\n---\n<!-- almanac:begin summary -->\n" +
  "## Summary\n\n" +
  "- Orbit royalty reports have started arriving, but the account holders for those songs don't exist in Madworks yet.\n" +
  "- Jazer asked for a royalty system scoped in three steps: create accounts, register works, then design the royalty flow.\n" +
  "- The Metrix webhook was down for about two hours yesterday evening.\n\n" +
  "## Decisions\n\n" +
  "Ingest the reports now and hold the statements until the accounts exist. See [AD-2335](https://example.atlassian.net/browse/AD-2335) and the `orbit_ingest` job.\n\n" +
  "> \"We can't credit anyone until the works are registered.\"\n\n" +
  "## Action items\n\n" +
  "- [ ] Send the revised mapping to Ronan\n- [x] Book the offsite venue\n- [ ] Draft the royalty flow for [[Projects/acme-platform|Acme]]\n" +
  "<!-- almanac:end summary -->\n\n" +
  "### Transcript\n\n" +
  "[03:12] **Jazer:** We can't credit anyone until the works are registered.\n\n" +
  "[03:20] **You:** Then we ingest now and hold the statements until the accounts exist.\n\n" +
  "[04:02] **Jazer:** Fine, but the webhook has to stay up this time.\n"

var answer = "The Metrix webhook went down at 18:40 on Tuesday and came back at 20:45 [1]. Jazer traced it to an expired signing secret⁶ ¹¹ and rotated it the same night [2].\n\n" +
  "**What changed afterwards**\n\n" +
  "1. The secret now lives in Vault with a *90-day* rotation [3].\n" +
  "2. `webhook-watch` pages on two missed deliveries instead of five.\n" +
  "3. A replay job back-fills anything missed:\n\n" +
  "```sh\nalmanac replay --source metrix --since \"2026-11-24 18:40\" --dry-run\n```\n\n" +
  "| When | What | Who |\n|:--|:--|--:|\n| 18:40 | Deliveries start failing | Metrix |\n| 19:55 | Expired secret found [2] | Jazer |\n| 20:45 | Secret rotated, deliveries resume | Jazer |\n"

var code = "# Release checklist\n\nRun the gates before tagging. Nested steps:\n\n" +
  "1. Build\n   - `cargo build --release`\n   - strip the binary\n2. Test\n   1. unit\n   2. harness\n\n" +
  "```rust\n// The FTS tokenizer string is a fidelity invariant: never change it to pass a test.\npub const TOKENIZER: &str = \"unicode61 remove_diacritics 2 tokenchars '-_'\";\nfn main() { println!(\"{}\", TOKENIZER.len()); }\n```\n\n" +
  "| Gate | Command | Budget | Owner | Status | Notes |\n|---|---|---|---|---|---|\n" +
  "| Parity | `scripts/parity.sh` | cosine ≥ 0.999 | Trowel | ~~red~~ green | after the llama.cpp bump |\n" +
  "| Evals | `cargo test -p evals` | MRR ≥ 0.82 | Trowel | green | |\n\n---\n\nLast run: Wed 25 Nov."

// What troweld sends (contract §1): a quote with a nested list, a heading level 4, inline marks.
var blocks = [
  { "type": "heading", "level": 2, "html": "From troweld" },
  { "type": "paragraph", "html": "These blocks came <b>pre-parsed</b>, with <i>emphasis</i>, <s>struck</s> text, a <a href=\"https://example.com\">link</a> and a cite <cite>4</cite>.<br>A hard break." },
  { "type": "quote", "blocks": [{ "type": "paragraph", "html": "Quoted paragraph." }, { "type": "list", "ordered": false, "start": 1, "items": [{ "html": "quoted item", "checked": null, "blocks": [] }] }] },
  { "type": "heading", "level": 4, "html": "A small heading" },
  { "type": "list", "ordered": true, "start": 9, "items": [{ "html": "nine", "checked": null, "blocks": [] }, { "html": "ten", "checked": null, "blocks": [] }] },
  { "type": "divider" }
]

var stream = "## Answer\n\nThe webhook was down for **two hours** [1], from 18:40.\n\n- Secret expired\n- Rotated at 20:45 by Jazer"
