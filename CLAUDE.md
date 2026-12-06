# Katniss: rules for implementing agents

Katniss is the agent layer of an Omarchy desktop and its voice assistant, one project (D47). It logs all technical work
and meetings and understands them with Claude (the memory, `katnissd`), it is the launcher, search, clipboard, timers and
Island of the desktop (the panel, `katniss-paneld` + QML), and Katniss is the name of the assistant who speaks for both.
Read this file at the start of **every** session.

## Layout

| Part | Where | What |
|---|---|---|
| Memory daemon | `crates/katnissd`, `crates/katniss-{core,collect,llm,connect,index,vault,audio}` | collectors, jobs, LLM, Slack/Jira/Gmail/LinkedIn, vault, calls, the assistant's connection, voice |
| CLI and MCP | `crates/katniss` (`katniss …`, `katniss mcp`, `katniss panel-ext`) | the command line, the agents' MCP server, the work views drawn in the panel |
| Panel daemon | `crates/katniss-paneld`, `crates/katniss-panel-{core,proto,cli,link}` | search/index (port of DigUp, `upstream/`), apps, clipboard, timers, procs, system, extensions protocol |
| Panel UI | `ui/` (QML module `Katniss`, `ui/omarchy-plugin`, `ui/app`, `ui/harness`) | the panel, Settings, Island; offscreen harness |
| Native | `cpp/` (`katniss-worker`, llama.cpp), `native/` (voice: whisper, sherpa, Qwen3-TTS) | GPU embedding worker; speech in and out |
| Design system | `design/` | how every screen looks, moves and is keyed |
| Docs | `docs/` (PLAN, DECISIONS, VOICE, CAPABILITIES, …), `docs/panel/` (the panel's plans, protocol, port map, its own decisions and history) | |

## Start of every session

1. If a local `PROGRESS.md` exists, read it: current phase, last handoff, open questions. It is a development log kept on
   the maintainer's machine and git-ignored (it is not in the public repository), as is `docs/panel/PROGRESS.md`; docs
   that point at them mean those local files.
2. Read the section of `docs/PLAN.md` for the current phase, plus §0 and §1 (cross-cutting rules) if you haven't read
   them in this session. Never work from memory of a doc you haven't opened in this session.
3. Panel internals (search, index, protocol, QML): also the docs it names in `docs/panel/README.md` (reading order),
   `docs/panel/PROTOCOL.md` and `docs/panel/EXECUTION-PLAN.md`; `git submodule update --init` for `upstream/` (read-only).

## Every screen follows the design system

- **The spec**: `design/README.md` (rules, spec → code map), then `design/system/` (`01-anatomy`, `02-keyboard`,
  `03-motion`, `04-content-rendering`, `05-views-katniss-panel` for the panel's own views, `06-views-katniss` for the work
  views, `07-extension-protocol-v5`) and `docs/panel/EXTENSIONS.md` (wire shapes, incl. `ext-ui-4`). Follow them, don't
  invent UI. If the design must change, change `design/system/` in the same commit and say why.
- Build from the existing components (`ListRow`, `ActionBar`, `ActionPanel`, `Toast`, `ConfirmSheet`, `Prose`, `ExtForm`,
  `DetailFrame`, …). Colours, fonts, radii and durations come from `Tokens` / `Type` / `Motion`; `scripts/ds-lint.py`
  fails on literals (exceptions carry `// ds-allow: <reason>`). Keys go through `KeyRouter.qml`; a view binds only
  View-pool keys (`design/system/02-keyboard.md`); new views join `ui/harness/keymap/check.py`.
- Work views (`panel_ext*`): rows are one line, at most two accessories, a status glyph instead of a status word,
  keys/IDs in `keywords`, dates in words; the detail says each thing once; text goes as Markdown/blocks. Keys only from
  `PANEL_KEYS`; new shapes only when the panel's `hello` lists the capability.
- Look at what you built: `python3 -I ui/harness/check.py`, offscreen screenshots (`ui/harness/run.sh`,
  `scripts/gallery.py`) in light and dark themes, before calling a new or reshaped screen done (a small tweak: the one
  check that covers it). The human signs off before gallery
  baselines change. Checked also by `crates/katniss/tests/panel_ext.rs` (`rows_follow_the_design_system`).

## Every feature is voice-controllable and scriptable (D40)

Everything a person can do through the panel, the Island, the bar widget or the CLI must also be doable by voice. The rules
are `docs/VOICE.md` (V1–V12); read them before building any feature, and check the change against its checklist.

- Every action is a socket op (`katnissd`, or `katniss-paneld` in `docs/panel/PROTOCOL.md`) with typed parameters; the QML
  calls the op instead of doing the work. Nothing is computed only in the UI.
- Every op has a capability entry (words for the model, argument schema, class, undo, example requests) or an `EXCLUDED`
  reason, in the same commit; the coverage tests enforce it.
- Arguments can be said: names and titles resolve, dates and durations in words; ops taking ids have a query op beside them.
- `outside` and `system` actions are previews the person confirms; the model never confirms; destructive confirmations
  are enforced by the daemon. Local changes have an undo.
- Replies carry a short `said` sentence; errors are a code from the closed set plus words; lists filter and count; slow
  ops stream steps. A new op comes with its golden transcript or test, and one fake-model assistant test per new
  capability (a small change to an existing op needs no new one; the coverage tests still run for the crate you touched).
- **She speaks as herself:** what the model reads (tool descriptions, capability texts, instructions, prompts) names no
  product. The tools are her own memory and abilities (`the_model_reads_no_product_names`).

## Sources of truth (in order)

1. `docs/DECISIONS.md` (approved decisions; D47 made one project) over `docs/PLAN.md` over anything else. The panel's
   own decisions (`docs/panel/DECISIONS.md`, cited as "panel D<n>") stand unless a `docs/DECISIONS.md` entry changes them.
2. The real data on this machine beats the plan's description of it: fix the plan in the same commit and say why.
3. For the panel's search and index: the upstream Swift source in `upstream/` (`docs/panel/PORT-MAP.md`), fidelity
   invariants in `PORT-MAP.md`, `ROBUSTNESS.md`, `BENCHMARKS.md`, `TESTING.md` under `docs/panel/`.
4. API facts: `docs/API-NOTES.md`; re-verify against live docs before changing request shapes. Verify fast-moving APIs
   (llama.cpp, Quickshell 0.3.x, Hyprland 0.56 Lua, the omarchy-shell plugin contract) from source and record them.

## Non-negotiables

- **Product rules in `docs/PLAN.md` §0.3** (laptop/no-night, no work/personal split, local transcription with the model
  unloaded after use, the panel's search works without the model).
- **Privacy** (`docs/PLAN.md` §1.6, §1.10): redaction runs before every LLM call, vault write and index write; window
  titles never leave the machine, and clipboard history leaves it only through the voice assistant, for the entries the
  person asks about (D38); secret files are never read.
- **Idempotence:** every collector and job can run twice with the same result. Prove it with one test when you add or
  change a collector or job.
- **Never write outside Katniss regions** in the user's vault (§1.9).
- **Never change a fidelity invariant** of the panel's search to make a test pass (vectors/framing, FTS tokenizer,
  normalization, search constants, prompts, fingerprints, chunking).
- **No new dependencies** beyond those the docs name without asking the human.
- **No LLM calls in `cargo test` or CI.** Use the fake server and recorded responses there. Live model calls are allowed in
  the opt-in evaluation runs (D49): never run by default, on the assistant's account, with the call count reported.
- Never weaken a gate or skip a test to get green (incl. cosine ≥ 0.999, the eval targets, `reference/`, `evals/`,
  performance budgets). If a gate can't be met, stop and report with evidence.

## Ask the human before

- changing a decision, a gate, a fidelity invariant or the product rules;
- touching the user's live config: `~/.config/hypr/*`, `~/.config/omarchy/*`, enabled shell plugins, `~/.bashrc`,
  Claude Code / Codex / opencode / Cursor settings, PipeWire config, systemd units of other software. Back each file up
  first (`<file>.bak.katniss-<timestamp>`) and record the revert in `PROGRESS.md`. For spikes, use the dev plugin id
  `io.github.thakurious.katniss-dev`. Never touch the lock screen or anything that could leave the session unusable;
- using a lot of the user's Claude subscription: backfills and any run that will make more than a few `claude -p`
  calls (state the call count). Never use an Anthropic API key; never print or copy the LiteLLM key;
- deleting anything in the vault or user data;
- recording audio from the user's real devices beyond a spike's short test;
- pushing, force-pushing, creating a remote repo or making anything public.

## How to work

- One phase per branch, small commits that say what and why, a PR (or a merge the human approves) when the phase's
  acceptance is shown.
- Test what you changed, no more (next section). Fixtures copied from this machine must be redacted and trimmed.
- A phase is done when its focused tests pass, CI is green, and the acceptance line in `docs/PLAN.md` is demonstrated with
  the command and its output pasted into `PROGRESS.md`. A small change inside a phase is done when the tests of what it
  touched pass.
- Keep `cargo fmt`, `cargo clippy -D warnings` and `qmllint` clean on the code you touched; run the `scripts/*-test.mjs` and
  `ui/harness/check.py` that cover the QML/JS you changed.
- Report honestly: stubs, partial work and failures go in `PROGRESS.md` and in your reply.

## Testing: small, scoped, once

Slow and flaky checks cost more than the bugs they catch. The rules for how much to test:

- **Cover only the feature that changed.** A few focused tests (usually one to three) for the behaviour you added or
  changed, written beside it. Not every small thing needs a test: a rename, a copy or doc change, a constant, a log line,
  a style or layout nudge, or a one-line fix that an existing test already exercises needs none. The test lists in
  `docs/PLAN.md` describe a new feature's ceiling, not a quota for every change.
- **No end-to-end test for a small change.** End-to-end and whole-daemon tests are for a new phase's acceptance line or a new
  cross-process path, not for a tweak. Prefer a unit or one in-process test with the fake server.
- **Run only the crates the diff touches.** `cargo test -p <crate>` for each crate with changed files (add
  `--test <file>` or a name filter when you know the test); never `cargo test --workspace` for a local change: CI runs the
  workspace. A change in a library crate also runs the crates that depend on it only when it changed a public item they use.
  The same for the rest: the one `scripts/*-test.mjs` or harness check for the QML/JS you changed, not all of them.
- **Run once, re-run only the failures.** Run the set one time; if something fails, re-run just that test (`cargo test -p
  <crate> <name>`), fix, and re-run just it, then the touched crates once more at the end. Do not loop the whole suite.
- **Never chase a failing test in a file the diff didn't touch.** If a test fails in code you did not change, check once
  whether it fails the same on the parent commit; if it does, note it in `PROGRESS.md` as a known failure and move on. Do
  not fix, quarantine, delete or re-tune it as part of this change.
- **A load-sensitive failure is not a reason to re-land.** A timeout, a timing margin or a budget missed while the machine
  is busy (a build, a check, another session) is not evidence that your change is wrong, and not a reason to redo or
  re-land the work. Re-run that one test once when the machine is quiet; if it passes, you are done. Do not widen or
  loosen the test to pass under load, and do not add a new timing-sensitive test: use a fake clock or an event, not a sleep.
- **Gates stay, but only where the diff touches them.** The cosine ≥ 0.999 vector parity, the evals, the fidelity
  invariants, `reference/`, `evals/` and the performance budgets (Non-negotiables) run when the diff touches the code they
  guard (search math, embedding runtime, chunking, tokenizer, prompts, fingerprints); they are not rerun for unrelated
  changes. Never weaken one to get green.
- **Build output:** build into a shared target directory rather than a fresh one per worktree. No live model calls, as
  above. Machine-specific habits (temp directories, disk limits) belong in a git-ignored `CLAUDE.local.md`.

## End of every session

Update `PROGRESS.md`: what changed, gate status with evidence, verified facts, open questions for the human, and the
exact next step.

## Reference machine

Developed and measured on: Intel Core Ultra 7 258V, Arc 140V (Vulkan via Mesa ANV), NPU, 32 GB RAM, Omarchy (Arch,
Hyprland 0.56 with a Lua config, omarchy-shell = Quickshell 0.3.x, Qt 6.11), a 1920×1200 panel at scale 1.25. Other
hardware is untested; performance budgets in the docs were measured on this one.
Data: `~/.local/share/katniss` (memory, voices, models) and `~/.local/share/katniss-panel` (index, clipboard, search model).
