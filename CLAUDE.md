# Katniss: rules for implementing agents

Katniss is the agent layer of this Omarchy laptop: it logs all technical work and meetings, understands
them with Claude, and feeds Obsidian, Katniss, an MCP server and the Island. The plan is complete; your
job is to execute it. Read this file at the start of **every** session.

## Start of every session

1. Read `PROGRESS.md`: current phase, last handoff, open questions.
2. Read the section of `docs/PLAN.md` for the current phase, plus §0 and §1 (cross-cutting rules)
   if you haven't read them in this session. Never work from memory of a doc you haven't opened in
   this session.
3. If the phase touches Katniss (A5 onward), also read `~/Projects/katniss-panel/PHASE11-PLAN.md` §Phase 12 and
   `~/Projects/katniss-panel/PROTOCOL.md`. **Never change Katniss from this repo.** Katniss work happens in
   its own repo under its own `CLAUDE.md` rules, and Katniss must stay free of Katniss-specific code.

## Katniss inside Katniss (any change to `panel_ext*`, Island posts, previews, forms)

- **The Katniss design system is the spec for every Katniss screen**: `~/Projects/katniss-panel/design/README.md` (rules), then
  `~/Projects/katniss-panel/design/system/06-views-katniss.md` (Katniss's views: rows, details, forms, empty texts, keys),
  `04-content-rendering.md` (blocks), `07-extension-protocol-v5.md` and `~/Projects/katniss-panel/EXTENSIONS.md` (wire shapes,
  incl. `ext-ui-4`). Read them before building a view; follow them, don't invent UI.
- Rows: one line, at most two accessories, a status glyph instead of a status word, keys/IDs in `keywords` not the title,
  dates in words ("Today", "Tue 24 Nov"; ISO only in an accessory's `date` field for Katniss to format). The detail says
  each thing once (no subtitle or tags repeated in the body). Text goes as Markdown/blocks, never pre-formatted for Qt.
- Keys: only the contract's list (`PANEL_KEYS` in `panel_ext.rs`); new shapes are sent only when Katniss's `hello`
  lists the capability (`ext-ui-3`, `ext-ui-4`), with the older path unchanged.
- Checked by `crates/katniss/tests/panel_ext.rs` (`rows_follow_the_design_system` over every e2e) and the key test;
  look at the result with the offscreen Katniss harness (`~/Projects/katniss-panel/ui/harness/run.sh` + `katniss panel-ext`)
  before calling a screen done. If the design must change, that is a Katniss change: ask, and change it there.

## Every feature is voice-controllable (D40)

Everything a person can do through Katniss, the Island, the bar widget or the CLI must also be doable by voice. The rules are
`docs/VOICE.md` (V1–V12); read them before building any feature, and check the change against its checklist. In short:

- Every action calls an `katnissd` op; nothing is computed only in the UI. A feature isn't done while an action exists only in a view.
- Every op has a capability entry (words for the model, argument schema, class, undo, example requests) or an `EXCLUDED` reason, in the
  same commit (`docs/CAPABILITIES.md` until the A17.2 registry is code; then its coverage test enforces it).
- Arguments can be said: names and titles resolve, dates and durations in words; new kinds join `resolve` and the speech vocabulary.
- `outside` and `system` actions are previews the person confirms; the model never confirms. Local changes have an undo.
- Replies carry a short `said` sentence; errors are in words; lists filter and count; slow ops stream steps.
- One fake-model assistant test per new capability. Katniss's half is generic ("every action is a socket op"), in Katniss's `CLAUDE.md`.

## Sources of truth (in order)

1. `docs/DECISIONS.md` (approved decisions) over `docs/PLAN.md` (the plan) over anything else.
2. The real data on this machine beats the plan's description of it: if a session file, DB schema or
   CLI behaves differently from `docs/PLAN.md` §0.2, fix the plan in the same commit and say why.
3. API facts: `docs/API-NOTES.md` (written in A0.5). Re-verify against the live Anthropic docs before
   changing request shapes; don't rely on memory for model IDs, headers or parameters.

## Non-negotiables

- **Product rules in `docs/PLAN.md` §0.3** (laptop/no-night, no work/personal split, Katniss standalone, local
  transcription with the model unloaded after use).
- **Privacy** (`docs/PLAN.md` §1.6, §1.10): redaction runs before every LLM call, vault write and index
  write; window titles never leave the machine, and clipboard history leaves it only through the voice assistant, for the
  entries the person asks about (D38); secret files are never read.
- **Idempotence:** every collector and job can run twice with the same result. Prove it in tests.
- **Never write outside Katniss regions** in the user's vault (§1.9).
- **No new dependencies** beyond the list in A0.1 without asking the human.
- **No LLM calls in tests.** Use the fake server and recorded responses.
- Never weaken a gate or skip a test to get green. If a gate can't be met, stop and report with evidence.

## Ask the human before

- changing a decision, a gate, or the product rules;
- touching the user's live config: `~/.config/hypr/*`, `~/.config/omarchy/*`, `~/.bashrc`, Claude Code /
  Codex / opencode / Cursor settings, PipeWire config, systemd units of other software. Back each file
  up first (`<file>.bak.almanac-<timestamp>`) and record the revert in `PROGRESS.md`;
- using a lot of the user's Claude subscription: backfills and any run that will make more than a few
  `claude -p` calls (state the call count). Never use an Anthropic API key; never print or copy the
  LiteLLM key (read it from opencode's config at call time);
- deleting anything in the vault or user data;
- recording audio from the user's real devices beyond a spike's short test;
- pushing, force-pushing, creating a remote repo or making anything public.

## How to work

- One phase per branch (`a0-bootstrap`, `a1-core`, …), small commits that say what and why, a PR (or a
  merge the human approves) when the phase's acceptance is shown.
- Tests come with each task. Fixtures copied from this machine must be redacted and trimmed.
- A task is done when its tests pass, CI is green, and the acceptance line in `docs/PLAN.md` is
  demonstrated with the command and its output pasted into `PROGRESS.md`.
- Keep `cargo fmt`, `cargo clippy -D warnings` and `qmllint` (bar widget) clean.
- Report honestly: stubs, partial work and failures go in `PROGRESS.md` and in your reply.

## End of every session

Update `PROGRESS.md`: what changed, gate status with evidence, verified facts, open questions for the
human, and the exact next step.
