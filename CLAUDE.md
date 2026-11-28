# Katniss: rules for implementing agents

Katniss is the agent layer of this Omarchy laptop and its voice assistant, one project (D47). It logs all technical work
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

1. Read `PROGRESS.md`: current phase, last handoff, open questions. (`docs/panel/PROGRESS.md` is the panel's history
   before D47; read it when working on the panel's internals.)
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
  `scripts/gallery.py`) in light and dark themes, before calling a screen done. The human signs off before gallery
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
  ops stream steps. A new op comes with its golden transcript or test, and one fake-model assistant test per capability.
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
- **Idempotence:** every collector and job can run twice with the same result. Prove it in tests.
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
- Tests come with each task. Fixtures copied from this machine must be redacted and trimmed.
- A task is done when its tests pass, CI is green, and the acceptance line in `docs/PLAN.md` is demonstrated with the
  command and its output pasted into `PROGRESS.md`.
- Keep `cargo fmt`, `cargo clippy -D warnings` and `qmllint` clean; `scripts/*-test.mjs` and `ui/harness/check.py` green.
- Report honestly: stubs, partial work and failures go in `PROGRESS.md` and in your reply.

## End of every session

Update `PROGRESS.md`: what changed, gate status with evidence, verified facts, open questions for the human, and the
exact next step.

## Machine

Intel Core Ultra 7 258V, Arc 140V (Vulkan via Mesa ANV), NPU, 32 GB RAM, Omarchy (Arch, Hyprland 0.56 with a Lua config,
omarchy-shell = Quickshell 0.3.x, Qt 6.11), eDP-1 1920×1200@60 at scale 1.25, fcitx5, almost always a headphone mic.
Data: `~/.local/share/katniss` (memory, voices, models) and `~/.local/share/katniss-panel` (index, clipboard, search model).
