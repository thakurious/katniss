# Katniss: build plan

Katniss turns this Omarchy laptop into an agentic workstation. It records every piece of technical
work (commits, pushes, PRs, agent sessions across Claude Code, Codex, opencode, Cursor and T3 Code),
every meeting (Hindi / English / Hinglish, transcribed locally), and turns them into a searchable memory,
an Obsidian knowledge map, a daily Daybook, todos, and proactive help. Claude (Sonnet 5.5 as the
backbone, Haiku 5.5 for bulk work) does the understanding; everything else runs locally. It uses the Claude **subscription** (Claude Code headless), with Grok 4.7 on
Acme LiteLLM as a fallback only when less than 10 % of the subscription window is left.

Status: **planned 2026-11-18; A0 spikes and A1 core built 2026-11-19** (details in `../PROGRESS.md`). Read `../CLAUDE.md` first, then `../PROGRESS.md`, then
the section of this file for the current phase. Decisions are in `DECISIONS.md` (D1…); proposals not
yet approved are marked P-D.

---

## 0. The whole system in one page

```
                 ┌───────────────────────── katnissd (Rust, systemd --user) ─────────────────────────┐
 Collectors      │                                                                                     │
 git reflogs ───►│  events ─► normalize ─► redact ─► store (SQLite: events, sessions, meetings, todos…)│
 gh (PRs)    ───►│                 │                                                                   │
 Claude Code ───►│                 ▼                                                                   │
 Codex       ───►│  job queue (power/network/idle aware) ──► LLM client (Haiku bulk, Sonnet synth)     │
 opencode    ───►│                 │                         ▲                                         │
 Cursor      ───►│                 ▼                         │                                         │
 calendar    ───►│  understand: session summaries, feature grouping, meeting notes, todos, day close   │
 screenshots ───►│                 │                                                                   │
 windows     ───►│                 ├──► vault writer ──► ~/Documents/Obsidian Vault/{Katniss,Daybook}  │
 terminal    ───►│                 ├──► index (FTS5 + vectors via Katniss `embed_texts`)                │
                 │                 ├──► Katniss extension (`?` Ask, Todos, Memory, Inbox, Today views)  │
 audio capture ─►│  meetings: pw-record ×2 ─► segments ─► whisper worker (spawned, exits) ─► notes     │
                 │                 ├──► Island activities (via Katniss)                                 │
                 │                 └──► MCP server (stdio, read-mostly) for Claude Code/opencode/…     │
                 └─────────────────────────────────────────────────────────────────────────────────────┘
 omarchy-shell bar widget "Katniss" (QML plugin): record button + state, talks to katnissd socket
```

One project, two daemons (D47; before it, Almanac and Trowel were two repos):

- **The panel** (`katniss-paneld` + QML, formerly Trowel) is the launcher, search, clipboard, timers and Island. Its
  search works without the model (keyword fallback) and it runs without the memory daemon.
- **The memory** (`katnissd`, formerly Almanac) reaches the panel over the panel's socket (protocol v4) and draws its work
  views in it as the `Work` extension. If the panel isn't running, the memory still works (CLI, vault, MCP); the work views
  and the Island simply aren't there, and search falls back to keyword-only.
- **Katniss** is the assistant who speaks for both; to her, all of it is her own ability.

### 0.1 Build order (both repos)

| # | Repo | Phase | Outcome |
|---|---|---|---|
| 1 | Katniss | 11 UX fixes + view split | Audit fixed; views are pluggable |
| 2 | Katniss | A0 bootstrap + spikes | Repo, CI, measured choices for audio and transcription |
| 3 | Katniss | A1 core | DB, job queue, scheduler, redaction, projects, CLI |
| 4 | Katniss | A2 collectors | Git, GitHub, all agent sessions, backfill |
| 5 | Katniss | 12 extensions | Protocol v4 |
| 6 | Katniss | A3 understanding | Summaries, features, index, usage guard |
| 7 | Katniss | A4 vault + Daybook | Obsidian notes, map, Daybook that survives a closed laptop |
| 8 | Katniss | A5 Katniss integration | `?` Ask, Memory, Inbox, Today |
| 9 | Katniss | 13 redesign | New look (Katniss views inherit it) |
| 10 | Katniss | A6 meetings | Bar button, capture, transcription, notes |
| 11 | Katniss | A7 todos | Todos view, reminders, Obsidian read-back |
| 12 | Katniss | **A12 Connectors + Settings (D24), moved before A8** | Jira, Slack, Gmail without an agent in the loop; a Settings page for agents and integrations |
| 12b | Katniss | A8 MCP + agent hooks | Memory inside every agent; agent inbox (now after A12) |
| 13 | Katniss | A9 proactive | Morning brief, pre-meeting brief, meeting auto-detect, time tracking, failed-command help |
| 14 | Katniss | A10 voice (replaced by A17, row 19) | Push-to-talk commands |
| 15 | Katniss | A11 hardening | 7-day soak, packaging |
| 16 | Katniss | (A12 connectors moved to row 12, D24) | |
| 17 | Katniss | A15 social publishing (D26; planned 2026-11-26, not started) | LinkedIn and X connected; posts with the human's text or AI help and the human's images/video, sent on ↵; a persona |
| 18 | Katniss | A16 Change with AI (D29; built 2026-11-26 for todos) | Say what should change on an item; one model call proposes a diff; ↵ makes it in Katniss and Jira |
| 19 | Katniss | A17 voice assistant (planned 2026-11-27, not started; D30–D36) | Speak or type a request; Claude resolves it over every Katniss and Katniss capability, asks when unsure, and anything that leaves the machine waits for the person's yes |
| 20 | Katniss | A18 several things at once (D51; planned 2026-11-29) | Many streams of conversation one Katniss orchestrates, tasks that watch things (and act when told to), one floor for a yes, announcements with manners, drafts |
| 21 | Katniss | A19 T3 Code, tightly connected (D50; replaces A17.10; planned 2026-11-29) | Every T3 thread and project by voice through T3's outside-agents MCP; hear when a run is done, answer its questions, follow up |
| 22 | Katniss | A20 root actions by voice (D53; planned 2026-11-29) | Named root actions on a spoken yes through a root helper; any other root command with the password dialog |

Katniss phases 11–13 are **done and deployed** (2026-11-19): protocol v4 is real, so A5 builds against `~/Projects/katniss-panel/EXTENSIONS.md`
(demo: `tests/ext-demo/demo.py`), not against a plan. Phases A0–A4 still don't need it (they use a mock for `embed_texts` and run without Katniss views).

### 0.2 Facts about this machine (verified 2026-11-18)

| Thing | Value |
|---|---|
| Hardware | Core Ultra 7 258V (4P+4E), Arc 140V (Vulkan via Mesa ANV), NPU, 30 GB RAM, laptop |
| Shell / WM | bash; Hyprland 0.56 (Lua config); omarchy-shell = Quickshell 0.3.1 |
| Audio | PipeWire 1.6.9 (Pulse compat); default sink `alsa_output.pci-0000_00_1f.3-platform-sof_sdw.HiFi__Speaker__sink`; `pw-record`, `pw-dump`, `ffmpeg` installed |
| Missing tools | `hypridle`, `ydotool`, `wlrctl` (don't depend on them) |
| Secrets | `secret-tool` (libsecret) present |
| Obsidian vault | `~/Documents/Obsidian Vault` (no community plugins; has `Daybook/2026/*.md` from Maestro and `Untitled.base`) |
| Existing Daybook | Maestro wrote `Daybook/YYYY/YYYY-MM-DD.md` with `<!-- maestro-daybook:DATE:start/end -->`; last entry 2026-09-22; `maestro-daybook.timer` is disabled and its service points at a stale AppImage mount. Katniss replaces it (D9) |
| Prior art (reference only, outdated and possibly buggy; don't port code wholesale, and both may be removed, see A4.6 / A6.11) | `~/Projects/meetnotes` (Python: ffmpeg/Pulse capture, faster-whisper, Google Calendar OAuth with its own client, Jira); `~/Projects/maestro/docs/DAYBOOK_FEATURE_PLAN.md` (Slack/Jira evidence rules; its Daybook output was **too short to understand** — see A4.3 depth rules); the installed `jankeesvw.meeting-recorder` bar widget (waveform UI reference); `io.github.thakurious.madwatch` (this user's own bar widget, structure reference) |
| Claude Code config dirs | `~/.claude` holds the sessions (`projects/<cwd-slug>/<uuid>.jsonl`); the omarchy account dir's `projects` is a **symlink to it**; `~/.claude_personal` has none. Files are pruned after 30 days (oldest 2026-10-26). T3 Code's Claude threads are the same files (`entrypoint:"t3-code"`). Details: `docs/SOURCES.md` (A0.4) |
| Codex | `~/.codex/state_5.sqlite` table `threads` has the expected columns but **0 rows** here (2026-11-19), no `sessions/` dir: nothing to collect, rollout format unverified |
| opencode | `~/.local/share/opencode/opencode.db`: use **`session_v2` + `session_message`** (JSON `data`; 93 sessions to 2026-11-18). The v1 `session`/`message`/`part` tables (63 sessions) end 2026-10-16 and are a subset |
| Cursor | `cursor-agent`: `~/.cursor/chats/<hash>/<uuid>/{meta.json,store.db}` (JSON message blobs + binary tree, last write 2026-09-28); T3's Cursor threads are in T3's DB; Cursor IDE `workspaceStorage` empty |
| T3 Code | `~/.t3/userdata/statev2.sqlite` (titles, projects, PR links, `nativeThreadRef.nativeId` = Claude session id); `state.sqlite` is the frozen v1 store |
| Code roots | `~/Projects`, `~/Work` (Katniss's `code_roots`), plus worktrees in `~/.t3/worktrees`, `~/Projects/*.worktrees` |
| Screenshots | `~/Pictures/` (`screenshot-YYYY-MM-DD_HH-MM-SS.png`) |
| GitHub | `gh` authenticated (verify `gh auth status` in A0) |
| Jira | `~/.config/jira-mcp/credentials.json` exists (used by meetnotes) |

### 0.3 Product rules (from the human)

1. Everything technical is logged, mapped in Obsidian, and answerable in detail ("when did I build X and
   what was in it").
2. Meetings on any platform are recorded from a **bar button**, transcribed **locally** (model loaded
   only while transcribing, then unloaded), and turned into notes and action items by AI.
3. Todos and memory search live in the panel (as the work views).
4. It's a **laptop**: nothing may depend on running at night. Work closes when the machine is open.
5. **No work/personal split.** Projects are the only partition.
6. Power-user grade: direct, fast, keyboard-first, no bloat, every edge case handled.

---

## 1. Cross-cutting design

### 1.1 Process model

| Process | Lifetime | Job |
|---|---|---|
| `katnissd` | systemd user service, `Restart=on-failure`, `WatchdogSec=60` | collectors, store, scheduler, jobs, LLM calls, vault writer, Katniss extension connection, socket API |
| `katniss` | CLI, short-lived | status, doctor, search, ask, todo, meeting start/stop, jobs, backfill, config |
| `katniss-transcribe` | spawned per job, exits | runs whisper.cpp (and VAD/diarization) on one meeting; the only thing that loads the speech model |
| `katniss mcp` | stdio, spawned by agent tools | MCP server; talks to `katnissd` over the socket |
| bar widget | inside omarchy-shell | record button, live state |

Socket: `$XDG_RUNTIME_DIR/katniss/katnissd.sock`, newline-delimited JSON, same envelope and peer-uid
check as Katniss's PROTOCOL §1–2 (copy those rules; don't invent new ones). Socket activation via
`katnissd.socket`. Taking the activated fd needs one `from_raw_fd`, so the workspace lint is `unsafe_code = "deny"`
(not `forbid`) with a single audited `#[allow]` in `katnissd/src/systemd.rs`, as Katniss does (A1).

### 1.2 Paths

| What | Where |
|---|---|
| Config | `~/.config/katniss/config.toml` |
| Data | `~/.local/share/katniss/` → `katniss.sqlite`, `meetings/<id>/`, `models/`, `transcripts/` |
| Cache | `~/.cache/katniss/` |
| Runtime | `$XDG_RUNTIME_DIR/katniss/` |
| LLM auth | none of Katniss's own: Claude subscription via `CLAUDE_CONFIG_DIR` (§1.7); fallback key read live from `~/.config/opencode/litellm.key` |
| Google token | libsecret: `secret-tool store --label='Katniss Google' service katniss key google` |
| Vault root | `config.vault.path` (default `~/Documents/Obsidian Vault`), generated notes under `Katniss/` and `Daybook/` |

### 1.3 Days on a laptop (the "no night" rule)

- **Local day** with `day_starts_at` (default `04:00`): work at 01:30 belongs to the previous day.
- A day is `open` → `closing` → `closed` (table `days`). It may be **amended** after closing when late
  data arrives (a session that settles later, a meeting processed late): the Daybook region is rewritten
  and its header says "Updated HH:MM".
- **Closing triggers** (whichever comes first, each idempotent):
  1. **Wake / login / unlock** after the day boundary: logind `PrepareForSleep(false)`, session
     `Unlock`, or `katnissd` start. If yesterday (or any earlier open day) isn't closed, close it now.
  2. **Evening idle**: after 18:00, idle ≥ 20 min **and** on AC or battery ≥ 40 %: pre-close the
     current day (draft Daybook, marked "Draft"); the real close still happens on the next trigger after
     the boundary.
  3. **Lid close / suspend after 18:00**: logind `PrepareForSleep(true)` with an inhibitor delay lock
     (≤ 4 s, logind's `InhibitDelayMaxSec` default is 5 s): only **flush** (recordings, WAL checkpoint,
     collector watermarks). Never call the network in this window.
  4. **Manual**: `katniss day close [DATE]`, or ↵ on "Close today" in Katniss's Today view.
- **Close requires**: collectors swept to the day end; sessions with activity that day either
  `settled` (no new turns for 30 min) or summarized up to the day end; meetings of that day processed,
  or a 6 h grace after which the Daybook says "1 meeting still processing" and amends later.
- After closing: Island activity "Yesterday's Daybook is ready" with **Open** (opens the note via
  `obsidian://open?vault=…&file=…`) and **Copy standup**. Target: within 90 s of opening the lid,
  online.
- Offline at trigger time: queue the jobs; they run when the network returns (retry with backoff; check
  NetworkManager's `State` over D-Bus or just retry every 60 s).
- Several missed days (a week away): close them oldest first, each as its own Daybook; skip days with
  zero events (no file written).

### 1.4 Job queue

Table `jobs(id, kind, key UNIQUE, payload JSON, lane llm|cpu|io, state queued|running|done|failed|dead|cancelled,
priority, attempts, next_at, needs JSON {network, ac_or_battery_pct, idle, katniss-panel}, created_at, updated_at, error)`
(`lane` and `cancelled` added in A1: the runner claims per lane, and `katniss jobs cancel` needs a state).

- `key` deduplicates (e.g. `summarize-session:claude:<uuid>:<upto>`); enqueueing an existing queued
  key is a no-op.
- Runner: one LLM lane (concurrency 3 for Haiku, 1 for Sonnet), one CPU lane (concurrency 1:
  transcription, embedding batches), one I/O lane (collectors, vault writes).
- Backoff: 30 s, 2 min, 10 min, 1 h, then `dead` with an Inbox item.
- Crash recovery: at start, jobs left `running` are queued again; the interrupted attempt counts, so a job
  that crashes the daemon every time ends `dead` instead of looping.
- Conditions are re-checked when power, network, or idle state changes and every 60 s.
- On `PrepareForSleep(true)`: stop starting jobs; let running LLM calls finish or abort at 3 s and
  requeue them (they're idempotent).
- Power: transcription needs AC **or** battery ≥ 50 %, unless the user pressed "Transcribe now".

### 1.5 Projects (the only partition)

- **Project key** = normalized git remote `origin` URL: `github.com/acme-co/acme-platform`
  (lowercase host and owner/repo, strip `.git`, `ssh://`, `git@host:`). No remote → `local:<abs path of
  repo root>`.
- All worktrees and clones with the same key are one project. Resolve a working dir to its repo with
  `git rev-parse --show-toplevel --git-common-dir`.
- Display name: the repo name; editable (`katniss project rename`).
- **Unfiled**: sessions whose cwd isn't inside a repo (e.g. `~`, `~/.t3/scratch/...`). They're kept,
  summarized, searchable, shown in the Daybook under "Other", and may be **re-filed** when the
  summary names a project (A3.4).
- **Exclusions**: `config.projects.exclude = ["github.com/someorg/secret-repo", "local:/home/…"]`, or a
  file `.katnissignore` at a repo root (contents ignored; presence excludes). Excluded projects are never
  collected, not just hidden.

### 1.6 Redaction

Run on every text before it is (a) sent to an LLM, (b) written to the vault, (c) indexed.

- Same rules as Katniss's `clip/sensitive.rs` (Katniss PHASE11 §11.8): cards (Luhn), secrets (token
  prefixes, private keys, JWTs, high-entropy `key=value`). Replace with `‹redacted:card›`,
  `‹redacted:secret›`.
- Extra rules for code and sessions: `.env`-style lines (`^[A-Z0-9_]{3,}=.{8,}$` with entropy ≥ 3.5);
  connection strings (`postgres://user:pass@`, `mongodb+srv://`); `Authorization: Bearer …`.
- Never read file contents from `.env*`, `*.pem`, `*.key`, `id_*`, `credentials*.json`,
  `secrets.*` even when a session touched them; list them by name only.
- Corpus tests copied from Katniss's fixtures plus session-specific ones; gate: 100 % positives, 0 FP on
  the negative corpus (which includes git SHAs, UUIDs, catalog numbers, invoice numbers).

### 1.7 LLM use (subscription first, LiteLLM fallback)

**No Anthropic API key.** Claude runs on the user's **Claude subscription** through Claude Code in
headless mode. The fallback is **Grok 4.7 via Acme LiteLLM**, used only when Claude's subscription
usage is nearly gone or Claude is unavailable (D5, human 2026-11-18).

#### Primary: `claude -p` (Claude Code 2.1.311 verified flags)

Each LLM job spawns one process:

```
claude -p --no-session-persistence --output-format json \
  --model <sonnet|haiku> --effort <low|medium> \
  --system-prompt-file <prompt.md> --json-schema '<schema JSON>' \
  --tools "" --strict-mcp-config --setting-sources "" < input.txt
```

- **No `--bare`** (A0.5, 2026-11-19): `--bare` never reads OAuth, so on a subscription it exits 1 with
  "Not logged in". `--setting-sources ""` gives the isolation instead: no hooks, no CLAUDE.md, no user
  plugins or skills (proved with a positive control, `docs/API-NOTES.md` §1). This matters: Katniss installs
  Claude Code hooks (A8.3), and its own calls must not trigger them.
- Success is `is_error:false`; **`subtype` is `"success"` even on errors**, so never key on it.
- `--no-session-persistence` keeps Katniss's own calls out of `projects/*.jsonl`, so the Claude Code
  collector never ingests them. Also run with cwd `~/.local/share/katniss/llm-runs/` and make the
  collector ignore that cwd as a second guard.
- `--tools ""` plus `--strict-mcp-config`: no tools and no MCP servers. Pure text in, JSON out. The voice
  assistant (A17, which replaces A10) is the one exception: it gets an `--mcp-config` that exposes only
  `katniss mcp --scope assistant`.
- Output: parse the JSON result envelope (`result`, `structured_output` when `--json-schema` is given,
  `usage`, `total_cost_usd`, `is_error`, `subtype`). Validate the structured output against the schema
  again in Rust. On a validation failure, retry once, then fail the job. Exact envelope fields (verified on
  a real run) are in `docs/API-NOTES.md` §1.
- Streaming (Ask): `--output-format stream-json --include-partial-messages`, forwarding text deltas to
  Katniss.
- **Account:** `config.llm.claude_config_dir`, **decided: the omarchy `personal` dir** (D17). This machine has several Claude Code config dirs
  (`~/.claude`, `~/.claude_personal`, `~/.local/state/omarchy/agents/accounts/claude/personal`).
  Katniss sets `CLAUDE_CONFIG_DIR` to the chosen one. `katniss doctor` checks that it's logged in with
  `claude auth status` (verified: prints JSON with `loggedIn`, `email`, `subscriptionType`; parse from the first
  `{`, because a dir without `.claude.json` prints a notice first).
- Startup costs about 1–3 s per process. Batch small items: up to 10 session summaries in one call,
  with an array schema.
- Model names: `config.llm.models.bulk = "haiku"`, `synth = "sonnet"` (Claude Code aliases, which
  resolve to Haiku 5.5 / Sonnet 5.5). Full IDs are also accepted.

#### Usage guard

Katniss must not eat the user's interactive budget.

- Before each job, read subscription utilization (5-hour and 7-day windows) and cache it for 60 s.
  Two verified sources (A0.5, `docs/API-NOTES.md` §1–2); normalize both to a fraction 0..1:
  1. Pre-flight: `GET https://api.anthropic.com/api/oauth/usage` with the config dir's OAuth access token
     (read at call time, never refreshed by Katniss) and `anthropic-beta: oauth-2025-04-20`; returns
     `five_hour.utilization` and `seven_day.utilization` as **percent** (17.0).
  2. After every call: the `rate_limit_event` line of `--output-format stream-json --verbose`, with
     `unifiedWindows.{five_hour,seven_day}.utilization` as a **fraction** (0.17) and `status`
     `allowed | allowed_warning | rejected`. Bulk jobs therefore use `stream-json` and read the last event.
  If neither can be read, treat utilization as unknown and rely on rate-limit errors from `claude -p`.
  The plan here is **Pro**, so the 5-hour window is small: backfill pacing (below) matters.
- Policy, with `u = max(five_hour, seven_day)` utilization:

  | `u` | Bulk jobs (summaries, grouping, cleanup, backfill) | Synthesis (Daybook, feature notes, meeting notes) | Ask, voice |
  |---|---|---|---|
  | < 60 % | Claude | Claude | Claude |
  | 60–90 % | wait (requeue at the next 5-hour reset) unless older than 12 h, then LiteLLM | Claude | Claude |
  | ≥ 90 % (< 10 % left) or rate-limited | LiteLLM | LiteLLM | LiteLLM |

- Every call records the provider, model, tokens and duration in `llm_usage`. `katniss costs` becomes
  `katniss usage`: calls per provider and purpose, plus Claude utilization history.

#### Fallback: Acme LiteLLM (OpenAI-compatible)

- Read from the user's opencode config at call time, never copied. The provider is `acme-litellm`
  in `~/.config/opencode/opencode.json`: `baseURL` `https://litellm.example/v1`, with the key in
  `~/.config/opencode/litellm.key` (`{file:…}` reference, mode 0600). Katniss parses opencode.json for
  `provider."acme-litellm".options`, resolves `{file:…}` and `{env:…}` references, and reads the key
  fresh on each call. If opencode's config moves or changes shape, `doctor` reports it and the fallback
  is disabled.
- Model: `config.llm.fallback.model = "grok-4.7"`. Use `grok-4.6` if 4.7 isn't listed by `GET /v1/models`
  (checked daily).
- `POST {baseURL}/chat/completions` via `reqwest`, with `response_format: {type:"json_schema", json_schema:{name, schema, strict:true}}`.
  If the proxy rejects that, fall back to `{type:"json_object"}` plus the schema in the prompt, and
  validate in Rust either way.
- Same prompts, same schemas, so outputs are interchangeable. Notes record the model that wrote them
  (frontmatter `written_by`).
- Privacy: Acme LiteLLM is company infrastructure (Bedrock behind it). Redaction (§1.6) still runs
  first. `config.llm.fallback.enabled = true` by default; when false, jobs wait for Claude instead.

#### Routing table

| Purpose | Claude model / effort | Output |
|---|---|---|
| Session summaries (batched ≤ 10) | haiku / low | JSON array (A3.2) |
| Commit group summary, feature assignment | haiku / low | JSON |
| Transcript cleanup (5-min windows, 30 s overlap) | haiku / low | JSON segments |
| Meeting notes + action items | sonnet / medium | JSON (A6.7) |
| Feature notes, Daybook, standup | sonnet / medium | JSON with Markdown fields |
| Ask (numbered sources, `[n]` citations validated by Katniss) | sonnet / medium, streaming | text |
| Voice command planning | sonnet / low with Katniss's action MCP tools | tool calls |
| Backfill | haiku / low, throttled by the usage guard (no Batch API on a subscription) | JSON |

- **Citations** don't depend on API features. Documents are passed as `[1] <title, date>\n<text>`
  blocks, the model must cite with `[n]`, and Katniss checks every `[n]` refers to a given document
  (invalid ones are stripped and the answer marked "unverified" if none remain).
- Prompts start with a stable system prompt. Claude Code's own prompt caching applies; nothing else to
  manage.
- **Backfill reach (A0.4):** Claude Code session files exist only for the last ~30 days; older days rely on git, `history.jsonl` prompts,
  T3's DB, opencode and Cursor (`docs/SOURCES.md`). The dry run must say so.
- **Backfill pacing:** the default depth is **120 days** (D17) ≈ 400 sessions + 1 600 commits ≈ 80 batched calls. The usage guard
  spreads them over idle time while `u < 60 %`. `katniss backfill --dry-run` shows the call count and an
  estimated duration instead of dollars.

### 1.8 Search index

- `chunks(id, entity_type, entity_id, project_id, ts, title, text, hash)`; ≤ 1 200 chars per chunk with
  150-char overlap; every entity type produces chunks (session summary + key turns, commit groups, PRs,
  meetings by topic section, transcript windows, feature notes, day notes, todos).
- `chunks_fts` FTS5 (`tokenize = "unicode61 remove_diacritics 2"`), so romanized Hinglish and English
  match; Devanagari also indexes.
- Vectors: `chunk_vecs(chunk_id, vec BLOB fp16)` from Katniss's `embed_texts` (`texts` 1–64, each ≤ 8 KiB, `purpose`
  `"document"` or `"query"`; answers `{vectors:[base64 fp16 LE…], dim:768, model:"embeddinggemma-2"}`, or `not_ready` while the
  worker starts: retry after a second) (EmbeddingGemma 2,
  multilingual). Brute force in memory (same reasoning as Katniss D6: a few hundred thousand chunks × 768 ×
  2 B ≈ 300 MB at the extreme; realistic year ≈ 50 k chunks ≈ 75 MB).
- Retrieval: reciprocal rank fusion of BM25 and cosine (k = 60), then filters (project, date range,
  entity types) parsed from the question (A5.2), then recency boost (half-life 90 days) only when the
  question has no date.
- If Katniss isn't available: keyword only; the Ask answer says "(keyword search only)".
- Re-embed everything when Katniss's model changes (`embed_texts` returns `model`; store it per row).

### 1.9 Obsidian layout

```
<vault>/
  Daybook/2026/2026-11-18.md          # one per day; Katniss region + any Maestro region kept as is
  Katniss/
    Home.md                            # dashboard: today, open todos, active features (Bases embeds)
    Projects/<Project>.md              # per project: features, recent activity, people
    Features/<Project>/<feature-slug>.md
    Sessions/2026/11/2026-11-18 1432 claude · <title>.md
    PRs/<repo>/PR 1398 <title>.md      # `#` can't be in a wikilink target
    Meetings/2026/2026-11-18 1500 <title>.md
    People/<Name>.md
    Todos.md                           # generated, grouped by project and due
    Bases/{Todos,Sessions,Features,Meetings,PRs}.base
    Canvas/<Project>.canvas            # mind map
```

- **Frontmatter** on every note: `katniss_id`, `type` (day|project|feature|session|pr|meeting|person),
  `project`, `feature`, `date`, `tools`, `status`, `tags`, plus type-specific keys. Bases query these.
- **Links**: session → `[[Features/<p>/<f>]]`, `[[Projects/<p>]]`, `[[Daybook/…]]`; feature → its
  sessions, PRs, meetings; meeting → people, features mentioned; the graph view becomes the mind map.
- **Canvas** (`.canvas` JSON): project node in the centre, features in a ring (colour by status:
  active/merged/stale), PRs and meetings as small nodes attached; regenerated on feature change; node
  positions persisted (`canvas_layout` table) so the user's manual drags survive regeneration (only
  new nodes get placed).
- **Ownership**: Katniss writes only between `<!-- katniss:begin <section> -->` and
  `<!-- katniss:end <section> -->`. Text outside is the user's and is never touched. If a region's
  content hash differs from what Katniss last wrote (the user edited inside it), Katniss doesn't
  overwrite; it adds an Inbox item "You edited the generated part of X: Keep mine / Regenerate".
- Writes are atomic (write `.tmp` beside, `rename`). Never write while Obsidian Sync conflict files
  (`* (conflicted copy*`, `*.sync-conflict-*`) exist for that note; add an Inbox item instead.
- File names: sanitized (`/\:*?"<>|#^[]` removed), ≤ 120 chars, stable once created (renames tracked by
  `katniss_id`, found by scanning frontmatter at start).
- The vault is optional: with `vault.enabled = false` everything else works.

### 1.10 Privacy model

- Local first: raw transcripts, audio, session files and the DB stay on disk (`0700` dirs, `0600`
  files).
- What goes to Claude: redacted excerpts needed for the task (session prompts/answers, commit
  messages and stats, PR titles/bodies, meeting transcripts). Never: window titles (only per-project time
  totals), screenshots (only file names), file contents of secrets, and clipboard history except the
  entries the voice assistant fetches because the person asked about them (D38, A17.2). One exception for screenshots (D52): a
  screenshot, copied image or file the person asks to attach to a coding-agent thread goes to that thread (A19.3); Katniss's own
  model still sees only its name, kind and time.
- Audio retention: `meetings.keep_audio_days = 14`, then audio is deleted and the transcript kept.
- `katniss forget <entity|project|date-range>` deletes from DB, index, vault regions (asks to confirm).

### 1.11 Voice-controllable by design (D40)

Every feature is built so the voice assistant (A17) can do what the UI does: an op behind every action, a capability entry with a class
and an undo, arguments a person can say, a spoken `said` reply, previews for anything that leaves the machine. The rules (V1–V12), the
review checklist and the inventory format are in `docs/VOICE.md`; the inventory itself is `docs/CAPABILITIES.md`.

---

## A0. Bootstrap and spikes

**Goal:** a repo agents can build in, and measured answers to the risky choices.

### A0.1 Repo

- Cargo workspace (Rust stable, edition 2021), crates:
  - `katniss-core`: config, DB (rusqlite bundled, migrations), models, redaction, project resolution, day logic
  - `katniss-collect`: collectors
  - `katniss-llm`: Anthropic client, prompts, schemas, cost ledger
  - `katniss-index`: chunking, FTS, vectors, retrieval
  - `katniss-vault`: Obsidian writer, regions, Bases, Canvas
  - `katniss-audio`: capture, segments, transcription worker protocol
  - `katniss-panel-link`: Katniss v4 extension client
  - `katnissd`, `katniss` (CLI + `mcp` + `transcribe` subcommands; one binary `katniss` plus `katnissd`)
- Dependencies allowed without asking: `serde`, `serde_json`, `toml`, `rusqlite`, `tokio`, `reqwest`
  (rustls), `zbus` (logind, NetworkManager, secrets), `notify`, `walkdir`, `chrono`, `chrono-tz`, `clap`,
  `thiserror`, `anyhow` (bins only), `tracing`, `regex`, `sha2`, `half`, `base64`, `hound` (WAV),
  `uuid`; approved later: `wayland-client`, `wayland-protocols` (D15). Anything else: ask the human (record in DECISIONS).
- CI: GitHub Actions `cargo fmt --check`, `clippy -D warnings`, `cargo test --workspace`; no
  network in tests (LLM client tested against a local fake server fixture).
- Systemd units in `packaging/`: `katnissd.service`, `katnissd.socket`. PKGBUILD later (A11).

### A0.2 Spike: audio capture (gate for A6)

**Decided 2026-11-19 (D12, human):** restart-and-stitch with two `pw-record` streams, no echo-cancel; the headset
switch and suspend cases get verified on a real call instead of a spike.

Prove with a 30-line Rust program or shell script, record results in PROGRESS:
1. `pw-record --rate 16000 --channels 1 --format s16 -P stream.capture.sink=true -` follows the
   **default sink's monitor** when the default sink changes mid-recording (switch speaker → Bluetooth
   headphones → wired) without restarting the process. If it doesn't, plan B: watch `pw-dump --monitor`
   for `default.audio.sink` changes and restart the system-track recorder, stitching segments.
2. Bluetooth headset switching A2DP → HFP when the meeting app opens the mic: recording continues
   (possibly via a new node); measure the gap.
3. Mic track: `pw-record … --target @DEFAULT_AUDIO_SOURCE@` (verify the syntax on PipeWire 1.6) follows
   default source changes.
4. Echo case: on laptop speakers, capture 2 min of a call; measure how much remote speech appears on
   the mic track (correlation). Try PipeWire `libpipewire-module-echo-cancel` (config snippet in
   `~/.config/pipewire/pipewire.conf.d/`) and capture from its source; compare.
5. Suspend mid-recording: what happens to `pw-record` (does it exit, block, resume?).

### A0.3 Spike: speech recognition (gate for A6)

Test set: 3 real recordings this user provides (one Hindi-heavy, one Hinglish, one English; ≥ 10 min
each) plus hand-corrected reference transcripts (the human corrects a first pass). Candidates:
1. whisper.cpp `large-v3-turbo` (q5_0) built with `-DGGML_VULKAN=1` (reuse the build approach in
   Katniss's `cpp/`), language `auto` and forced `hi`.
2. whisper.cpp `large-v3` q5 (accuracy ceiling).
3. faster-whisper `large-v3-turbo` int8 CPU (what meetnotes uses).
4. A Hinglish fine-tune converted to ggml if one exists and is licensed for use (search Hugging Face
   for "Hindi2Hinglish" Whisper fine-tunes; record license).
5. OpenVINO Whisper on the NPU (if `openvino` packages install cleanly; skip otherwise).

Measure: WER on English, CER on Hindi (Devanagari), WER on romanized output after the Haiku cleanup
pass, real-time factor, peak RAM/VRAM, model load time, whether RAM is fully returned after exit. Gate:
pick the best accuracy with RTF ≤ 0.25 (1 h of audio in ≤ 15 min) on AC. Record as P-D for human
approval. Also test VAD (Silero via whisper.cpp `--vad` or sherpa-onnx) for time saved.
**Decided 2026-11-19 (D13, human):** whisper.cpp large-v3-turbo q5_0 on Vulkan with Silero VAD, RTF 0.23 on a
10-min English clip. The accuracy measurements were deferred by the human (speed now, tune with real use); the
recording used was English, so Hindi/Hinglish quality is unmeasured. Numbers in `PROGRESS.md` (A0.3 entry).

### A0.4 Spike: session sources

For each source, write a throwaway parser over the real data on this machine and confirm the fields
in §0.2 exist: Claude Code JSONL (all config dirs), Codex threads + rollout JSONL, opencode
`session/message/part`, `cursor-agent` chats (identify the format), T3 Code (confirm its sessions are
Claude Code JSONL under the omarchy agents account dir and whether T3 stores thread titles elsewhere in
`~/.t3/userdata`). Record per source: path, format, how to detect "new since watermark", what "user
prompt", "assistant final text", "files edited", "commands run" look like.

### A0.5 Spike: LLM path (subscription + fallback)

One structured-output call to Haiku 5.5 and one streaming citations call to Sonnet 5.5 **through
`claude -p`** (subscription) and one call to Acme LiteLLM `grok-4.7` with a JSON schema. Confirm the
usage endpoint and `claude auth status`. Record exact JSON (envelopes, usage fields, errors when
rate-limited) in `docs/API-NOTES.md`.
**Done 2026-11-19** (`docs/API-NOTES.md`). Still open: the envelope of a genuinely rate-limited call (can't be
induced safely; capture it the first time it happens), and the Rust re-implementation of these calls (A3.1).

### A0 acceptance

Repo builds in CI; the four spike reports in PROGRESS with numbers; P-D decisions for capture and the
speech engine written and approved by the human.

---

## A1. Core

### A1.1 Config (`config.toml`)

```toml
[general]
day_starts_at = "04:00"
timezone = "auto"                 # from /etc/localtime
idle_after_secs = 300             # no keyboard/pointer input for this long = idle (D15); 10..86400

[vault]
enabled = true
path = "~/Documents/Obsidian Vault"
root = "Katniss"
daybook_dir = "Daybook"

[projects]
code_roots = ["~/Projects", "~/Work", "~/.t3/worktrees"]
exclude = []

[sources]
git = true
github = true
claude_code_dirs = "auto"         # or a list
codex = true
opencode = true
cursor = true
screenshots_dir = "~/Pictures"
window_tracking = true
terminal_hook = true

[git]
my_emails = []                    # extra author e-mails that are yours; every repo's/global user.email and GitHub's are added

[llm]
enabled = false                         # master switch for background LLM work; the human turns it on (A3)
claude_config_dir = "~/.local/state/omarchy/agents/accounts/claude/personal"   # which subscription account (D17)
bulk_max_utilization = 0.60
fallback_at_utilization = 0.90
[llm.models]
bulk = "haiku"
synth = "sonnet"
[llm.fallback]
enabled = true
opencode_provider = "acme-litellm"
model = "grok-4.7"

[meetings]
keep_audio_days = 14
record_mic = true
auto_detect = "ask"               # "ask" | "auto" | "off" (D23: no calendar)
language = "auto"                 # whisper hint
model = "~/.local/share/katniss/models/ggml-large-v3-turbo-q5_0.bin"   # D13
vad_model = "~/.local/share/katniss/models/ggml-silero-v5.1.2.bin"
output_script = "roman"           # "roman" | "devanagari" | "as-spoken"

[backfill]
days = 120                         # D17

[worklog]
idle_stop_minutes = 15             # D22: a running timer stops at the last input after this long away (0 = never)
```

Validation errors make `katnissd` refuse to start with a clear message (and `katniss doctor`
explains).

### A1.2 Database (`katniss.sqlite`, WAL, `PRAGMA foreign_keys=ON`)

Migrations numbered in `crates/katniss-core/migrations/NNN_name.sql`, applied in a transaction, with
`schema_version` in `meta`. Initial schema:

```sql
CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT);
CREATE TABLE projects(id INTEGER PRIMARY KEY, key TEXT UNIQUE NOT NULL, name TEXT NOT NULL,
  excluded INTEGER NOT NULL DEFAULT 0, created_at INTEGER NOT NULL);
CREATE TABLE repos(path TEXT PRIMARY KEY, common_dir TEXT NOT NULL, project_id INTEGER REFERENCES projects,
  last_seen INTEGER);
CREATE TABLE watermarks(source TEXT, scope TEXT, value TEXT, updated_at INTEGER, PRIMARY KEY(source, scope));
CREATE TABLE events(id INTEGER PRIMARY KEY, ts INTEGER NOT NULL, day TEXT NOT NULL, kind TEXT NOT NULL,
  source TEXT NOT NULL, source_ref TEXT NOT NULL, project_id INTEGER REFERENCES projects,
  feature_id INTEGER REFERENCES features, payload TEXT NOT NULL, UNIQUE(source, source_ref));
  -- kinds: commit, push, branch_create, pr_open, pr_update, pr_merge, pr_close, pr_review, pr_comment,
  -- session, meeting, todo, screenshot, terminal_fail, day_close
CREATE INDEX events_day ON events(day); CREATE INDEX events_project_ts ON events(project_id, ts);
CREATE TABLE commits(sha TEXT PRIMARY KEY, patch_id TEXT, project_id INTEGER, repo_path TEXT, author_email TEXT,
  ts INTEGER, subject TEXT, body TEXT, files INTEGER, insertions INTEGER, deletions INTEGER, branches TEXT,
  coauthors TEXT, by_agent INTEGER NOT NULL DEFAULT 0, superseded_by TEXT);
CREATE INDEX commits_patch ON commits(patch_id);
CREATE TABLE prs(id TEXT PRIMARY KEY /* host/owner/repo#n */, project_id INTEGER, number INTEGER, title TEXT,
  body TEXT, state TEXT, author TEXT, branch TEXT, base TEXT, created_at INTEGER, merged_at INTEGER,
  closed_at INTEGER, url TEXT, additions INTEGER, deletions INTEGER, review_state TEXT, updated_at INTEGER);
CREATE TABLE sessions(id TEXT PRIMARY KEY /* tool:native-id */, tool TEXT, account TEXT, cwd TEXT,
  project_id INTEGER, branch TEXT, title TEXT, started_at INTEGER, last_at INTEGER, turns INTEGER,
  tokens INTEGER, transcript_ref TEXT, settled INTEGER NOT NULL DEFAULT 0, summary TEXT /* JSON */,
  summarized_turns INTEGER NOT NULL DEFAULT 0, feature_id INTEGER);
CREATE TABLE features(id INTEGER PRIMARY KEY, project_id INTEGER NOT NULL, slug TEXT NOT NULL, title TEXT,
  status TEXT /* active|merged|stale|abandoned */, summary TEXT, branches TEXT, first_ts INTEGER,
  last_ts INTEGER, note_path TEXT, UNIQUE(project_id, slug));
CREATE TABLE meetings(id TEXT PRIMARY KEY, title TEXT, started_at INTEGER, ended_at INTEGER,
  calendar_event_id TEXT, attendees TEXT, platform TEXT, state TEXT, audio_dir TEXT, language TEXT,
  notes TEXT /* JSON */, note_path TEXT, error TEXT);
CREATE TABLE segments(id INTEGER PRIMARY KEY, meeting_id TEXT REFERENCES meetings ON DELETE CASCADE,
  track TEXT /* me|them */, start_ms INTEGER, end_ms INTEGER, speaker TEXT, raw TEXT, clean TEXT);
CREATE TABLE speakers(id INTEGER PRIMARY KEY, name TEXT, voiceprint BLOB, samples INTEGER, updated_at INTEGER);
CREATE TABLE people(id INTEGER PRIMARY KEY, name TEXT, emails TEXT, handles TEXT, note_path TEXT);
CREATE TABLE todos(id INTEGER PRIMARY KEY, text TEXT NOT NULL, owner TEXT /* me|<person> */,
  status TEXT /* open|waiting|done|dropped */, due TEXT, project_id INTEGER, source_kind TEXT, source_id TEXT,
  source_ms INTEGER, created_at INTEGER, updated_at INTEGER, done_at INTEGER, dedupe_of INTEGER,
  snoozed_until INTEGER);
CREATE TABLE chunks(id INTEGER PRIMARY KEY, entity_type TEXT, entity_id TEXT, project_id INTEGER, ts INTEGER,
  title TEXT, text TEXT, hash TEXT, embed_model TEXT);
CREATE VIRTUAL TABLE chunks_fts USING fts5(title, text, content='chunks', content_rowid='id',
  tokenize='unicode61 remove_diacritics 2');
CREATE TABLE chunk_vecs(chunk_id INTEGER PRIMARY KEY REFERENCES chunks ON DELETE CASCADE, vec BLOB);
CREATE TABLE days(day TEXT PRIMARY KEY, state TEXT, draft_at INTEGER, closed_at INTEGER, amended_at INTEGER,
  daybook_hash TEXT, standup TEXT);
CREATE TABLE jobs(...);                         -- §1.4
CREATE TABLE llm_usage(id INTEGER PRIMARY KEY, ts INTEGER, purpose TEXT, model TEXT, input INTEGER,
  output INTEGER, provider TEXT /* claude|litellm */, duration_ms INTEGER, utilization REAL, ok INTEGER);
CREATE TABLE inbox(id INTEGER PRIMARY KEY, kind TEXT, key TEXT UNIQUE, title TEXT, body TEXT, actions TEXT,
  state TEXT /* open|done|dismissed */, created_at INTEGER, resolved_at INTEGER);
CREATE TABLE window_spans(id INTEGER PRIMARY KEY, start INTEGER, end INTEGER, app TEXT, project_id INTEGER,
  idle INTEGER NOT NULL DEFAULT 0);
CREATE TABLE glossary(term TEXT PRIMARY KEY, kind TEXT /* person|project|product|jargon */, aliases TEXT);
CREATE TABLE vault_files(katniss_id TEXT PRIMARY KEY, path TEXT, region_hashes TEXT, written_at INTEGER);
CREATE TABLE canvas_layout(project_id INTEGER, node_id TEXT, x INTEGER, y INTEGER, PRIMARY KEY(project_id,node_id));
```

### A1.3 Scheduler and system signals

- `zbus` subscriptions: logind `PrepareForSleep`, session `Lock`/`Unlock`, `IdleHint` (logind's
  `IdleHint` needs an idle source; Hyprland doesn't set it without hypridle, so implement idle with the
  Wayland `ext-idle-notify-v1` protocol from a tiny helper thread using `wayland-client` +
  `wayland-protocols` (feature `staging`). **Decided: D15** (human, 2026-11-19)). **Built (A1, `idle.rs`):** one
  input-idle notification (version 2, so a playing video or call doesn't count as activity) at `general.idle_after_secs`;
  longer thresholds ("idle ≥ 20 min") are `idle_for()` against the recorded start. The service sees the compositor only if
  `WAYLAND_DISPLAY` is in the systemd user manager's environment when it starts (it is on this machine); when it isn't, or the
  protocol is missing, `status` and `doctor` say why and the daemon carries on (jobs that need idle treat unknown as not idle).
- UPower over D-Bus for `OnBattery` and battery percentage.
- Inhibitor: take a `delay` lock for `sleep`; release after flush.
- Timers: tokio intervals computed from `CLOCK_BOOTTIME`-safe instants; after resume, recompute.
- Triggers emit internal events (`Woke`, `Unlocked`, `IdleStart`, `IdleEnd`, `PowerChanged`,
  `NetworkUp`) that the day-close logic (§1.3) and job runner consume.

### A1.4 Socket API (`katnissd.sock`)

| Op | Params | Result |
|---|---|---|
| `hello` | `{protocol:1, client}` | `{daemon, capabilities}` |
| `status` | — | collectors with last run/errors, queue depth, today's cost, current meeting state, day state |
| `search` | `{q, project?, since?, until?, types?, limit}` | `{hits:[{chunk, entity, score}]}` |
| `ask` | `{q, stream:true}` | stream `{delta}` events then `{done, citations}` |
| `entity` | `{type, id}` | full entity JSON |
| `todo_list/add/update` | … | … |
| `meeting_start` | `{title?, calendar_event_id?}` | `{meeting_id}` |
| `meeting_stop` | `{discard?:bool}` | `{}` |
| `meeting_state` | — | `{state, started_at, levels:{me, them}}` |
| `subscribe` | `{topics:["meeting","status","inbox"]}` | events |
| `inbox_list/act` | … | … |
| `day_close` | `{day?}` | `{}` |
| `ingest` | `{kind:"terminal_fail"|"note"|"agent_notify", payload}` | from shell hooks, Claude Code hooks |

### A1.5 CLI

`katniss status | doctor | search <q> | ask <q> | day close [date] | daybook [date] --print |
standup [date] | todo [add|done|list] | meeting [start|stop|list|retry <id>] | jobs [list|retry|cancel] |
projects [list|rename|exclude] | backfill [--days N] [--dry-run] | usage | forget … | config check |
llm test` (one tiny call on each provider). Every command supports `--json`.

`doctor` checks: daemon reachable, DB integrity (`PRAGMA quick_check`), Claude Code logged in for the configured config dir, subscription utilization readable, LiteLLM fallback reachable (`GET /v1/models`), each collector's last success and error, vault path writable, Katniss reachable
and protocol ≥ 4, whisper model present, PipeWire reachable, disk free ≥ 2 GB.

### A1.6 Redaction module

As §1.6. Copy Katniss's fixture corpus into `crates/katniss-core/tests/fixtures/sensitive/` and add
session/code cases.

**Built 2026-11-19 (A1):** socket ops `hello`, `status`, `jobs_list`, `jobs_retry`, `jobs_cancel`; CLI `status`, `doctor`,
`config check|path`, `jobs list|retry|cancel`. The other ops and commands above arrive with the phase that owns their
data (search/ask A3–A5, todo A7, meeting A6, inbox/subscribe A5, day_close A4, ingest A8, projects/backfill A2,
usage/llm test A3). Idle detection (D15, approved) is still to build.

### A1 acceptance

Unit tests for config, migrations (0 → latest on an empty DB and on a fixture DB), project key
normalization (20 URL forms), day boundary (DST-less IST plus a DST zone test), job queue (dedupe,
backoff, conditions, crash recovery: kill -9 mid-job then restart → job requeued), redaction gate.
`katnissd` runs under systemd; `katniss status` and `doctor` work; a simulated suspend (send the
D-Bus signal on a test bus) flushes within 1 s.

---

## A2. Collectors

Every collector is incremental (watermarks), idempotent (`UNIQUE(source, source_ref)`), and survives
format changes: a parse failure on a record logs it, skips the record, increments
`collector_errors`, and if > 20 % of a run fails, posts an Inbox item "opencode collector can't read
the new format (v1.x). Katniss needs an update." Never crash the daemon.

### A2.1 Git (no hooks)

**Why no hooks:** a global `core.hooksPath` replaces every repo's `.git/hooks`, and repos using husky or
lefthook set their own `core.hooksPath`, which overrides the global one. Reflogs see everything regardless.

- Discover repos under `code_roots` (depth ≤ 4, skip `node_modules`, `target`, `.venv`, `vendor`):
  dirs containing `.git` (dir or file for worktrees). Rescan every 6 h and on inotify `create` of a
  `.git` in a root.
- Watch with inotify: `<common_dir>/logs/HEAD`, `<common_dir>/logs/refs/heads/`,
  `<common_dir>/logs/refs/remotes/`, and for worktrees `<common_dir>/worktrees/*/logs/HEAD`.
  Debounce 2 s per repo.
- On change: read new reflog lines since the watermark (byte offset per reflog file; reset if file
  shrank). Line format: `<old> <new> <name> <email> <ts> <tz>\t<message>`.
  - `commit:`/`commit (amend):`/`commit (merge):`/`cherry-pick:`/`revert:` → commit event for `<new>`.
  - `rebase (finish)`/`rebase (pick)` → commits rewritten; resolve by `patch_id`.
  - `update by push` on `refs/remotes/<r>/<branch>` → **push** event with the range `<old>..<new>`.
  - `branch: Created from` → branch_create.
- For each new commit: `git show -s --format=%H%x00%ae%x00%at%x00%s%x00%b%x00%(trailers:key=Co-authored-by,valueonly,separator=%x1f) <sha>`
  plus `git show --numstat --format= <sha>` for stats, `git patch-id --stable` for `patch_id`.
  Only commits whose author email is in `config.git.my_emails` (auto-filled from every repo's
  `user.email` + `gh api user/emails`) count as mine.
- `by_agent = 1` when a co-author trailer names a known agent (Claude, Codex, Cursor, opencode). It's
  still the user's work; the Daybook can say "with Claude".
- **Rewrites:** same `patch_id` as an earlier commit → `superseded_by` set on the old one; reports count
  the change once.
- Sweep (catch-up): on start, on wake, and every 15 min: `git log --all --since=<watermark> --author=<emails>`
  per repo to catch anything inotify missed (e.g., repo cloned while the daemon was down).
- Uncommitted work at day close: `git status --porcelain=v2` + `git diff --stat` per repo touched today →
  "In progress" lines in the Daybook (never content).

### A2.2 GitHub

- `gh api graphql` every 5 min while online and the user isn't idle for > 30 min (else every 30 min):
  `search(query:"author:@me updated:>=<since>", type:ISSUE)` for PRs, plus
  `reviewed-by:@me updated:>=<since>` and `review-requested:@me state:open`.
- Store/refresh `prs`; emit events for state changes (open, merge, close), my reviews and comments.
- Link PR → project via the repo URL; PR ↔ commits via branch name and `gh pr view --json commits`
  (on merge only, to save calls).
- Rate limit: read `x-ratelimit-remaining`; back off under 200.
- `gh` missing or unauthenticated: collector disabled, doctor says how to fix.

### A2.3 Claude Code (and T3 Code, which uses it)

- Config dirs: `auto` = `~/.claude`, `~/.claude_*`, `~/.local/state/omarchy/agents/accounts/*/*`
  that contain `projects/`, plus `$CLAUDE_CONFIG_DIR` if set. `account` = the dir's label.
- Watch `projects/*/` (inotify), read new JSONL lines from the byte watermark per file (key: real path + inode + offset; dedupe
  by record `uuid`). Resolve symlinks first: the omarchy account dir points at the same `projects/`. The first line of a file is
  often `custom-title`/`mode`/`last-prompt`, not a message. Record shapes, prompt/final-answer rules, `pr-link` and `ai-title`/`custom-title`
  records: `docs/SOURCES.md`.
- Per session (file = session uuid): `cwd` (from records), git branch (records carry `gitBranch`), start/last ts,
  user prompts (role user, text content, not tool results), assistant text (final text blocks),
  tools used (`Edit`/`Write`/`MultiEdit`/`NotebookEdit` file paths → files touched; `Bash` commands
  (first 200 chars) with `git commit`/`git push`/test commands flagged), token usage totals, model.
- Ignore: thinking blocks, tool results bodies (except exit codes), system reminders, subagent
  internals (summarize subagent sessions into their parent when linkable via `parentUuid`/sidechain flags).
- `settled` after 30 min with no new lines.
- T3 Code: its Claude threads are the same JSONL (`entrypoint:"t3-code"`). Read `~/.t3/userdata/statev2.sqlite` read-only for titles,
  project and PR links, joined via `orchestration_v2_projection_provider_threads.payload_json → $.nativeThreadRef.nativeId`. T3's
  Cursor and opencode threads are also read from there when the native store lacks them.
- Claude Code prunes sessions after 30 days (`cleanupPeriodDays`): collect continuously; changing that setting needs the human's OK.

### A2.4 Codex

- **No Codex sessions exist on this machine (A0.4); build from the schema with a synthetic fixture, mark unverified.**
- Read `~/.codex/state_5.sqlite` (open read-only with `?mode=ro&immutable=0`, copy to a temp file if
  locked) `threads` where `updated_at_ms > watermark`; then parse the `rollout_path` JSONL for prompts,
  final answers, file edits (apply_patch), commands.
- Use `git_origin_url` for the project directly when present.
- Schema drift: check columns with `PRAGMA table_info`; if the table is renamed (`state_6.sqlite`), glob
  `state_*.sqlite` and pick the highest.

### A2.5 opencode

- `~/.local/share/opencode/opencode.db` (read-only, copy-on-lock): **`session_v2`** rows by `time_updated` (epoch ms), then
  `session_message` (`type` user/assistant/compaction…, JSON `data`; assistant `content[]` has `text`, `reasoning`, `tool{name,state}`)
  for text and tool calls (`edit`, `write`, `bash`, `shell`, `execute`); use `summary_additions/deletions/files` when present.
  v1 tables are a subset: ignore. `parent_id` marks subagent sessions.

### A2.6 Cursor

- `cursor-agent` chats (A0.4): `meta.json` + `store.db` (`meta.value` is hex JSON; never read `blobEncryptionKey`; JSON blobs
  `{role,content}` are readable, the binary tree is not decoded, so sessions are marked `partial`). Nothing written since 2026-09-28,
  so this is low priority. Cursor IDE composer data from
  `~/.config/Cursor/User/globalStorage/state.vscdb` (`cursorDiskKV` keys `composerData:*`) when present;
  the IDE dir is empty today, so implement only if A0.4 finds data, else leave a stub that reports "no
  data" in doctor.

### A2.7 Screenshots

- inotify on `screenshots_dir` for new image files; event with path, ts, and the active window
  (A9.4) at that moment; attach to the session or meeting running at that time (A3.3). Never upload
  pixels.

### A2.8 Backfill

- `katniss backfill --days 120 --dry-run`: counts commits, PRs, sessions, estimates tokens and cost
  calls, and expected duration under the usage guard, and prints a table.
- Without `--dry-run`: asks for confirmation in the CLI; from Katniss's Inbox: "Import 120 days of
  history: 1 600 commits, 400 sessions, ≈ 80 Claude calls over idle time. Import / Not now".
- Runs as low-priority bulk jobs under the usage guard (§1.7); applies results as they come; resumable.
- Days older than today are closed in order once their data is in; their Daybooks are written only if
  `backfill.daybooks = true` (default true for days without an existing Maestro Daybook; never
  overwrite a Maestro region).

### A2 acceptance

Against fixtures copied (and redacted) from this machine: each collector parses its fixture; incremental
runs produce no duplicates; a reflog with a rebase yields one logical change; a shrunk JSONL resets the
watermark; schema drift test (rename a column in the fixture) → Inbox item, no crash. Live: a commit,
a push, a PR, one session in each tool appear in `katniss status --json` within 1 min (5 min for PRs).


**Built 2026-11-20 (A2, branch `a2-collectors`).** What exists and where it differs from the text above (real data wins):

- **Job runner** (`katnissd/src/runner.rs`): lanes with capacities llm 3 / cpu 1 / io 1; a job starts when its `needs` hold; nothing
  starts while `sleeping` (or after a stop at shutdown); a job interrupted by sleep is released without costing an attempt; handlers
  only claim the kinds they run (`claim_where`). The first job kind is `collect`: one permanent row per collector
  (`collect:<name>`) that reschedules itself (`jobs::reschedule`), so after a suspend every overdue collector is due at once.
  Shutdown stops the runner and waits (≤ 5 s) before the final checkpoint.
- **Polling, not inotify.** Collectors run every 30 s (git, Claude Code + T3), 60 s (opencode, screenshots), 120 s (Codex), 300 s
  (Cursor, GitHub). Reflogs are read by byte offset, so a run with nothing new is a few `stat` calls; the "within 1 minute"
  acceptance holds without watching. `notify` can replace the timer later without touching the parsers.
- **First-run window.** A collector's first run imports the last 7 days (`INITIAL_DAYS`); `katniss backfill` will pass `backfill.days`.
  The exceptions are Claude Code and T3: Claude prunes sessions after 30 days, so they are imported in full the moment they exist.
- **Git:** reflogs of `HEAD` (main tree and each worktree), `refs/heads/**` (branch names and `branch_create`) and `refs/remotes/**`
  (`update by push`), plus a 15-min `git log --all` sweep. Rewrites: same `patch-id` (newest committer time wins) or `commit (amend)`
  sets `commits.superseded_by`, so a rebase counts once. `commits.committed_at` is new (migration 002). Caveat: `git log --since`
  stops at the first commit older than the cutoff, so the sweep can miss commits behind an old-dated HEAD; the reflogs don't.
- **Claude Code + T3:** per-file watermark `(inode, byte offset)`; tokens are summed per file (main + each subagent) in
  `sessions.meta.tokens_by_file`; prompts/answers go to `session_turns` (redacted, 2 000/3 000 chars); sessions in Katniss's own
  `llm-runs` cwd are skipped; a deleted worktree's session falls back to the `repos` table, then to its `pr-link` repository. T3 adds
  title/branch/PRs/deleted to Claude sessions and builds `t3:<thread>` sessions only when the thread's native session is absent
  (Claude: pruned) and not merely uncollected (opencode/Cursor files that exist).
- **opencode** v2, **Cursor** (JSON blobs only, `partial = 1`, `blobEncryptionKey` never extracted), **Codex** (schema only,
  rollout shape unverified, doctor/status say so), **screenshots** (names only), **GitHub** via `gh` (PRs, my reviews/comments;
  merged PRs get their commit list a few per run; missing/unauthenticated `gh` is a note with the fix, not an error).
- **Errors:** a bad record is skipped and counted; a run where > 20 % of ≥ 5 records fail posts the Inbox item "…can't read the new
  format" (cleared by a clean run). The first failures are kept in `collector_runs.last_samples`.
- **Network:** `online` now means NetworkManager state ≥ 60 (CONNECTED_SITE). On this machine NM's connectivity check says `limited`
  although GitHub is reachable, so ≥ 70 left every network job waiting forever.
- **Schema (migration 002):** `collector_runs`, `sessions.partial`, `sessions.meta`, `session_turns`, `commits.committed_at`.
- **CLI/socket:** `projects_list|rename|exclude` (exclusion stops collection; earlier data stays until `katniss forget`), `status`
  gains `collectors`, `events_today`; `katniss backfill [--days N] [--dry-run]` counts from the sources read-only and estimates
  `claude -p` calls (sessions ÷ 10 + (commits + PRs) ÷ 40, Haiku) plus the Sonnet Daybook calls A4 may add. The real import refuses
  until A3 provides the summary jobs.

---

## A3. Understanding

### A3.1 LLM client (`katniss-llm`)

Request builder (model, system blocks with cache_control, messages, output_config, stream), response
parser (content blocks, `stop_reason`, usage, citations), SSE streaming parser, retry policy (§1.7),
budget check before sending, usage recording. A local fake server (`tests/fake_anthropic.rs`) replays
recorded responses for tests.

### A3.2 Session summaries

Input (redacted): tool, project, branch, start/end, the user's prompts (each ≤ 2 000 chars, ≤ 40 of
them, the first and last always kept), the assistant's last 3 final texts (≤ 3 000 chars each), files
touched (paths), commands flagged, commits made during the session window in that repo (subjects).

Output schema:

```json
{"title":"string ≤ 80", "goal":"string", "outcome":"done|partial|abandoned|exploration",
 "what_changed":["string"], "decisions":["string"], "follow_ups":["string"],
 "files":["path"], "feature_hint":"string ≤ 60", "project_hint":"string|null",
 "people":["name"], "tickets":["ABC-123"]}
```

Incremental: summarize when settled; if the session resumes later and grows by ≥ 10 turns, re-summarize
with the previous summary as context (key includes `summarized_turns`).

### A3.3 Attachments by time

Screenshots, commits, and terminal failures that fall inside a session's active window in the same
project attach to it (`events.payload.attached_to`). Meetings attach to features they mention (A6.8).

### A3.4 Features (grouping)

Deterministic first:
1. Same branch name (not `main`/`master`/`develop`/`staging`) in a project → same feature.
2. A PR's branch → its feature; commits in the PR → that feature.
3. Ticket keys (`AD-1483`) shared → same feature.

Then Haiku for the rest (sessions on `main`, Unfiled sessions): given the item summary and the project's
features active in the last 30 days (`id, title, summary ≤ 300 chars`), return
`{"feature_id": int|null, "new_feature": {"slug","title"}|null, "confidence": 0-1}`. Confidence < 0.6 →
Inbox "Is this part of <feature>? Yes / New feature / Skip".

Feature lifecycle: `active` → `merged` (its PR merged and 7 days quiet) → or `stale` (30 days quiet,
unmerged) → `abandoned` (user marks). Feature summaries regenerate (Sonnet) when ≥ 3 new items arrive or at
day close if anything changed; the note shows a timeline (date: session/commit/PR/meeting lines).

Unfiled re-filing: if a session summary's `project_hint` matches a project name with confidence, move it.

### A3.5 Indexing

After each entity write/update: chunk (§1.8), FTS insert, enqueue `embed` job (batches of 64 via Katniss).
Deleting an entity cascades chunks.

### A3 acceptance

Golden tests: 10 recorded sessions → summaries validated against schema (fake server). Feature grouping
on a fixture month of this user's real activity (redacted) — a human labels the expected grouping for
20 items; ≥ 85 % agree. `katniss search "mandate"` returns the AD-1483 work (fixture). Cost of a typical
day measured and recorded in PROGRESS (target: bulk work ≤ 5 % of the 5-hour window on a normal day).

**Built 2026-11-23 (A3, branch `a3-llm`), and where it differs from the text above:**

- **`katniss-llm`** drives `claude -p` as `docs/API-NOTES.md` §1 says, with `--output-format stream-json --verbose` for every call (the
  `rate_limit_event` comes with the answer; the result line is keyed on `is_error`). No Anthropic request builder exists: the
  "Anthropic client" wording above predates D5. A hand-written JSON-Schema subset validator (`schema.rs`) re-checks every answer; one retry
  on a validation failure. `ANTHROPIC_API_KEY`/`ANTHROPIC_AUTH_TOKEN` are removed from the child's environment. The system prompt is a file
  named by its hash in `llm-runs/`, the same directory the process runs in.
- **Usage guard** (`usage.rs`): both signals, normalised to fractions, cached 60 s; the §1.7 table is one pure function (`route`) with a test
  per cell. A refused call counts as a full window for the rest of that call. Bulk work waits until the binding window resets (re-checked at
  least every 30 min) and goes to LiteLLM after 12 h of being blocked (`meta` key `llm.bulk_waiting_since`).
- **LiteLLM fallback** (`litellm.rs`): address and key resolved from `opencode.json` on every call (`{file:}`/`{env:}`), strict `json_schema`
  first, `json_object` + schema in the prompt on a 400. `Endpoint`'s `Debug` hides the key.
- **Jobs:** `understand:sessions` (LLM lane, needs network) summarises ten sessions per call, then files the sessions features didn't place;
  it exists **only while `llm.enabled = true`** (new config key, default `false`), so a fresh install makes no LLM calls. `index:sync` (I/O
  lane, every 30 s) runs feature grouping and then the index. Both are permanent self-rescheduling rows like `collect:*`.
- **Summaries** (`summarize.rs`): input exactly as A3.2 lists, refs `s1..s10` echoed back; a session the model skips stays pending, an answer
  naming none of them fails the job. A resumed session is summarised again at +10 prompts (`summarized_turns`). `project_hint` files an
  unfiled session only when it names exactly one non-excluded project (case-insensitive).
- **Features** (`features.rs`, deterministic): union-find over branch names and ticket keys per project; ticket prefixes are *learned* from
  capitals in the data (≥ 2 occurrences, deny-list for `UTF`, `SHA`, …), so `phase-11-ux` is a branch and `fix/ad-1854-…` carries `AD-1854`.
  Identity by branches then slug, merges keep the lowest id, `abandoned` is never overwritten, `merged` = merged PR + 7 days quiet, `stale` =
  30 days quiet without one. **`group.rs`** is the Haiku part for the rest (per project, existing features of the last 30 days in the
  prompt); confidence < 0.6 assigns nothing and posts the Inbox item `feature_guess:<session>`; each session is asked once (`meta.grouped`).
  Haiku-made features have no branches, so their status stays `active` (not recomputed yet).
- **Index** (`katniss-index`): sessions (summary fields + first five prompts + last answer), commits, PRs → ≤ 1 200-char chunks with 150 of
  overlap, redacted first, one entity hash per chunk set, so a run with nothing new writes nothing. Search: every word as an FTS5 prefix
  (AND, then OR), BM25 with the title weighted 4×, one hit per entity, filters project/date/kind. **Not done: vectors** (`embed` job, needs
  Katniss's `embed_texts`, so A5); `katniss search` says "keyword search only".
- **CLI:** `katniss usage [--days N]` (utilization, where each class of call would go, pending summary/grouping calls, what was sent),
  `katniss search`, `katniss features`, `doctor`'s `utilization` check is live.
- **Not done:** the real `katniss backfill` (it must make collectors import `backfill.days` of history, which needs a socket op; it still
  refuses without `--dry-run`); the 20-item human-labelled grouping check and the cost-of-a-typical-day measurement (both need the real run).


---

## A4. Vault and Daybook

### A4.1 Writer

Implements §1.9: regions, atomic writes, hash checks, renames, conflict detection, Bases files, Canvas.
Templates are Rust functions (no template engine) producing Markdown; one module per note type.

### A4.2 Note contents

- **Session**: frontmatter; title; one-line outcome; Goal; What changed (bullets with file links as
  code spans); Decisions; Follow-ups; Commits (short SHA + subject, linked to GitHub when a remote exists);
  Screenshots (Obsidian embeds `![[…]]` only if the file is inside the vault, else a `file://` link);
  links to Feature, Project, Daybook.
- **Feature**: status badge; summary; timeline; PRs; sessions; meetings; open follow-ups and todos.
- **PR**: title, state, branch → base, stats, review state, linked feature, my review comments (my own
  text only).
- **Project**: active features (Base embed filtered by project), recent days, people, stats (commits
  this week, sessions this week).
- **Person**: meetings with them, todos waiting on them, PRs they reviewed for me.
- **Home**: today at a glance, open todos (Base), active features (Base), recent meetings.

### A4.3 Daybook

Path `Daybook/YYYY/YYYY-MM-DD.md`. If the file exists with a Maestro region, keep it and add the
Katniss region below. Content (Sonnet, from the day's structured data; every claim carries a link or SHA):

```markdown
<!-- katniss:begin daybook -->
## Summary
- 3–5 bullets: the most important outcomes.
## What moved
### <Project>
- **<Feature>** — what changed (`7427a909`, [#1398](…)), with <tool> sessions [[…]]
## Meetings
- 15:00 Weekly sync — 3 decisions, 4 action items → [[Meetings/…]]
## Decisions
## Open loops
- Uncommitted: acme-platform (4 files on `t3/metrix-v3-migration`)
- Waiting on: Ronan — revised mapping (from Weekly sync)
## Time
- acme-platform 5h 10m · digup-linux 1h 40m · meetings 1h 30m   (A9.4; omitted if tracking is off)
## Standup
**Yesterday:** … **Today:** … **Blockers:** …
<!-- katniss:end daybook -->
```

**Depth rules (the Maestro Daybook was too short to understand; don't repeat that):**
- Write for the user reading it **three months later with no memory of the day**. Every feature
  entry answers: *what problem* (one or two sentences of context: why this work exists), *what was
  done* (concrete changes: endpoints, tables, flags, files, behaviour before → after), *how* (the
  approach and any notable technique or trade-off), *state* (done / in review / blocked, and on which
  branch or PR), and *what's next*.
- Name things exactly: function names, file paths, config keys, ticket keys, customer/account
  identifiers that appear in the evidence (already redacted of secrets), numbers (counts, amounts,
  durations).
- Decisions include the **reason** and the **rejected alternative** when the evidence has them.
- No length cap. A typical working day with 4–6 sessions should land around 800–2 000 words; a
  quiet day can be short. Never compress several features into one bullet.
- Each feature entry links to its Feature note, sessions, PRs and commits, so the reader can go one
  level deeper; the Daybook is the readable story, the notes hold the full detail.
- The generator is tested against this rubric (A4 acceptance): a human rates 3 generated days on
  "could I understand what happened without opening anything else?"; all 3 must pass.

Layout per project in "What moved":

```markdown
### acme-platform
#### Metrix v3 migration · in review ([#1398](…))
**Why:** Metrix's v2 API is being retired; deliveries must move to v3 before …
**What changed:** …
**How:** …
**State / next:** …
Evidence: [[Sessions/…]] · `7427a909` · `dc8724b2`
```

Standup "Today" comes from open follow-ups, todos due, and today's calendar. The standup text is also
stored in `days.standup` for the Island's **Copy standup** button and `katniss standup`.

### A4.4 Day-close pipeline

`day_close(day)`: sweep collectors → wait/settle sessions (summarize the unsettled ones up to the day end)
→ feature updates → meetings check → Daybook generation → vault write → index → Island + Inbox. Each
step is a job keyed by day; re-running is safe.

### A4.6 Retire the Maestro Daybook

After the A4 acceptance passes and the human has read a week of Katniss Daybooks: ask, then remove
`~/.config/systemd/user/maestro-daybook.{service,timer}` (`systemctl --user disable --now` first; it's
already disabled and its `ExecStart` points at a stale AppImage mount). Existing Maestro regions in old
Daybook files stay untouched. Removing the Maestro app or repo itself is the human's call.

### A4 acceptance

On a fixture day, the generated vault matches golden files (normalized for timestamps). Manual: edit text
outside a region and regenerate → user text intact; edit inside → Inbox item, no overwrite. Laptop
scenario test (scripted): set the clock past the boundary with the daemon suspended (simulate
`PrepareForSleep`), resume → yesterday closes within 90 s with network, or when the network returns.


**Built 2026-11-23 (A4, branch `a4-vault`), and where it differs from the text above:**
`katniss-vault` has the writer (regions, atomic writes, edit detection, id-based rename tracking, sync-conflict stop, name
clashes become `name (2).md`, redaction on every write), the note renderers (Home, Project, Feature, Session, PR), Bases, Canvas
(positions kept in `canvas_layout`, read back from the file before each rewrite), the Daybook module and the sync that writes it all.
Differences: PR notes are named `PR 1398 <title>` (a `#` can't appear in a wikilink target); no template engine and no model for the
non-Daybook notes (their wording is the A3 summaries'); project folders get `(owner-repo)` appended when two projects share a name.
The Daybook model answers in JSON whose every claim carries references (`S1` session, `C3` commit, `R2` PR, `F1` feature) that the
input defined; unknown references are dropped and the Markdown is rendered in Rust, so every link points at something that exists.
A session belongs to the day it started; one picked up on a later day is a stub ("RESUMED") there, so a Daybook never retells old work.
Day close (`dayclose` job): past days oldest first, one Sonnet call each; evening draft (after 18:00, idle 20 min, AC or ≥ 40 %);
amend of a closed day when its evidence changed (≥ 30 min after close, hourly at most); only days from `dayclose.auto_from`
(3 days back at first start) close on their own, older ones with `katniss day close DATE`, so a backfill never spends Sonnet unasked.
Wake, unlock and network-up bring the sweep forward. `katniss day close|list`, `katniss standup`. Tests: golden vault files for the
fixture (`UPDATE_GOLDEN=1` rewrites them), Maestro-region preservation, user edit → Inbox, and a daemon test where the lid opens and
yesterday's Daybook is written (≈ 0.2 s with a fake `claude`; the budget is 90 s).

---

## A5. Katniss integration (Katniss Phase 12 is done: protocol v4)

Katniss connects to Katniss as extension `katniss` (managed: `~/.config/katniss-panel/extensions/katniss.toml`
with `exec = ["katniss", "panel-ext"]` and `autostart = true`, written by `katniss setup katniss-panel` after asking).
Wire facts from `EXTENSIONS.md` that the rest of this section relies on: `hello` with `protocol:4,
client:"extension"`, then `ext_register`; the envelope's `id` is Katniss's request id, so **the extension's own id
field is `ext`** (`[a-z0-9][a-z0-9.-]{2,63}`); `ext_query` answers are `ext_rows` that **append** (the last carries
`done:true`, later answers add rows), whereas `ext_view_rows` **replaces** the whole list (`status` is the footer text); a
text preview is fed by `ext_text` deltas; rows carry at most 12 actions with `keys` from a fixed set; and everything Katniss
registered vanishes the moment the connection closes (that is the "killing `katnissd` removes everything" acceptance).

### A5.1 Registrations

| Kind | Id | What the user sees |
|---|---|---|
| Source | `ask`, prefix `?` | `? when did I build the clipboard grid` → streamed answer with citations |
| Source | `memory`, global, deadline 120 ms, ≤ 3 rows | typed queries ≥ 3 chars show "From your work" rows (features, meetings, sessions) under Commands |
| Command + view | `todos` | Todos (A7) |
| Command + view | `memory` | Memory: timeline browser |
| Command + view | `inbox` | Inbox: approvals and warnings |
| Command + view | `today` | Today: brief (A9.1) |
| Command | `record-meeting` | starts/stops a meeting recording (same as the bar button) |
| Command | `close-day` | runs day close now |
| Command | `copy-standup` | copies today's/yesterday's standup |

### A5.2 Ask

1. Parse filters from the question with a small deterministic parser: project names (fuzzy match on
   project names and aliases), dates ("yesterday", "last week", "in october", "on 12 nov", "since
   monday"), types ("meeting", "PR", "session", "commit"). What's left is the query.
2. Retrieve top 24 chunks (§1.8), group by entity, take ≤ 12 entities, and load each entity's summary
   (not just the chunk).
3. Sonnet call: system prompt (frozen, cached) explains the evidence format and rules: answer from the
   documents only; say exactly "I couldn't find this in your history" when unsupported; give dates
   as absolute dates; prefer the timeline form for "when" questions. Documents passed as `document`
   blocks (plain text, `title` = entity title + date) with `citations: {enabled: true}`.
4. Stream to Katniss (`ext_text`); citations rendered as superscript numbers; the row's actions:
   ↵ open the first cited note in Obsidian, Ctrl+K lists every cited entity (open note / open PR / copy).
5. Follow-up questions: Shift+↵ keeps the previous Q/A as context (max 3 turns).
6. Latency target: first token ≤ 2.5 s p50.

### A5.3 Memory view

Layout: list grouped by day (newest first) with chips All · Features · Sessions · Meetings · PRs, filter
text matches title/project; preview = the entity's Markdown (from the vault note or rendered from the
DB). Actions: open in Obsidian (↵), open PR in browser, copy link, "Ask about this" (pre-fills `?`
with the entity as context), re-file to project, merge into feature.

### A5.4 Inbox view

Rows from `inbox` (open first): feature confirmation, backfill offer, region-edit conflicts, collector
breakages, budget warnings, meeting detection prompts that were missed, agent notifications (A8.3).
Each row has its actions as Ctrl+K entries and the first as ↵.
The Island shows a small "Katniss · 2" badge activity when the Inbox has items needing a decision
(not for warnings); click opens the Inbox view.

### A5 acceptance

With Katniss 12 running: all registrations visible; `?` answers a fixture question with correct citations;
killing `katnissd` removes everything from Katniss within 1 s; Katniss keystroke budgets hold with the
global `memory` source on.

**Built 2026-11-23 (A5, branch `a5-katniss-panel`), and where it differs from the text above:**
The extension is the `katniss panel-ext` process (managed by Katniss, written by `katniss setup katniss-panel`), not a connection held by
`katnissd`: it asks `katnissd` for everything, so a daemon restart doesn't drop Katniss's registrations. Ask streams from `claude -p`
(`stream-json`) with `[n]` markers that Katniss validates (API-NOTES: Streaming), not API document blocks; it starts on ↵, never on a
keystroke, and the `?` row's Ctrl+K lists "Open source 1–3". "From your work" uses keyword search only (a vector would miss its 120 ms
deadline). The Inbox view answers `feature_guess` (yes / new feature / skip), `vault_edit` (keep / regenerate), dead jobs (retry) and
dismissals. The Island shows "Katniss · N" for open questions; opening the Inbox from it needs a Katniss op that doesn't exist yet.
Acceptance differs on one point: stopping `katnissd` leaves Katniss registered in Katniss with empty rows and a status line saying
Katniss isn't answering (it comes back by itself); stopping the extension process removes everything at once, as Katniss guarantees.
Request fields that would collide with the envelope's `id` are named otherwise (`entity`, `item`, `ask`). `katniss ask` is the same
answer in the terminal. Not built: "Ask about this", re-file / merge in Memory, the Daybook-ready Island notice, features and day notes as
chunks. Tests: `crates/katniss/tests/panel_ext.rs` (real `katnissd` + the extension + a fake `katniss-paneld`), mock-based unit tests for the
client, the embed job, hybrid ranking, the question parser, Ask and the inbox ops.

---

## A6. Meetings

### A6.1 States

`idle → recording → stopping → queued → transcribing → cleaning → summarizing → done`, plus
`failed(step, error)` (retryable), `discarded`. Persisted in `meetings.state`; the daemon resumes any
non-terminal state on start.

### A6.2 Bar widget (`io.github.thakurious.katniss-bar`, omarchy-shell plugin)

- Manifest like `jankeesvw.meeting-recorder`'s: `kinds:["bar-widget"]`, default section right.
- Idle: a small dot icon (theme `muted`). Click → start. Right-click → menu: "Start recording",
  "Start for <next calendar event>", "Open last meeting", "Settings".
- Recording: red dot + elapsed `12:41` + two 4-bar level meters (me / them) updated at 10 Hz from the
  `meeting` subscription; click → stop (single click; no confirm, because stopping is non-destructive).
  Middle-click → **discard** (asks once via the Island: "Discard this recording? Discard / Keep").
- Processing: a spinner + step name ("Transcribing 42 %"); click → opens the meeting in Katniss when done.
- Daemon unreachable: grey dot with a tooltip "Katniss isn't running"; click runs
  `systemctl --user start katnissd`.
- Global shortcut (Hyprland Lua bind, added by `katniss setup keys` after asking): `SUPER+ALT+R` toggles
  recording.
- The Island mirrors the state (compact: "● 12:41 Weekly sync", expanded: Stop / Discard / Mark moment).

### A6.3 Capture

- Two `pw-record` children (per A0.2 results): `me` (default source) and `them` (default sink monitor),
  16 kHz mono s16 to stdout; Katniss reads both and writes **30 s WAV segments** per track
  `meetings/<id>/{me,them}/000123.wav` with a sidecar `index.jsonl` (`{seq, start_ms, frames}`) for
  alignment. Clock: monotonic ms since meeting start; both tracks share it.
- Levels computed per 100 ms for the widget.
- Device changes: handled per spike result (follow or restart-and-stitch). Gaps are recorded in
  `index.jsonl` as `{gap_ms}`.
- Suspend while recording: on `PrepareForSleep(true)` close current segments and mark `paused`; on wake
  (same meeting if within 15 min, else end the meeting and post "Recording stopped when the laptop slept").
- Crash: on restart, any `recording` meeting whose processes are gone becomes `stopping` with the
  segments on disk.
- **Auto-stop:** both tracks silent (RMS below −50 dBFS) for 10 min, or (A9.3) the meeting app released
  the mic and stays released 2 min → stop with Island notice "Stopped: silence since 14:52 (Undo)"
  (Undo resumes in the same meeting within 5 min).
- `record_mic = false` → only the `them` track.
- "Mark moment" (Island button or `SUPER+ALT+M`) stores a timestamp; notes highlight what was said
  around it.
- Disk guard: refuse to start if free space < 1 GB; stop at 300 MB free with a notice.

### A6.4 Title and attendees

At start, match a calendar event overlapping now ±10 min (A6.10); title = event title, attendees = event
guests. Otherwise "Meeting HH:MM", and after notes, Sonnet proposes a title.

### A6.5 Transcription worker (`katniss transcribe <meeting_id>`)

- Spawned by the CPU lane when conditions allow (§1.4). Loads the chosen model (A0.3), runs VAD, transcribes
  each track separately (language hint from config; `auto` per 30 s window), writes `segments`
  (`raw`, timestamps), reports progress lines on stdout (`{"progress":0.42}`), exits. RAM is returned
  when the process exits; that is the "offload".
- Glossary as the initial prompt: up to 200 tokens of names (people from attendees and `people`,
  project and product names from `glossary`).
- Echo removal: where `them` and `me` segments overlap in time and their text similarity (normalized
  Levenshtein) is > 0.8, drop the `me` copy.
- Diarization of `them`: sherpa-onnx speaker diarization (pyannote segmentation + embedding ONNX
  models) if approved in A0 (ask before adding); else one "Them" speaker. Voiceprints: when the user
  renames "Speaker 2" to "Ronan" in the meeting note's speaker table (A6.9), store the embedding in
  `speakers`; later meetings auto-label voices with cosine ≥ 0.75.
- Long meetings: process in 10-min windows; memory bounded.
- Failure (model missing, OOM): `failed(transcribing)`, Island "Transcription failed: Retry".

### A6.6 Cleanup (Haiku)

Per 5-min window (30 s overlap) of merged segments: output the same segments with `clean` text: script
normalized to `output_script` (default romanized Hinglish, keeping English words in English), glossary
spellings fixed, filler removed only when it carries no meaning, nothing invented. Schema:
`{"segments":[{"id":int,"clean":"string"}]}`; ids must match input ids (validated; mismatch → retry once
with a stricter instruction, then keep raw).

### A6.7 Summarize (Sonnet)

Input: cleaned transcript with `[mm:ss] Speaker:` lines, title, attendees, marked moments, the open
todos involving these attendees, active features of projects mentioned.
Output schema:

```json
{"title":"string","summary":["string"],"decisions":[{"text":"string","at":"mm:ss"}],
 "action_items":[{"text":"string","owner":"me|<name>|unknown","due":"YYYY-MM-DD|null",
   "due_phrase":"string|null","at":"mm:ss","project_hint":"string|null"}],
 "open_questions":["string"],"topics":[{"title":"string","from":"mm:ss","to":"mm:ss","points":["string"]}],
 "features_mentioned":["string"],"people":["string"],"language_mix":"hi|en|hinglish"}
```

Relative due phrases ("by Friday", "kal tak", "next week") are resolved by the model against the meeting
date given in the prompt; Katniss re-validates (`due` must be ≥ meeting date).

### A6.8 Outputs

- Vault note `Katniss/Meetings/YYYY/YYYY-MM-DD HHMM <title>.md`: frontmatter (attendees, duration,
  platform, project links), Summary, Decisions, Action items (as `- [ ] text — owner · due <!--t:ID-->`),
  Open questions, Topics with timestamps, Speakers table (editable names), Transcript (collapsed callout,
  cleaned text with timestamps), link to audio while retained.
- Todos inserted (A7). Owner `me` → status `open`; another person → `waiting`; `unknown` → `open` with
  "(owner unclear)".
- Events, chunks, Daybook amendment if the day is closed.
- Island: "Notes ready: Weekly sync · 4 action items" → Open / Todos.

### A6.9 Meeting UI in Katniss

`meetings` view (command "Meetings"): list by date with duration and state; preview = notes; actions:
open note, retry failed step, re-summarize (e.g. after fixing speaker names), delete audio now, forget
meeting.

### A6.10 Calendar (REMOVED, D23: the human doesn't want Google Calendar; the text below is history)

Port meetnotes' Google OAuth (desktop loopback flow, PKCE, its own client id from
`~/Projects/meetnotes/src/meetnotes/google/client_secret.json`, scope `calendar.readonly`) to Rust with
`reqwest`. Token stored in libsecret. Poll `events.list` for today and tomorrow every 10 min while online;
cache in `calendar_events` (add migration). `katniss calendar login` runs the flow.

### A6.11 Retire meetnotes

meetnotes is outdated and may have bugs: use it only to read how its Google OAuth client and calendar
calls were set up, never as a dependency. After A6 acceptance, ask the human whether to delete
`~/Projects/meetnotes` and `~/.local/share/meetnotes` (back up `google_token.json` first only if A6.10 still
needs its client id).

### A6 acceptance

Scripted: play a known WAV through the speakers while recording → transcript matches the reference within
the A0.3 accuracy; device switch mid-recording → one continuous meeting; `kill -9` katnissd while
recording → meeting recovered and processed; suspend mid-recording → handled per A6.3; model process gone
after transcription (`pgrep` empty, RSS returned); a real 30-min Hinglish meeting produces notes the human
rates useful (record verdict in PROGRESS).

**Built 2026-11-24 (A6 step 2, branch `a6-complete`):** see D21: capture, the bar widget, the Island buttons, the keys, the calendar,
speaker names, the Daybook's Meetings section, opt-in retention. What is left of A6 is the acceptance run on a real call and the human's answer
about deleting Meetnotes (A6.11).

**Built 2026-11-24 (A6 step 1, branch `a6-meetings`), and where it differs from the text above:** see D20. Built: the states and
`meetings` rows (migration 006), adoption of the recorder's (D18) finished folders, the `transcribe:<id>` job (10-minute windows per
track, silent windows skipped, whisper.cpp as a child, resumable by window, echo removal, glossary prompt), the `meeting_notes:<id>` job
(Haiku clean-up except for English, one Sonnet call, validated and sanitised notes), the vault note (summary, decisions, action items,
open questions, topics, links, collapsed transcript), todos from action items (mine open, another person's waiting, unclear owner open
with a note, same item = same todo), an `events` row, search chunks (summary first, then the transcript), `katniss meeting
list|show|retry|resummarize|delete-audio|forget`, the daemon ops `meeting_list|get|do`, and Katniss's Meetings view (rows by day,
progress, Stopped / In progress chips, actions per state). **Not built (step 2):** capture inside the daemon (A6.3), the bar widget
reading the daemon (A6.2), Island mirror and "Mark moment", auto-stop, calendar (A6.10), speaker names and voiceprints (P-D14), the
Daybook's Meetings section, retention (D20), retiring meetnotes (A6.11).

---

## A7. Todos

### A7.1 Model and rules

- Sources: meetings (A6), session follow-ups (only when the summary marks them as actionable for the user,
  confidence ≥ 0.8), manual adds (Katniss, CLI, voice), Obsidian checkboxes the user writes in
  `Katniss/Todos.md` "Inbox" section.
- Dedupe: new todo vs open todos of the same project/person: embedding cosine ≥ 0.88 or same
  normalized text → mark `dedupe_of`, show as one row with "also mentioned in …".
- Due dates: date only (no times) unless the source gives a time.
- Overdue and due-today reminders: at the morning brief (A9.1) and once at 16:00 via the Island (only
  for due-today items still open).

### A7.2 Katniss Todos view

- Chips: Open · Waiting on · Done · All. Groups: Overdue, Today, This week, Later, No date.
- Row: text, subtitle "project · from Weekly sync · Ronan", accessory due chip (warn when overdue).
- Keys: ↵ toggles done (with a 3 s undo toast), Ctrl+↵ opens the source (meeting note at the timestamp,
  or session note), Ctrl+E edit (form preview: text, owner, due, project), Ctrl+N new (form),
  Ctrl+Delete drop, Ctrl+K: snooze to tomorrow / next week, change owner, move project, copy.
- Typing filters; typing `+ text` and ↵ adds a todo directly (`+ send invoice to ronan fri` → due
  parsed from the trailing date word, shown live in the preview before ↵).

### A7.3 Obsidian two-way (checkbox state only)

`Todos.md` is generated with `- [ ] text <!--t:ID-->`. A watcher on the vault file: when the user ticks a
box in Obsidian (or in a meeting note), Katniss reads the state by ID and updates the DB, then
regenerates. Text edits in Obsidian are ignored (and reverted at the next regeneration) except in the
"Inbox" section, where new lines become new todos.

### A7 acceptance

Unit tests for dedupe and date parsing; trace tests with the Katniss demo harness for the view; tick in
Obsidian → DB updated within 3 s.

**Built 2026-11-23 (A7, branch `a7-todos`), and where it differs from the text above:**
The list is Katniss's own (D19 amendment): every todo has its own id and words; a Jira key is the `jira` alias (found in the text, or given),
searchable and shown, never the name. Todos are chunks in the search index (kind `todo`), so Katniss's Ask and "From your work" find them by
ticket number. Sources built: manual (Katniss `+ text`, the form, `katniss todo add`), Obsidian lines, and **suggestions from session
follow-ups**: instead of making todos on the summary's say-so (the summary has no "actionable" mark or confidence, and 107 sessions of the
last week have follow-ups), each follow-up of the last 10 days becomes a `suggested` todo that waits under the Suggested chip for a yes
(↵ adds, Ctrl+Delete dismisses; a dismissed one is never offered again; summariser caveats like "not captured here" are skipped).
Meeting todos arrive with A6; Jira/Slack/Gmail with A12. Dedupe is by normalized text or ≥ 85 % shared words (cosine over todo vectors is
not used yet): a manual repeat returns the open todo, an automatic one is stored under it and the row says "also mentioned in …".
Due dates are date-only and parsed from words (`fri`, `tomorrow`, `+3d`, `next week`, `12 dec`, ISO), including a trailing one in `+ text`.
Katniss: command and view **Todos** (chips Open · Waiting on · Done · Suggested · All; groups Overdue / Today / This week / Later / No date;
rows say project · where it came from · owner · Jira alias · "also mentioned in"; ↵ done, Ctrl+↵ opens the session, Ctrl+E edits in the form,
Ctrl+Delete drops, Ctrl+K snoozes to tomorrow / next week, marks waiting, copies; the first row is a New todo form; `+ text` shows the date it
understood before ↵). Differences: the 3-second undo toast is not possible (toasts have no button), so a done todo is undone with ↵ in the Done
chip; Ctrl+N works only on the New row. `Katniss/Todos.md` is written in due groups with `<!--t:ID-->` markers; `katnissd` looks once a
second at the file and at the todos table, so a tick in Obsidian reaches the database and a change from Katniss reaches the file within
seconds (shown: the tick arrives in under 4 s in the end-to-end test); text edits inside the generated part are replaced, and lines written
below it become todos once each. The Island posts "N todos due today" once after 16:00. `katniss todo add|list|done|reopen|waiting|drop|snooze|edit`.

---

## A7b. Time and the work log (D22)

Built 2026-11-25 (branch `a6b-worklog`), after the human asked for daily work logging and time tracking on todos.
- **Data:** `time_entries` (migration 11): `todo_id`, `day`, `started_at`/`ended_at` (a running timer has no end), `seconds`, `note`,
  `source` (`timer`, `manual`, later `jira` with `external_id`), `auto_stopped` (`idle` or `sleep`). One running timer at a time
  (a unique index). `katniss-core::worklog` has the rules and `parse_duration` (`1h 30m`, `90m`, `1.5h`, `1:30`, `45`).
- **Daemon:** ops `time_start`, `time_stop`, `time_running`, `time_add`, `time_update`, `time_delete`, `time_day`; `todo_*` answers carry
  `time {total, today, running_since}`. `katnissd/src/worklog.rs` stops a timer when the person has been idle for
  `worklog.idle_stop_minutes` (not while a call is being recorded) and when the laptop sleeps, and hands the notice out once.
- **CLI:** `katniss time start|stop|status|add|log|edit|rm`.
- **Katniss:** on a todo, `Ctrl+T` starts the timer (or, while it runs, asks "what did you do?" and stops it) and `Ctrl+L` logs time
  by hand; the row shows "● Timing" or the total, the preview a Time line. New command and view **Work log** (Today · Yesterday · This
  week; rows by day with the day's total; ↵ edits an entry, Ctrl+Delete deletes it with an Undo). The Island counts the timer up with
  a Stop button, and after a stop says what was logged with "Add a note".
- **Later:** suggested entries from sessions/commits/meetings need A9.4; Jira worklog sync is A12; a Daybook "Time" line comes with A9.4.

## A8. MCP server and agent hooks

**Rebuilt 2026-11-25 (human): a full, provider- and model-agnostic MCP with everything Katniss has access to; see `docs/MCP.md`.**
The first draft below this note (7 tools) is superseded.

### A8.1 `katniss mcp` (stdio), as built
- `katniss mcp` serves MCP over stdio for any client. It holds no data: each tool asks `katnissd` through a connection whose `hello`
  says `scope: "agent"`. The daemon (`katnissd/src/agent.rs`) allow-lists ops per class (read; write when `mcp.allow_writes`;
  record when `mcp.allow_recording`), refuses everything else with `forbidden` (confirming or discarding a pending action,
  settings, sign-ins, purging, resolving Inbox items, jobs, Ask), and stamps `created_by = agent:<client name>`.
- 48 tools (`katniss mcp tools`): work history (search, entities, session turns, commits, PRs, features, project context, days,
  activity), todos, time, meetings and transcripts, Inbox, Slack/Gmail/Jira local stores, pending actions (read only), status;
  writes to Katniss's own data; `compose_mail` and `comment_on_jira` make previews only (A12). New daemon read ops:
  `features_list`, `day_get`, `project_context`, `activity`, `slack_followed|search|thread`, `mail_search|thread`,
  `jira_issues|issue`, `session_turns`, `commits_list`, `prs_list`; `search` also takes day words for `since`/`until`.
- Output: every string redacted again, capped at `mcp.max_result_bytes` (default 20 KB) by dropping list tails or cutting text,
  with `_truncated`. Tools carry MCP `annotations`; arguments are validated against strict schemas first.
- Settings (Katniss settings → Agents): `mcp.allow_writes` (default on), `mcp.allow_recording` (default off).
- Not built: an `ask` tool (it would spend the person's model subscription on a question the calling agent can answer itself
  from `search_memory`), an HTTP transport (stdio is local-only and needs no listener), live Slack/Gmail/Jira calls (tools read
  Katniss's stores), resources and prompts.

### A8.2 Registration (`katniss setup mcp`, asks first), as built
Shows the change for Claude Code, Codex, Cursor and opencode; `--agent X --apply` makes it after asking, with a
`.bak.almanac-<ts>` backup. Nothing is registered by default (D24 amendment 2: nothing is attached to opencode unasked).

### A8.3 Agent inbox via hooks (not built)
Claude Code `Notification`/`Stop` hooks, the Island "needs you" activity with Focus, and the Codex/opencode equivalents are
unchanged below and still to do; they are hooks, not MCP, and edit the agents' settings.

- Claude Code `Notification` and `Stop` hooks (user settings, both config dirs; asks first) run
  `katniss ingest agent_notify --tool claude --cwd "$PWD"` with the hook JSON on stdin.
- Katniss posts an Island activity: "Claude needs you · digup-linux" with **Focus** (finds the window
  by PID ancestry or title via `hyprctl clients -j` and `hyprctl dispatch focuswindow pid:<pid>`) and
  **Dismiss**. `Stop` events with an error status become Inbox rows.
- Same for Codex (`notify` config hook) and opencode (plugin event hook) if they support it (verify in A0.4).

### A8 acceptance
Shown by the end-to-end test `any_agent_can_read_everything_through_the_mcp_and_can_only_ask_for_what_needs_the_person`
(a real `katnissd`, a real `katniss mcp` process speaking JSON-RPC, seeded Slack, mail and Jira): a search finds a session,
the day, Slack, mail (redacted) and Jira are read, a todo is added and finished, a mail preview waits and nothing is sent,
recording is refused, every sending, confirming and settings op is `forbidden` on an agent socket, and switching writes off
refuses writes and keeps reads. Not shown: a real Claude Code session using it (needs a model call and the person's yes).

---

## A9. Proactive features

### A9.1 Morning brief (Today view + Island)

Trigger: first unlock/wake after `day_starts_at` + 1 h (e.g., 05:00), once per day. Island "Today: 3
meetings · 2 due · 4 PRs need you" → opens the Today view:
- **Calendar** (today, with join links: ↵ opens the link; Ctrl+↵ starts recording and opens the link)
- **Due / overdue todos**
- **PRs**: review requested from me; my PRs with new reviews, failing checks (`gh pr checks`), or merge
  conflicts
- **Yesterday's open loops** (from the Daybook)
- **Standup** (copy with ↵)

### A9.2 Pre-meeting brief

5 min before an event with ≥ 1 other attendee: Island "Weekly sync in 5 min" → expanded: last meeting with
the same attendees (date + 3 bullets), open todos involving them (both directions), features they're
linked to. Buttons: **Record** (starts at the event's start, or now if within 1 min), **Open brief**.

### A9.3 Meeting auto-detect

- Watch PipeWire (`pw-dump --monitor`, parse JSON incrementally) for `Stream/Input/Audio` nodes from
  browsers (Chromium, Chrome, Firefox), `slack`, `zoom`, `teams` processes.
- Confidence high when: a calendar event is ongoing (±10 min), or the focused window title matches
  `Meet - `, `Huddle`, `Zoom Meeting`, `| Microsoft Teams`.
- `auto_detect = "ask"`: Island "Meeting detected · Record?" with Record / Not now (Not now suppresses
  for that event/window for 1 h). `"auto-calendar"`: auto-start when a calendar event is ongoing, with an
  Island notice (Stop available). Never auto-record without a calendar match.
- The same signal feeds auto-stop (A6.3).

### A9.4 Time per project

- Hyprland IPC socket2 (`$XDG_RUNTIME_DIR/hypr/$HYPRLAND_INSTANCE_SIGNATURE/.socket2.sock`) events
  `activewindowv2`, plus `hyprctl activewindow -j` for class/title/pid.
- Map window → project: terminal → the shell's cwd (`/proc/<pid of the shell child>/cwd`), editors
  (Cursor/VS Code/Zed) → title contains the folder name, T3 Code/Claude windows → session cwd, browsers →
  GitHub URL in the title (`owner/repo`), else none.
- Idle (A1.3) splits spans. Stored as `window_spans` with `app` and `project_id`; **titles are not stored**.
- Daybook "Time" line and a per-project weekly total in project notes. Setting off → no tracking at all.

### A9.5 Failed command help

- Bash hook installed by `katniss setup shell` (asks first): appends to `~/.bashrc` a
  `PROMPT_COMMAND` function that, when the last command's exit code ≠ 0 and it ran ≥ 1 s and isn't in an
  ignore list (`grep`, `test`, `[`, `false`, `diff`, `git diff`, `ls`), sends
  `{cmd, exit, cwd, duration}` to `katniss ingest terminal_fail` in the background (no output, no delay
  > 5 ms).
- Island: "✗ cargo test failed (exit 101)" with **Fix with Claude** and **Dismiss**; auto-dismiss after
  20 s. Fix → opens a new terminal (`xdg-terminal-exec`) in that cwd running
  `claude "The command \`<cmd>\` failed with exit <n> in <cwd>. Re-run it, find the cause and propose a fix."`
  (using the default Claude config dir; configurable to opencode/codex).
- Rate limit: max one prompt per 2 min; the same command failing repeatedly shows once.

### A9 acceptance

Each trigger tested with simulated inputs (fake calendar, fake PipeWire dump, fake socket2 stream); live
human check of the morning brief and pre-meeting brief over two days.

---

## A10. Voice commands

**Replaced by A17 (2026-11-27):** the human asked for a conversational assistant over all of Katniss and Katniss, not a fixed list of
commands. The text below is kept as history; A17 reuses its key, its confirmation rule and its latency target.

- Hold `SUPER+ALT+Space` (Hyprland `bind` + `bindr` for release) → Island shows "Listening…" with a level
  meter; release → stop.
- Transcribe with a small model (`base`/`small` multilingual via the same worker, kept warm for 5 min
  after use, then the process exits).
- Sonnet with tools (low effort, `tool_choice: auto`, `strict: true`):
  `timer_start{text}`, `launch_app{query}`, `system_toggle{id}` (Katniss's D31 allow-list ids only),
  `todo_add{text,due?}`, `search_memory{q}` (answer spoken back as Island text, not audio),
  `meeting_start/stop`, `open_note{query}`, `run_claude{prompt, cwd?}` (opens a terminal with Claude Code;
  always confirm).
- Execution goes through Katniss ops (Katniss exposes these already: timers, apps, system commands) or
  Katniss's own ops.
- Confirmation: anything other than timers, todos, searches and opening things requires ↵/click on the
  Island ("Restart Wi-Fi? Run / Cancel").
- Errors and "didn't understand" shown on the Island with the transcript so the user sees what was heard.

Acceptance: 20 scripted utterances (Hindi, English, Hinglish) → correct tool calls ≥ 18/20; end-to-end
latency release → action ≤ 3 s for a timer.

---

## A11. Hardening

The Jira and Slack evidence sources that used to be here moved to A12 (D19).

- **Jira** (optional): credentials from `~/.config/jira-mcp/credentials.json`; worklogs, my comments and
  transitions on issues matching `config.jira.jql`; ticket keys link to features (A3.4). Follow the
  evidence rules in `maestro/docs/DAYBOOK_FEATURE_PLAN.md` §2.
- **Slack** (optional): user-scoped OAuth with PKCE, messages I sent in selected channels; DMs off by
  default (same plan doc). Never read Slack Desktop cookies.
- **Soak:** 7 days of normal use with `katniss doctor` clean every day, no job stuck > 1 h, DB < 500 MB,
  memory of `katnissd` < 250 MB RSS steady, zero crashes in `coredumpctl`.
- **Packaging:** PKGBUILD (`katniss-git`), systemd units, `katniss setup` (interactive; each step asks:
  service, Katniss extension, bar widget plugin copy, Hyprland binds, MCP registration, Claude hooks, bash
  hook, calendar login), `katniss uninstall [--purge]` reverting each.
- Maestro and meetnotes retirement happen earlier (A4.6, A6.11).

---

## A12. Connectors and Settings (D19, D24)

**Order (human, 2026-11-25): built next, before A8.** Goal: Jira, Slack and Gmail keep the Todos list (A7) and the work log (A7b)
current, **without a coding agent in the loop**, and one Settings page in Katniss manages the agents and the integrations.
Each integration is optional and off until set up. Nothing is read by default; only what the human selects.

### A12.0 Principles
- **Agent independent has two meanings here, both required.** (1) Each integration talks to its service itself (Jira REST, Gmail REST,
  Slack through one transport below). No Claude, Codex or opencode session fetches anything, so a closed agent, an exhausted
  subscription or a different primary agent never stops data coming in. (2) The language model is only used to *understand* text
  (is this Slack message a request to me?) and is whichever agent Settings names as primary, with the backup behind it.
- **Syncing is deterministic; understanding is optional and queued.** A Jira issue assigned to me becomes a todo by rule, with no model.
  A Slack message or a mail needs the model to say whether it asks something of me; if no agent can answer now the candidates wait
  in the queue (they are not lost, not guessed).
- **Read first.** Every write to an outside service (a Jira transition or worklog, a Slack reply, a mail label) is a proposed action
  shown in Katniss with exactly what will be sent; it is sent only on ↵, and only if write-back is switched on for that integration.
  The client code allow-lists the read calls it makes, so a bug cannot post.
- Redaction before every model call and index write; tokens are read at call time and never printed or logged; a revoked token is an
  Inbox warning, not a crash; each integration can be purged (todos kept, source text removed) with one command.

### A12.1 Settings (Katniss view "Katniss settings") and the agents
- **Where:** a new Katniss extension view (Katniss stays free of Katniss code), command **Katniss settings**, sections *Agents*,
  *Integrations*, *Meetings and time* (auto-detect mode, idle stop minutes) and *Usage*. Forms use the existing field kinds.
- **Storage:** the human's `config.toml` is hand-edited and has comments, so Settings never rewrites it. It writes
  `~/.config/katniss/settings.toml` (a plain serde overlay, no new dependency) that wins over `config.toml` key by key; Settings shows
  where each value comes from and "Reset to the config file". Values are validated before they are saved (the same rules as
  `Config::validate`); a bad value is refused with the reason. Agents and integration settings apply without a restart; the rest say
  "applies after a restart" and the restart is offered only when nothing is recording.
- **Agents (replaces the hard-wired Claude + LiteLLM pair):** `llm.primary` and `llm.backup` name an agent kind: `claude-code`
  (`claude -p`, the subscription, with the usage guard of §1.7: it is the only kind that reports utilization) or `opencode`
  (a provider/model from `~/.config/opencode/opencode.json`, e.g. `acme-litellm/grok-4.7`; for an OpenAI-compatible provider the
  endpoint is called directly with the key read at call time, as the LiteLLM fallback does today, otherwise `opencode run -m …
  --format json`). Per agent: models for bulk and synth work, its account directory (Claude). The backup is used when the primary
  fails, is rate-limited, or is above the guard's thresholds; any agent can be primary, and "no backup" is allowed. A **Test** button
  makes one tiny call and says which agent answered (it costs one call and says so). The usage numbers (calls, tokens per agent per day)
  from `llm_usage` are shown. **First task of the phase:** spike `opencode run --format json` for a pure-text structured call (latency,
  tools off) and decide the second branch; the existing fake-server tests are kept for every agent kind.
- **Acceptance:** change primary and backup in Katniss, and the next job goes to the new primary (shown in `llm_usage.provider`);
  a bad value is refused; with the primary failing, the backup answers; with both failing, jobs wait and the Inbox says why.

**Built 2026-11-25 (branch `a12-settings`), what differs from the text above:** (1) `llm.primary` (`claude-code` | `opencode`) and `llm.backup`
(`opencode` | `claude-code` | `none`) are new keys; the opencode agent's provider and model are the existing `llm.fallback.opencode_provider` /
`llm.fallback.model` (no key was renamed, so `config.toml` stays valid; `fallback.enabled = false` also makes opencode unusable). Defaults are
Claude primary and opencode backup (D24 amendment 2). (2) A failing primary now hands the call to the backup; before, only a rate limit or high
usage did. The Claude usage guard applies whenever Claude is the one asked, as primary or as backup. (3) opencode is called directly when its
provider has `baseURL` and `apiKey` (as before), otherwise through `opencode run --standalone --format json` with a private `OPENCODE_DB` in
`llm-runs/` (API-NOTES §4); never through opencode's background service. `llm_usage.provider` is `claude`, `litellm` (opencode through its
endpoint, the old name kept so history lines up) or `opencode` (through `opencode run`). (4) Settings keys are an allow-list in
`katniss-core/src/settings.rs`; the daemon applies the `[llm]` section live (`Daemon::llm()`), the others are marked "after a restart". Setting
the primary to the backup's agent swaps the two in Katniss. (5) The Settings view has the chips Agents, Meetings and time, Usage; *Integrations*
joins with A12.2. (6) The Test button is `agent_test`, one real call to that agent only, recorded as `settings-test`; `katniss settings
list|set|reset|test` does the same from the shell; `katniss doctor` has an `agents` line.

### A12.2 Jira (first; the credentials exist)
- **Client:** Jira Cloud REST v3 over HTTPS, using `~/.config/jira-mcp/credentials.json` (host, email, API token, read at call time and
  not copied). `daily_worklog_limit_hours` is honoured for write-back. No MCP, no agent.
- **Selection:** projects and/or a JQL, set in Settings; default JQL is `assignee = currentUser() AND statusCategory != Done`.
- **In:** issues assigned to me create or link a todo (`source = jira`, the key as the `jira` alias, URL, status, due date, estimate);
  an issue that leaves my queue proposes closing the todo (never silently). My comments and worklogs (and their issue keys) are
  Daybook evidence, and a todo's time entries and Jira worklogs are the same rows (`time_entries.source = 'jira'`, `external_id`).
- **Out (confirm first):** *Log my time to Jira* (the entries of a day not yet sent, as one preview), *Transition the issue* when a todo is
  done, *Comment*. Each is a pending action in the Inbox until ↵.
- **Acceptance:** with a fake Jira, an assigned issue becomes one todo (run twice: still one); a worklog written in Katniss appears once
  in Jira and a worklog made in Jira appears once as an entry; nothing is sent before ↵; a 401 gives an Inbox warning.

### A12.3 Slack
- **Transport (the human asked to reuse the Slack MCP the agents use; Katniss becomes an MCP *client* itself, so still no agent):** the
  small MCP stdio client Katniss needs for A8 anyway (initialize, tools/list, tools/call) is built here and used to run the human's
  existing local server `~/.local/share/slack-mcp` (`uv run --directory … slack-mcp-server`). **Read tools only are called:**
  `slack_status`, `slack_find_user`, `slack_list_channels`, `slack_history`; `slack_post_message`, `slack_dm` and `slack_upload` are
  never called except by a confirmed write-back.
- **Known cost of this transport (human to confirm, D24):** that server uses the signed-in Slack *desktop* session (the `xoxc` token and
  `d` cookie), not a Slack app. It works today with no admin approval, but it needs Slack Desktop signed in, can break when Slack changes
  its storage, and reverses the earlier rule "never Slack Desktop cookies" (the human's own tool on the human's own session, read-only).
  It has no search or mentions call, so Katniss reads the history of the channels and DMs the human selects and finds mentions itself.
  The other transport, a Slack *internal app* with a user token (Web API or the official `mcp.slack.com` MCP server, which only
  allows Marketplace-published or internal apps and workspace-admin approval), stays a second option behind the same trait.
- **Selection:** channels and DMs picked from `slack_list_channels` in Settings; DMs are off unless picked. Messages from the last
  N days (default 3) are read once and then incrementally (by timestamp).
- **In:** messages that mention me or are DMs to me go to the model in batches (Haiku-class) with the rules of the meeting tasks: a todo
  only with a specific request to me and the quote that shows it; a clear one (≥ 0.8) becomes a suggested todo, the rest an Inbox
  candidate. My own sent messages are Daybook evidence. Every candidate keeps the permalink.
- **Out (confirm first):** a reply in the thread, as a preview.
- **Acceptance:** with a fake MCP stdio server, a message asking me to do something becomes one suggested todo (run twice: one); a
  message that does not is not a todo; the post tools are never called (the fake fails the test if they are); with Slack Desktop signed
  out the Settings card says so and nothing crashes.

### A12.3b Slack tracking into the Daybook, and a Slack MCP for any agent (human, 2026-11-25)
- **Tracked list (Settings → Integrations → Slack):** channels and people the human chooses to follow every day. A *person* means the DM (and
  group DMs) with them, and optionally that person's messages in the tracked channels. Nothing outside the list is stored.
- **Constant tracking:** while the laptop is on and online, a sync job reads each tracked conversation every few minutes, only what is new
  (by message timestamp), and stores it in a local table (redacted, with the permalink); it keeps both sides of a DM, because "my
  conversations with X" is the point. A closed laptop loses nothing: the next sync reads from the last timestamp (limited by how far back
  the transport can read; the day close says when it could not catch up). Threads are read too.
- **Daybook:** at day close a *Slack* section lists, per tracked channel and person, who said what that mattered: decisions, asks, answers,
  links, each with its permalink. Quiet days say so. Counts and names come from the database; the sentences come from one batched model call
  per day (the call count is stated before the first run). The section is amended within the 7-day window like the rest of the Daybook if late
  messages arrive. Tracked conversations are also searchable in Katniss's Ask, with the same redaction as everything else.
- **Transport limits to fix first:** the existing `slack-mcp` has `slack_history(channel, limit)` only: no "since" parameter, no thread
  replies, no search. Tracking needs `conversations.history` with `oldest` and `conversations.replies`. Either `slack-mcp` gets those tools
  (it is the human's own tool: **ask before changing it**) or Katniss calls the Slack Web API itself, which with the desktop session means
  Katniss would read that session on its own (more fragile, and the privacy rule change of D24 then applies to Katniss's own code), or
  the Slack-app route is used. Decide at the start of A12.3.
- **A Slack MCP for any agent:** possible, in two parts. (1) The existing `slack-mcp` (stdio) is already usable by any agent that can
  register an MCP server (opencode has it). (2) A8's Katniss MCP gets Slack tools that read *Katniss's own local store* ("what did X say
  yesterday", "my DMs with X this week"): offline, fast, redacted, and with no Slack session needed at query time. Posting stays out of
  any general MCP by default: a tool that posts as the human is only offered when the human switches it on in Settings, and from Katniss
  it still goes through the confirm-first preview.
- **Claude's own Slack connector cannot be used by Katniss:** its sign-in belongs to Claude and works only inside Claude, and Slack's official
  MCP server accepts only registered apps. Not available to Katniss; it stays useful inside Claude sessions.
- **Acceptance:** with a fake Slack, a tracked DM and a tracked channel sync incrementally (twice: no duplicates); an untracked conversation is
  never read; after a simulated closed laptop the missed messages are read once; the Daybook section lists the day's items with links and
  is unchanged on a second close; the Katniss MCP's Slack tools answer from the store with Slack unreachable.

**Audit of `~/.local/share/slack-mcp` (2026-11-25, read-only calls only, no message text printed, nothing posted):**
- *The session has the access we need.* `auth.test` works (workspace ACME, one workspace token on disk; Slack Desktop was running, the cookie
  and token are files that persist). Working read methods: `users.conversations` (127 memberships: 9 public, 22 private, 35 group DMs, 61 DMs),
  `conversations.history` with `oldest`, `conversations.replies`, `conversations.info`, `users.info`, `search.messages` (date filters work:
  `from:me`, `to:me after:…`). 127 history calls took 86 s with no throttling. Volume, last 3 days: 19 active conversations, 488 messages
  (78 mine), one conversation needed a second page of 200. A daily tracker of a few dozen conversations is cheap.
- *The tool does not expose it.* `slack_history(channel, limit)` has no `oldest`/`latest`/cursor, drops `thread_ts`, `reply_count`, `subtype`,
  `bot_id`, `edited`, `reactions` and the permalink, and returns user ids not names; there is no thread-replies, search or user-by-id tool;
  `slack_list_channels` asks for public and private channels only (no DMs or group DMs), lists every channel in the workspace not just the
  ones joined, and has no `is_member`. It does have three write tools (`slack_post_message`, `slack_dm`, `slack_upload`) that any agent
  registered with it can use as the human.
- *Gotchas:* Slack silently returns **zero** messages (no error) when `oldest` has more than 6 decimals; send an integer or `%.6f`. The token
  is "the first xoxc in the newest leveldb file": fine with one workspace, ambiguous with several. The login is the Desktop session,
  not a Slack-sanctioned app, so Slack can invalidate it.
- *Needed changes (small, in the human's own tool, so ask first):* add read tools `slack_list_conversations(kinds, joined_only)`,
  `slack_history(channel, oldest, latest, cursor, limit)` returning the full message fields and permalink, `slack_replies(channel, ts)`,
  `slack_search(query, count)` and `slack_user(id)`; add an environment switch (`SLACK_MCP_READONLY=1`) that removes the write tools, used
  by Katniss's instance and recommended for agents' instances.

**Done 2026-11-25 (human said go ahead): `slack-mcp` extended.** New read tools `slack_conversations` (public, private, group DMs and DMs; joined by
default; people's names resolved), `slack_messages` (since/until as epoch or ISO date, paging cursor, user names, thread info, reactions, files,
bot text from attachments, permalinks; `oldest` always sent with 6 decimals), `slack_replies`, `slack_search`, `slack_user`; matching CLI commands;
`SLACK_MCP_READONLY=1` removes the three write tools and makes the client refuse every non-read Slack method. Existing tools unchanged. Offline
tests: `uv run python tests/test_client.py` (5 checks). Live, through the MCP protocol with the read-only switch: no write tool listed, 127
conversations (59 of 61 DM names resolved), search, messages since 2026-11-23 with names and permalinks all work. Not tried live: `slack_replies`
(the DM had no thread; the replies call itself worked in the audit), paging past 200 messages. Backup of the old tool:
`~/.local/share/slack-mcp.bak.almanac-20261125-133348.tgz` (restore with `tar xzf … -C ~/.local/share`). Registrations of the server in the agents'
configs are untouched: Katniss will start its own instance with `SLACK_MCP_READONLY=1`; the human may add that variable to the `slack` entry in
`~/.config/opencode/opencode.json` for agents (asked, not done).

### A12.4 Gmail
- **Client:** Gmail REST with the narrowest scope that works: `gmail.readonly` (write-back later asks for `gmail.modify` separately).
  Google sign-in: loopback redirect with PKCE and the refresh token in the keyring (`secret-tool`), using the OAuth client that already
  exists on this machine (`~/.gmail-mcp/gcp-oauth.keys.json`, project `acme`, desktop type): **ask before copying it** to
  `~/.config/katniss/google_client.json` (mode 600). The OAuth/PKCE/keyring code written for the removed calendar (git history, commit
  `07b019b`, `crates/katniss-collect/src/calendar.rs`) is the starting point. Not the `gmail` npx MCP server: third-party code would read mail.
- **Selection:** Gmail labels chosen in Settings (default none). Mail bodies are only fetched and indexed for those labels.
- **In:** mails that ask me something become suggested todos by the same model rules as Slack, with the thread link; my sent mails are
  Daybook evidence (subject and recipient, not the body).
- **Out (confirm first):** archive or label a mail when its todo is done. Off until `gmail.modify` is granted.
- **Acceptance:** with a fake Gmail API and token endpoint, a mail with a request becomes one suggested todo (twice: one); only the selected
  labels are fetched; a revoked token is an Inbox warning.

**Built 2026-11-25 (branch `a12-settings`), A12.2 to A12.4 and what differs from the text above** (human's additions: system notifications on
important mail, the Daybook keeping only the day's important mail and threads, composing mail from Katniss and, later, by any agent through A8):
(1) New crate `katniss-connect` (Jira REST, MCP stdio client, Slack, Google sign-in, Gmail, triage, digests; tests use a fake HTTP server and a fake
`slack-mcp`, never a real service or model). Schema 13 (`013_integrations.sql`): `selections`, `sync_marks`, `pending_actions`, `jira_issues`,
`slack_messages`, `gmail_messages`, `digests`. (2) **Every write is a pending action** (`katniss_core::integrations`): the exact text, who made it
(`katniss-panel`, `katniss`, `cli` or `agent:<name>`), claimed once by `confirm` (which returns a `Confirmed` value that the Jira and Gmail write methods
require, so the compiler stops any other path) and mirrored into the Inbox with Send and Discard. An agent can create one and nothing else; the CLI's
`pending confirm` needs a terminal and a typed yes. (3) **Jira:** issues of the JQL become todos by rule (`source=jira`, alias, due, estimate); an issue
that leaves the queue proposes closing its todo; my Jira worklogs become `time_entries.source='jira'` (the same worklog is never two rows, whoever wrote it
first); finished entries become one worklog preview per day, trimmed to `daily_worklog_limit_hours`; a done todo proposes the move to Done (Jira's own
transition); comments through `katniss jira comment`. Write-back is off until `jira.write_back`. (4) **Slack:** Katniss starts its own `slack-mcp`
with `SLACK_MCP_READONLY=1` and a client-side allow-list of read tools; only followed channels and people (a person = the DM) are read, by timestamp,
threads included, mark taken from the channel's own messages; a message that mentions me or is a DM goes to the model in batches of 20 and a specific
request becomes a suggested todo with its permalink. Slack write-back (a reply) is **not built**: the allow-list makes it impossible for now. (5) **Gmail:**
`gmail.readonly` sign-in (PKCE, keyring), only followed labels read; mail from lists, promotions, notifications and automated senders is recognised from its
headers and Gmail's categories with no model and keeps no body; the rest is judged important / fyi / ignore in batches of 20; a request becomes a suggested
todo; **important mail gets a `notify-send` notification** (only mail from the last 2 hours; older is marked announced silently); sent mail is Daybook
evidence by subject and recipient only. (6) **Daybook:** `## Slack` (per followed conversation: counts from the database and, from one batched call per
day, the decisions, asks, answers and links with permalinks) and `## Email` (one line per important thread, plus what was sent) after `## Meetings`; the
digests run just before the evening draft (after 18:00) and for the last 7 days, cost nothing when the rows are unchanged, and the sections change the
day's evidence hash so late mail amends only its day. Known limit: they appear on days that already have work evidence (sessions, commits, PRs).
(7) **Compose:** `gmail.compose` (a Settings switch, plus a second Google permission asked for by `katniss gmail connect --compose`) lets Katniss's
**Compose mail** view (write, or answer a recent mail) and `katniss mail compose` (for any agent) make a preview; sending is ↵ on the preview, threaded
under the original for a reply, or only saved as a Gmail draft. The same op is what A8's MCP tool will call. (8) Settings: chips Integrations (cards
with on/off, last read, problems; the switches), Follow (pick Slack conversations and Gmail labels), and the `integrations_status`, `integration_*`,
`pending_*`, `mail_*`, `gmail_connect` ops. `katniss integrations|pending|mail|gmail|jira …` is the CLI.

**A12.2b, built 2026-11-25 (human): Jira tasks as full, two-way Katniss todos.** (1) Only issues assigned to you **in an active sprint** are synced
(`jira.active_sprint_only`, default on: `(<jql>) AND sprint in openSprints()`; the JQL itself now defaults to `assignee = currentUser()`). Done issues
of the sprint are kept (as done todos) so the sprint reads whole. An issue that leaves the sprint settles its todo by itself (done if Jira says done,
else dropped, never deleted) and the todo reopens if the issue returns; a todo you dropped yourself stays dropped. (2) Everything Jira holds is kept in
`jira_issues` (schema 14): status and its category, sprint (name, dates), story points, original/remaining estimate, time spent, priority, labels,
due, description, assignee, reporter, parent, components, fix versions. A Jira todo's text, due date and badge follow Jira. (3) Katniss: command and view
**Jira sprint** (sections per sprint with its days, chips All / To do / In progress / Done / Waiting to send, filter by words, key, label, status,
sprint); Jira todos everywhere show Jira's own status word in Jira's colours (grey, blue, green), story points, "left of" estimate, priority, labels and
"N waiting to send"; Ctrl+4 edits any field (form: summary, status, priority, story points, estimates, due, labels, description), Ctrl+5 moves status
(the statuses Jira allows now), Ctrl+6 comments, Ctrl+7 opens it; the timer and Log time work as on any todo and become Jira worklogs. (4) **Every change
waits for ↵**, as chosen: edits become one before/after preview per issue (further edits merge into it, setting a field back removes it); it is sent
only on ↵; sending refuses when Jira changed the same field meanwhile; the issue is read back after. Needs `jira.write_back` (on). (5) The MCP can do
the same as previews (`edit_jira_issue`, `move_jira_issue`, `list_jira_transitions`). (6) Found and fixed on the way: a confirm over the socket
panicked the daemon connection (a blocking HTTP client inside the async server); sprint dates carry a `Z`.

### A12.5 Todos and Inbox changes
The Todos view gets a source chip (Mine · Jira · Slack · Gmail) and a sync accessory (synced · waiting to send · conflict). The Inbox
carries candidates and pending write-backs. Dedupe is A7.1's.

### A12 order and cost
A12.1 Settings and agents → A12.2 Jira → A12.3 Slack → A12.4 Gmail, each ending with its Settings card, tests with fake services and
`PROGRESS.md` evidence. Model use: classification is batched (one call per ~20 messages or mails), the count is stated before the first
real run of each integration, and nothing real is read until the human has chosen the selection in Settings.

---

## A15. Social publishing: LinkedIn and X (D26)

**LinkedIn only for now (D26 amendment 2, 2026-11-27):** everything below that concerns X (its connection, composer field, preview
card, checks, cost, ledger and cap) is deferred to A15.5 and not built; the schema keeps a `platform` column so X slots in later.
Schema number: **16** (`016_social.sql`; 15 became A16's `todo_links`). The A15.0 spike's LinkedIn half is done (API-NOTES §5).

**Plan written 2026-11-26.** The human wants what they build to be posted in public, in a voice of their own,
without running social media by hand. The first three steps, in the human's order: **(1)** connect LinkedIn and X (X stays an option
per post because it is paid), **(2)** post text written by the human or with AI help, with images or a video **the human picks** (no
AI-made media yet), **(3)** build the human's persona. Instagram and YouTube come later (A15.5); GitHub is not treated as a social
platform. Platform facts are in `docs/API-NOTES.md` §5 (LinkedIn) and §6 (X): read from the official docs on 2026-11-26, **not yet
exercised by a real call** (the A15.0 spike does that and corrects this section where it's wrong).

### A15.0 Principles and the spike
- **A person presses ↵ for every post.** LinkedIn's API Terms §3.1 forbid using the API "to automate posting on the LinkedIn
  Services"; X counts posting that no human triggered as an automated account (label, bio disclosure), while a human-approved send is
  ordinary posting (X staff, API-NOTES §6). So there is no scheduled, unattended or agent-triggered sending. Every post is a pending
  action (A12, D25) holding the exact text and media per platform; ↵ in Katniss (or a typed yes on a terminal) sends it to every platform
  it names, in one go. Agents can draft (MCP `draft_post`), never send.
- **What was previewed is what is sent.** Each platform's text is frozen at confirm; media are checked by sha256 and size at send time,
  and a file that changed since the preview refuses the send.
- **The human picks the media.** Nothing is generated, trimmed or cropped. The only change Katniss may make to a picked file is a
  re-encode the human asks for ("Make compatible", A15.2), shown before it is used.
- **Privacy** (§1.6, §1.10): redaction before every model call. Before sending, each platform's final text goes through the secret
  detector (a hit **blocks**) and the leak check (A15.2, warns). Posts made from Katniss's own data (a feature, commits, PRs) only draw on
  projects the human marked public (D27). Media never go to the model: it gets file names and the human's own description.
- **Agent independent, like A12:** Katniss talks to LinkedIn and X itself (`katniss-connect`, blocking `reqwest`, the keyring through
  `secret-tool`; **no new dependency**: chunks go as raw bytes to LinkedIn and as base64 JSON to X, so `reqwest`'s multipart feature is
  not needed). The model only writes text. No third-party scheduler, no platform MCP server.
- **Idempotent and crash-safe:** one job per (post, platform), key `social-publish:<post_id>:<platform>:<generation>` (the generation goes up on Retry / Send again, so a finished job never blocks the next), I/O lane, needs network.
  Uploaded media ids are kept and reused. Neither API has an idempotency key, so the outcome of an interrupted send is checked, never
  guessed (A15.2 *Publish*).
- **Money is shown before ↵.** X charges per request; the preview shows the estimate, Katniss's own monthly cap refuses a send that
  would cross it (D28), and every charge goes to a ledger.

**Spike A15.0 (first task, with the human; their accounts; ≤ $0.10 of X credits; real posts only with the human's yes and text,
Connections-only on LinkedIn and deleted afterwards if they want):**
- LinkedIn: is `http://127.0.0.1:47823/callback` accepted as a redirect URL in the standard (secret) flow? May a `w_member_social` token
  `GET /rest/videos/{urn}` (status) and `GET /rest/posts/{urn}`? Does a repeat `POST /rest/posts` within ~10 min answer 422 "duplicate of
  <urn>" (the legacy UGC behaviour)? The `commentary` length limit (send 3 001 characters: an error is expected, nothing is posted)?
  Delete with `w_member_social`? What does an unescaped `(` do?
- X: PKCE with the `127.0.0.1` callback; refresh-token rotation; that one media upload shows as one extra Post: Create in the usage
  numbers; what text counts as "contains a URL" for the $0.20 price (a bare `example.com`?); the duplicate-content 403.
- Katniss: does the XDG portal file chooser open above Katniss's panel, and does the panel keep its state while it is open?
- Results go to API-NOTES §5–6, and this section is fixed in the same commit.

### A15.1 Connections (LinkedIn, X)

**Human setup (once; the steps are written to `docs/SOCIAL-SETUP.md` in this step):**
- *LinkedIn:* creating a developer app needs a **LinkedIn Page** the human administers, and the human has none (2026-11-26), so one
  is made first: a *Company* Page from the human's own profile (For Business → Create a Company Page; name, public URL, industry, size,
  type, logo; a Showcase page would need a parent Page). The app is tied to that Page for good, so pick a name that can last. The
  human, as the Page's super admin, approves the app's Page verification request themselves. Add the self-serve products "Share on LinkedIn" (`w_member_social`) and "Sign In with LinkedIn using OpenID Connect" (`openid
  profile`); redirect URL `http://127.0.0.1:47823/callback` (fixed port, `social.oauth_port`).
- *X:* a **new X account made for this** (human, 2026-11-26), and the developer account at console.x.com signed in with that same
  account, so the app's owner is the poster (that is what makes reading back its own posts the owned-read price, $0.001 a post; a
  verified phone number is needed to buy credits); credits bought by the human (no minimum
  purchase is documented; the minimum auto-recharge is $5; the first purchase earns a one-time $20 credit that expires after 3 months);
  a spending limit set in the console as a backstop (reported as not always enforced, so Katniss's own cap is the real guard); the
  use-case text says "personal tool, every post approved by me, AI-assisted drafting" (it is binding); an app of type **Native App**
  (public client, PKCE, no secret) with callback `http://127.0.0.1:47823/callback` and website `https://x.com/<handle>`.

**Sign-in** (reuses the loopback, PKCE and keyring code of `katniss-connect/src/google.rs`):
- *X:* authorization code with PKCE (S256), scopes `tweet.read tweet.write users.read media.write offline.access`. The code must be
  exchanged within 30 s. The access token lives 2 h; the refresh token (~6 months) is **single-use and rotates**, so the new one is written
  to the keyring before the access token is used, and only `katnissd` refreshes (the CLI asks the daemon): two refreshes can't race and
  sign the human out. OAuth 1.0a is not used (X retires it on 2027-01-31).
- *LinkedIn:* authorization code with the client secret (PKCE is not self-serve). The client id and secret go to the keyring when the
  human enters them (`katniss social connect linkedin` reads them from a terminal without echo, or the Settings form). The access token
  lives 60 days and **self-serve apps get no refresh token**: Katniss records the expiry, puts "Reconnect LinkedIn" in the Inbox 7 days
  before, and reconnecting is one browser round trip (LinkedIn skips the consent screen while the human is signed in). Asking for a
  different scope set invalidates earlier tokens, so the scope set is fixed. If the spike shows LinkedIn refuses the `127.0.0.1`
  redirect, the fallback is pasting a token from the Developer Portal's token generator (also 60 days).
- *Identity:* LinkedIn `GET /v2/userinfo` → `sub` → `urn:li:person:<sub>` and the name; X `GET /2/users/me` → id and username. Cached in
  `social_accounts`, never re-read per post.
- *Keyring:* `service katniss key social-linkedin-client-id`, `social-linkedin-client-secret`, `social-x-client-id` (the human stores
  them with `secret-tool`, `docs/SOCIAL-SETUP.md`), `social-linkedin-token`, `social-x-token` (JSON with the expiry). Read at call time,
  never printed or logged. The A15.0 spike (`scripts/a15-spike.py`) uses the same keys, so its sign-ins carry over.

**Onboarding** (`katniss social setup`, Katniss "Set up social"; can be run again): (1) connect LinkedIn; (2) connect X (skippable);
(3) **pick the public projects** (D27): every Katniss project with its last activity, none ticked, excluded projects not listed; the
choice is `projects.public` and changes later in Settings or with `katniss projects public <project> on|off`; (4) build the persona (A15.3)
now or later.

**Profiles:** `[social.profiles.dev]` is the default (`social.default_profile = "dev"`): the accounts it posts to, the platforms ticked
by default, its persona (A15.3). One profile is used now; more profiles are config, not code.

**Settings → Integrations:** cards *LinkedIn* and *X*: connected as whom, token expiry, last post, problems; Connect / Reconnect /
Disconnect (removes the keyring entries and links to the platform's page for revoking the app). The X card shows the month's spend
against the cap. **CLI:** `katniss social connect linkedin` (asks for the app's client id and secret on the terminal the first time, without echo for the secret), `katniss social status`, `katniss social disconnect linkedin [--forget-app]`, `katniss social setup`, `katniss social projects`. Where secrets live: `social.secrets = "keyring"` (default) or `"file"` (0600 files under `~/.config/katniss/secrets/`, for a machine without a keyring, and the tests).
`katniss doctor` gets a `social` line (connected, expiry, the pinned LinkedIn version's sunset, ffprobe present).

**Proof of write access (the smallest slice of A15.2):** a text-only post as written, through the same pending action and publish
job A15.2 uses.

**Tests (fake LinkedIn and X servers, like the fake Jira):** both token exchanges; X refresh rotation (the old refresh token is refused
after use; a crash between refresh and keyring write leaves a valid token because the write comes first); LinkedIn's expiry gives one
Inbox item 7 days before, not one per day; a 401 is a "Reconnect" warning, not a crash; disconnect empties the keyring entries.

**Acceptance:** both accounts connected from Settings and from the CLI; `katniss social status` shows the name/handle and expiry; one
text post written and approved by the human appears on both, with both URLs in PROGRESS.

### A15.2 Posting: text, images, video

**Built 2026-11-27 (step 2, LinkedIn only):** the Katniss command and view **Posts** (scopes Write · Waiting · Sent · Problems),
specified in Katniss's design system `06-views-katniss.md` §Posts (Katniss branch `ds-posts`, docs only). The composer's *Media* is a
`tags` field whose choices are the newest pictures and videos of `social.media_dirs` (op `social_media`; a full path can be typed),
and a waiting post's Ctrl+2 pushes the **Recent media** grid (`ext-ui-4`); the XDG portal picker is not built. *How* and *Feature*
join the form with the AI modes; X's fields come with A15.5. Every action is an `katnissd` op (VOICE.md V1; rows in
`docs/CAPABILITIES.md`). The text below is the original plan.

**Composer (Katniss command and view "Post"; existing field kinds, no Katniss change):**
- Fields: *Text* (multiline); *How* (choice: As written · Polish in my voice · Write from my prompt · About a feature); *Feature*
  (searchable choice of features of public projects, newest first; used with "About a feature"); *Platforms* (tags: LinkedIn, X; the
  profile's defaults filled in); *Media* (readonly: the picked files); *Alt text* (multiline, one line per image); *LinkedIn visibility*
  (choice: Public · Connections).
- Picking media: "Add media…" opens the desktop file chooser through the XDG portal (`org.freedesktop.portal.FileChooser` over `zbus`;
  this machine has the GTK portal; filters images and videos, several files); "Recent media" pushes a grid view of the newest images and
  videos in `social.media_dirs` (default `~/Pictures`, `~/Videos`) with thumbnails; a path can also be typed. If the spike shows the
  portal misbehaves over the panel, the grid and the typed path are the way.
- Ctrl+↵ *Preview* builds the draft. The preview has one card per platform: the exact text (X with its weighted count, "231/280"),
  the media (images as `image` blocks; a video as one frame taken by ffmpeg, with duration, size and resolution), the warnings, and X's
  estimated cost. Actions: Edit LinkedIn text (Ctrl+1), Edit X text (Ctrl+2), Rewrite (Ctrl+R, a new model call), Save draft (Ctrl+S),
  Send (↵), Discard.
- View "Posts": chips Drafts · Sent · Problems; a row lists its platforms with their state; Ctrl+3 opens the live post.
- CLI: `katniss post [--to linkedin,x] [--as-written|--polish|--prompt|--feature <id>] [--media <file>…] [--alt <text>…] <text|->`
  prints the preview and asks for a typed yes on a terminal (like `pending confirm`); `katniss post list|show|retry|delete`.
- MCP (D25): `draft_post` (text or prompt, platforms, media paths) creates a draft that shows in "Posts" and the Inbox. Agents can't
  send, retry or delete.

**Text modes:**
- *As written:* the human's text, unchanged except the per-platform mechanics (LinkedIn's escaping at send). Too long for X: the preview
  says so, and X is dropped or the text shortened (by hand, or "Shorten for X", one model call).
- *Polish in my voice*, *Write from my prompt*, *About a feature:* one call (`synth`, Sonnet, medium) with the profile's persona (A15.3),
  the brief, the platforms, the human's media descriptions and, for a feature, its redacted note, commit messages and PR titles and
  bodies (public projects only). Output JSON `{linkedin:{text}, x:{text}, notes}`, validated in Rust; then the deterministic checks;
  then one critic call (Haiku, low) that compares each text with the persona and the list of AI tells and answers "ok" or a rewrite with
  reasons (at most one rewrite). So 2 calls per draft, 3 with a rewrite; the composer says so before the first. Usage guard as §1.7.
- The model writes only from the brief and the sources: numbers, names and claims in its output that aren't in the inputs are flagged
  in the preview.

**Deterministic checks (each a unit-tested function):**
- Length: X weighted characters (twitter-text v3 rules: the Latin ranges count 1, other code points and emoji 2, every URL 23, text
  NFC-normalized) against 280, or the Premium limit when `social.x.premium = true`; LinkedIn ≤ 3 000 characters (the legacy limit; the
  Posts API publishes none, the spike checks it).
- X: any URL in the text makes the post cost $0.20 instead of $0.015 (shown); programmatic @mentions of people not already in the
  conversation are restricted (warned); at most one cashtag; quote posts are not offered (removed from the API in April 2026).
- Persona rules (`rules.toml`, A15.3): banned phrases, hashtag and emoji limits.
- Leak check (warns; never changes text silently): names of projects not marked public, Jira keys and names that only appear in the
  Slack, Gmail or Jira stores, people from `people` (a person is named in public only with the human's say-so), email addresses, private
  hosts (`social.private_hosts`, seeded from the project remotes' hosts and the Acme domains), paths under `$HOME`. Secrets (§1.6)
  **block**.

**Media checks** (ffprobe for video and the image header for images; ffmpeg/ffprobe are system tools already installed):

| | LinkedIn | X (account without Premium) |
|---|---|---|
| Images | JPG, PNG, GIF; < 36 152 320 px; 1, or 2–20 as a multi-image post; alt text ≤ 4 086 chars | JPG, PNG, WEBP ≤ 5 MB; GIF ≤ 15 MB, ≤ 1280×1080, ≤ 350 frames; at most 4 images or 1 GIF; alt text ≤ 1 000 chars |
| Video | MP4, 3 s – 15 min, ≤ 500 MB (the safe range: the docs disagree, up to 30 min / 5 GB); title | H.264 High + AAC-LC, yuv420p, ≤ 60 fps, aspect 1:3 – 3:1, 0.5 s – 20 min, ≤ 8 GB |
| Mixing | images or one video, never both | 1–4 images, or 1 GIF, or 1 video |

- A file outside a platform's limits unticks that platform with the reason. For format or codec problems only, "Make compatible"
  re-encodes with ffmpeg (H.264 High, AAC-LC, yuv420p, MP4, same length and frame size) into `~/.cache/katniss/social/` and shows the
  result first. Nothing is trimmed or cropped.
- More than 4 images with X ticked: the preview asks whether X gets the first 4 or none.

**Publish (after ↵):**
- Each target moves through persisted states, so a crash, sleep or lost network resumes instead of repeating: `queued → uploading →
  media_ready → sending → posted | failed | unknown`.
- *X:* images by the one-request upload; a video by `POST /2/media/upload/initialize` → `/{id}/append` (≤ 4 MB segments, base64 JSON)
  → `/{id}/finalize` → status polls after `check_after_secs` until `succeeded`; alt text by `POST /2/media/metadata`; then `POST /2/tweets
  {text, media:{media_ids}}` → `https://x.com/<username>/status/<id>`. Each uploaded media item is billed like a post, so media ids are
  kept (valid 24 h) and never uploaded again within that window, and the appended segment numbers are kept so a video resumes.
- *LinkedIn:* images by `POST /rest/images?action=initializeUpload` + PUT (several images: `multiImage`); a video by `POST
  /rest/videos?action=initializeUpload` (size) + PUT of each part in the byte ranges LinkedIn returns (no auth header; ETags kept in part
  order) + `finalizeUpload`; then wait until the video is AVAILABLE (status GET if the spike allows it, otherwise by retrying the post on
  `MEDIA_ASSET_WAITING_UPLOAD` / processing errors, which create nothing); then `POST /rest/posts` with `Linkedin-Version` (pinned in
  config to the newest active version at build time; `doctor` warns 60 days before its sunset) and `X-Restli-Protocol-Version: 2.0.0` →
  `x-restli-id` → `https://www.linkedin.com/feed/update/<urn>/`. `commentary` is escaped for the little-text format: every reserved
  character `| { } @ [ ] ( ) < > # \ * _ ~` gets a backslash (a reported failure mode is the text silently cut at the first `(`).
- **An interrupted send** (crash, timeout or sleep after `sending` was written): *X* reads the account's last 5 posts since `sending_at`
  ($0.001 each) and matches the normalized text: found → `posted`; not found → sent again once. *LinkedIn*: a self-serve app can't list
  the member's posts and a blind retry could post twice, so the target becomes `unknown` and the Inbox asks "Did it post?" with a link to
  the human's activity page and *It posted* (optionally paste the URL) / *Send again*. If the spike shows a repeat within ~10 minutes is
  answered with 422 "duplicate of <urn>", a retry inside that window becomes automatic.
- Errors: 401 → Reconnect warning; X 402 (credits used up) → Inbox "Add X credits", target `failed`, no retry; X 403 (duplicate, "not
  permitted") → `failed` with the message and **never retried** (X staff warn against repeated 403s); 429 → wait for the reset; 5xx and
  network errors → the §1.4 backoff. One platform failing never stops the other; *Retry* re-runs only the failed targets.
- Island: one activity per post while it uploads ("Uploading to LinkedIn · 42 %"), ending with the links, through Katniss as the meeting
  activities are.
- Ledger: `social_spend(ts, platform, post_id, kind, usd)` from the price list in config (`social.x.prices`, so a price change is a
  config edit). The month's total against `social.x.monthly_cap_usd` (D28) refuses a send that would cross it, with the reason.

**Storage (schema 16, `016_social.sql`; 15 is A16's `todo_links`):** `social_accounts(platform, profile, account_id, handle, name, token_expires_at, status,
updated_at)`, `posts(id, profile, created_by, mode, brief, source_ref, persona_version, state, created_at, updated_at)`,
`post_texts(post_id, platform, draft, final, checks JSON)`, `post_media(post_id, ord, path, sha256, bytes, kind, mime, width, height,
duration_ms, alt)`, `post_targets(post_id, platform, state, remote_media JSON, remote_id, url, sending_at, posted_at, error, cost_usd)`,
`projects.public INTEGER NOT NULL DEFAULT 0` (D27) and `persona_versions`; `social_spend` comes with X (LinkedIn is free). A post's states: `waiting` (its pending action is open: this is what a draft is) → `sending` → `posted` | `partial` | `failed` | `unknown`, or `discarded` / `deleted`. `katniss post delete` (asks first: it removes something public) calls the platform's delete and keeps the row as
`deleted`.

**Tests:** escaping (every reserved character, mentions, URLs, round trip); X weighted counting (cases copied from twitter-text's
conformance file, Apache-2.0, credited); URL detection; every media rule; the leak check on fixtures; the publish state machine on the
fake servers: video chunks and ETags in order, a simulated crash at each state resumes (no second upload, no second X post, `unknown` on
LinkedIn), the 402 / 403 / 429 / 5xx paths, one platform failing while the other posts, run twice → one post per platform; composer →
preview → confirm through `MockPanel`; the model steps with recorded responses only.

**Acceptance:** from Katniss, approved by the human before each ↵: one post as written to both platforms, one AI-polished post with two
images, one post with a video the human picked; URLs and the X ledger in PROGRESS. A send killed during the video upload (`systemctl
--user kill katnissd`) resumes after restart and posts once.

### A15.3 Persona

A persona is how a profile writes: who it is, for whom, about what, how it sounds and what it never does. It lives in
`~/.config/katniss/personas/<profile>/`, is the human's to edit, and every saved version is kept (`persona_versions`, by hash), so a
post records which version wrote it:
- `persona.md`: identity and audience; topics and stances; voice (sentence length, register, humour, language mix, first person);
  structure per platform (LinkedIn: the first line carries it, short paragraphs, how it ends; X: one idea per post); what every post
  carries (what was built, why it matters, one concrete detail); 3–5 example posts.
- `rules.toml`: the deterministic part: banned phrases (seeded with common AI tells such as "excited to announce", "game-changer",
  "delve", "in today's fast-paced world", "Here's the thing", "Let that sink in", runs of 🚀🔥), hashtags per platform (LinkedIn ≤ 3,
  X ≤ 1), emoji policy, em-dash limit, no engagement bait ("Agree?"), no numbers that aren't in the sources.
- `examples/`: posts the human sent (kept automatically, by platform): the few-shot pool for drafting, ≤ 8 per call, best-rated and
  newest first.

Until the persona is built, A15.2's AI modes use a seed: a short `persona.md` the human writes (Katniss offers a 10-line template) and
the seeded `rules.toml`.

**Building it** (one guided flow: Katniss "Build persona", `katniss persona build`):
1. *Material.* **There are no past posts** (human, 2026-11-26: the X account is new; the LinkedIn account has a profile description and
   no posts), so the persona is built from: the LinkedIn headline and About (pasted, or `Profile.csv` from LinkedIn's data export); the
   human's own writing in public projects (READMEs, and the PR descriptions Katniss already holds for projects marked public, D27) and
   any Markdown or text file they point to; and up to ~10 posts by other people the human likes, pasted as **references for shape and
   tone, never copied** (the prompt says so, and a draft sharing a run of 8+ words with a reference is flagged). Read locally, redacted.
   Nothing from Katniss's work log, agent prompts, Slack or mail is used.
2. *Interview:* a form of ~12 questions: who you are in one line; what you build; who should read you; three opinions you'd defend;
   topics you won't post about; words you hate; how you'd tell a friend about your last feature; language mix; emoji and hashtags; how
   a post should end; writers you like reading and why; anything off limits. With no past posts, it ends by asking the human to write
   **two or three quick posts themselves** (two minutes each, about things they built, unpolished): the best sample of their voice.
3. *Synthesis:* one Sonnet call drafts `persona.md` and `rules.toml`, saying which samples each rule came from; the human edits and
   saves.
4. *Calibration (two rounds, because there is no history):* three briefs per round (a feature of a public project, a prompt, an
   as-written text) are drafted for both platforms; the human marks each "sounds like me" or "not me" and edits; after each round one
   call turns that into a proposed diff to `persona.md`, accepted or not. About 7–9 Sonnet calls in all, stated before the flow starts.
- **Learning from edits:** every sent post keeps the model's draft and what the human sent. "Improve persona" (manual, never
  automatic) sends the last N pairs (default 20, redacted) in one call and proposes a diff to `persona.md` and `rules.toml`; nothing
  changes until the human accepts it. With no past posts these edits are the main signal at first, so for the first 30 days the Inbox
  suggests "Improve persona" after every 5 sent posts (still the human's choice).
- **Profile text:** the flow also proposes a LinkedIn headline and About (a rewrite of the current one), and for the new X account a
  display name, bio and a first post introducing it, in the persona's voice, for the human to paste or send through the composer
  (neither API lets this app change the profile).

**Tests:** the material readers (LinkedIn `Profile.csv`; PR bodies and READMEs of public projects only, never of the others; pasted
references) on trimmed, redacted fixtures; the reference-overlap flag; the rules in the
deterministic checks; prompt assembly (persona, ≤ 8 examples, brief) snapshot-tested; the build and improve flows with recorded
responses; a persona file the human edited is never overwritten without an accepted diff.

**Acceptance:** the persona is built from the human's samples and interview; for three new briefs, the human marks at least two of the
drafts per platform "sounds like me" with only small edits (the human's judgement, recorded in PROGRESS with the drafts).

### A15.4 Order and cost
A15.0 spike → A15.1 → A15.2 (as written first, then media, then the AI modes on the seed persona) → A15.3. Each step on its own branch
with fake-server tests and PROGRESS evidence. Model use: 2–3 calls per AI-assisted draft, 7–9 once for the persona, 1 per "Improve
persona". X money: about $0.015 a text post, $0.030 with one image or video (+$0.015 per extra image, +$0.005 per alt text), $0.20 or
more with a link; LinkedIn is free.

### A15.5 Later (not in this phase)
**X** (D26 amendment 2): everything planned above for it (connection with PKCE and rotating refresh tokens, 280-character checks,
media rules, per-post cost, the ledger and the $5 cap of D28), on the same posts and targets.
Instagram (Creator or Business account; with Instagram Login the media must be at a public URL, with Facebook Login and a Page it can be
uploaded directly), YouTube (uploads stay private until Google's audit, so ask for it early), Threads, Bluesky; AI-made images
(rendered cards) and demo videos recorded by an agent in a sandbox with demo data (needs a §1.10 change for screenshots of the demo
screen only); scheduled posts (LinkedIn's terms rule out unattended posting); comments and analytics (LinkedIn's `r_member_social` is
restricted; X reads cost money).

---

## A16. Change with AI (D29)

**Built 2026-11-26 (branch `a16-change-with-ai`), todos first.** The human asked for an AI way to change each task, Katniss-only or
Jira-synced ("add this time log", "add this commit from the project"), with a model chosen in Settings, and said the pattern will be
repeated for other things. The UI is specified in Katniss's design system (`~/Projects/katniss-panel/design/system/06-views-katniss.md` §Change
with AI, branch `ds-change-with-ai` in Katniss, docs only).

### A16.1 The engine (any kind of item)
- **Daemon ops** (`katnissd/src/act/`): `act_info {kind, item}` (title, what it can change, what it reads, warnings; no model call,
  nothing live), `act_plan {kind, item, request, history?}` (one model call; replies `{plan, reply, changes[{label, old?, new, outside}],
  refused[], provider, model, elapsed_ms}`), `act_apply {plan, kind, item}`, `act_discard {plan}`. The item is `item`, not `id`: the
  socket's requests carry their own `id`. None of them is open to an agent's connection (`agent.rs`).
- **One call** (`katniss-llm/src/act.rs`): a fixed system prompt, then TODAY, OPERATIONS (the item's allowed operations, one line each
  with their fields), CONTEXT (JSON the adapter builds) and the last ≤ 4 requests of the conversation, then the request. The schema is
  the same for every kind: `{reply, changes[≤ 12]: {op (enum of the item's operations now), value, minutes, day, ref, note}}` with the
  unused fields null. Class `Act`: routed like Ask (the person waits), model `llm.models.act` (default `sonnet`, Sonnet 5.5; Settings ›
  Agents "Model for Change with AI"), backup agent behind it, `llm_usage.purpose = act-<kind>`, effort low. Redaction runs before it as
  for every call. An answer with an operation outside the enum fails the schema (retried once, then "Couldn't propose").
- **Checked, then shown:** the adapter checks every proposed change against the item (references must be among what CONTEXT offered;
  dates, lengths and statuses valid) and turns it into a diff row; anything else is a "Not proposed: …" line and is never made.
- **Made once:** a proposal is kept in the daemon's memory for 2 h (it is not durable state), scoped to its database. ↵ makes it only
  if the item's fingerprint (its fields, time entries, links, the Jira issue's fields and pending Jira actions) is unchanged since the
  proposal; a new proposal for the same item replaces the waiting one; ↵ twice makes it once. The item's own changes are one SQLite
  transaction (all or none); outside changes (Jira) are then made as pending actions (`created_by = change-with-ai`) and confirmed at once,
  because ↵ on the exact diff is the person's confirmation (D19, D25). One that Jira refuses stays in Jira › Waiting to send.
- **A new kind** is an `Adapter` (`context`, `fingerprint`, `check`, `apply`) registered in `act::adapter`, plus `Shift ↵` on its rows
  (`panel_ext::change_row_action(kind, id)`). The Katniss view (`panel_ext/change.rs`) knows no kind.

### A16.2 Todos
- **Operations:** `set_text`, `set_due`, `set_notes`, `add_note`, `set_status` (open, waiting, done, dropped), `set_waiting_on`, `snooze`,
  `log_time`, `log_time_katniss_only`, `edit_time`, `delete_time`, `link` and `unlink` (a commit or PR). For a todo linked to a Jira issue
  that Katniss holds, with Jira write-back on: `jira_status` (only the statuses Jira offers from where the issue is, read live when the
  proposal is made), `jira_comment`, and `jira_summary | description | priority | labels | story_points | original_estimate |
  remaining_estimate | due`. `log_time` on such a todo also proposes the Jira worklog of the same entry (refused when it would pass
  `daily_worklog_limit_hours`); sending sets the entry's `external_id`, so the sync never sends it again.
- **Rules:** a todo from Jira keeps its words and due date in step with Jira, so `set_text` / `set_due` are refused there with the Jira
  way to do it; time goes on open or waiting todos, on today or a day before, 1 min to 16 h; a running timer, an entry from Jira or one
  already sent is not edited here; a Jira field edit is refused while another edit of that issue waits to be sent (one ↵ must not send
  edits made elsewhere).
- **It reads:** the todo and its last 30 time entries; its linked work; the commits of its project from the last 14 days (≤ 40; every
  project's last 3 days when it has none) plus any commit the request names by hash; the project's 15 latest PRs plus any `#n` named;
  the Jira issue as Katniss holds it.
- **Linked work:** table `todo_links (todo_id, kind, ref, created_at)` (migration 15); `todo_get` / `todo_list` answers carry `links`;
  the todo's detail lists them under "Linked work" (commit link on GitHub when the project is a GitHub repository).
- **Katniss:** `Shift ↵` **Change with AI…** on open and waiting todos (protocol v5 only) pushes the `change` view. Before a request it says
  what it can change and reads; ↵ with text proposes (Thinking "Reading the todo, N time entries, N commits", then the reply, the `diff`,
  "Not proposed", and the hint line); ↵ on an empty field makes it ("Make these N changes"); Ctrl R proposes again; Ctrl Delete throws it
  away. ↵ is decided by the field, not the label Katniss had: text in the field always proposes.

### A16 acceptance
With a fake `claude` and a fake Jira (no model call, nothing sent anywhere real): a request on a todo becomes a checked diff; nothing
changes before ↵; ↵ makes it once (time entry, link, due date) and the other todo's time is untouched; an unknown commit, another todo's
time entry and time in the future are refused; a todo changed after the proposal is not changed; a newer proposal replaces the older;
with write-back on, one ↵ logs the time here and sends the worklog, the move and the field edit to Jira once each (none before ↵); with
write-back off no Jira operation is offered and a model that tries one gets its answer refused; agents can't call any `act_*` op; the
end-to-end test drives it through Katniss's mock Katniss (`change_with_ai_proposes_a_diff_and_enter_on_an_empty_field_makes_it_once`);
the screens were looked at offscreen against the real Katniss panel (`katniss-paneld --mock`).

### A16.3 Later
Adapters for Jira sprint rows, meetings (names, tasks), features, mail drafts and Settings; undo of a made proposal; a voice request
(A10) into the same engine.

---

## A17. Voice assistant: Katniss and Katniss by voice (replaces A10; planned 2026-11-27, nothing built)

The human wants a personal assistant they talk to. They say what they want ("mark the task for the authentication feature done", "send
Jazer a message on Slack with today's Daybook"), and it understands and either does it or asks a question first, using Katniss and
Katniss as the backbone: voice → local speech-to-text → Claude understands → Katniss/Katniss tools → a question or a preview when needed →
done, with spoken replies. A10 (one-shot commands over eight fixed tools) was the first sketch of this; A17 replaces it. The human's
answers are D30 to D36 (2026-11-27): speech-to-text chosen by real-time benchmark, a spoken yes confirms, full Slack access, Katniss's
search results go to the AI, spoken replies, Katniss reached through Katniss, push-to-talk now and a wake word later.

### A17.0 What this machine and the data say (checked 2026-11-27, read-only)
- **The two examples, run against the live MCP:** "auth" matches no open todo. It matches 10 of the 328 *suggested* todos (SSO vendor
  research in acme-platform). The right answer is a question ("No open task about authentication; did you mean one of these
  suggested ones?"), not an action. "Jazer" resolves at once (followed person Jazer Ross, with his DM), but Katniss cannot send to
  Slack (its `slack-mcp` instance is read-only by allow-list, A12.3), and today's Daybook doesn't exist before the evening draft (the
  days list ended at 2026-11-26 at 14:30). Again the right answer is a question: "Send yesterday's, or draft today's now (one model call)?"
  So the hard parts are **resolution, asking, and a few missing capabilities**, not speech.
- **Speech already on the machine:** voxtype 1.1.1 runs as a user service (whisper `base.en`, Insert push-to-talk, types into the focused
  window) and is Omarchy's dictation backend (Alt+Space toggles, Right Alt held). It can use Parakeet TDT 0.6B v3 (not downloaded), which
  covers 25 European languages and **no Hindi**. Katniss's own whisper.cpp build (Vulkan) has large-v3-turbo q5_0 and Silero VAD (D13,
  RTF 0.23; Hindi and Hinglish accuracy never measured). No speech *output* engine is installed (Qt's flite and speechd plugins are
  present, their engines are not).
- **Katniss already has an API for everything it does:** each feature is a socket op (`PROTOCOL.md`: launcher, desk, extension ops), and
  `katniss-paneld` doesn't limit ops by client kind. So Katniss can start timers, launch apps, run system commands, copy snippets and post to the
  Island as any same-user client, **with no Katniss change**.
- **Katniss:** `katnissd` answers 77 ops (on `main`, before A16's `act_*`). Agents may call 51 of them through the MCP's 48 tools. The
  rest are person-only by D25 (confirm, discard, settings, sign-ins, purge, Inbox resolution, jobs, Ask) or serve Katniss's own screens.
- **Claude Code 2.1.326** has `--input-format stream-json` (one long-lived process per conversation, the way T3 Code runs it),
  `--mcp-config`, `--strict-mcp-config`, `--no-session-persistence`, `--setting-sources` and `--tools`.

### A17.1 Principles
1. **Text first, and voice is one input.** The assistant is a conversation engine in `katnissd`. Speech, a typed request in Katniss and
   `katniss assistant "…"` all feed the same turn. Tests drive it with text and a fake `claude` (A16's pattern): no audio and no model.
2. **The model never confirms.** Reads run. Local changes that can be undone run and are shown with Undo. Anything that reaches another
   person, another service or the session (Slack, mail, Jira, shutting down, ending a process) becomes a preview (A12's pending action
   or A16's diff). Only the person confirms it, with ↵, a click on the Island, or a spoken yes that the *host* matches while the preview
   is on screen (D31). As D25 already says for agents, the model's connection has no confirm op.
3. **Ask when unsure.** When two candidates are close, a piece is missing (no Daybook yet), the target is vague, or the action is in the
   `system` class, the assistant asks a question with numbered choices. The person answers by voice ("the second one"), with ↵ on a row,
   or by typing.
4. **One registry, so nothing is missing by accident** (A17.2). "Every tool and option accessible" means every daemon op and every Katniss
   op is either a tool or excluded with a written reason, and a test enforces it. Settings, sign-ins and purges stay excluded on purpose.
5. **Privacy as in §1.10, with D33.** Katniss's search results (files with their matched passages included) may go to Claude, redacted,
   with secret-named files by name only. Clipboard entries go only when the request is about them (D38). Window titles and
   screenshots are never tools. Command audio is deleted after
   transcription. Conversations are kept redacted for `assistant.keep_days` (7) so the person can see what they asked, and never go into
   the vault or the index (D36).
6. **Push-to-talk now, a wake word later (D36).** The capture layer takes a trigger (the key now, a spoken keyword in A17.9), so the wake
   word adds a trigger and changes nothing else.

### A17.2 The capability registry
- One table in `katniss-core` (`capabilities.rs`) holds, per capability: its name, the words the model reads (what it does, when to use
  it), an argument schema, a **class** (below), how to undo it, the surfaces it appears on (`mcp`, `assistant`, `cli`), and what it calls
  (a Katniss daemon op or a Katniss socket op). A8's MCP tool list is generated from it (agents see exactly what they see today), so is
  the assistant's tool list, and `katniss tools` prints it.
- **Coverage test:** every op in `katnissd`'s dispatcher and every request in `katniss_panel_proto` is in the registry or in `EXCLUDED` with a
  reason (for example `config_set`: "settings are the person's own, D25"). A new op without that decision fails CI.
  **As built (2026-11-27, first half):** Katniss doesn't depend on Katniss's crates, so the Katniss side checks a copy of
  `katniss_panel_proto::Op`'s names (`PANEL_OPS`, Katniss `758d802`, 85 ops); a second test compares the copy with the Katniss checkout when
  it is on the machine (not in CI). The dispatcher's ops and `meeting_do`'s actions are read from `katnissd`'s own source. Not built
  yet: generating the MCP tool list and `katniss tools` from the registry (today a test checks that they agree), and `resolve`.
  (Since built: `resolve`; and the assistant's own tool list is generated from the registry, A17.3 "As built".)

| Class | Examples | What the assistant does |
|---|---|---|
| read | search memory, todos, a day, the Slack/mail/Jira stores, running timers, a toggle's state | runs it |
| local | timer start/pause/cancel, todo add/done/snooze (Katniss-only todo), time entry, open a Katniss view, launch an app, Night Light, Do Not Disturb, theme, copy a snippet | runs it; Island "Done · …" with **Undo** for 30 s |
| outside | Slack message, mail, Jira move/comment/edit/worklog, a done todo that moves its Jira issue | a preview; the person confirms |
| system | Log Out, Restart, Shut Down, Sleep, ending a process, locking the keyboard | a preview; the person confirms |
| spend | draft today's Daybook, resummarize | asks first, with the call count |
| person-only | settings, sign-ins, purge/forget, confirming or discarding, social posts (D26) | not a tool |

- **Katniss through Katniss** (the `katniss-panel-link` client; no Katniss change): apps (`apps_query` then `app_launch`), timers (`timer_*`),
  system commands and toggles (`system_commands`, `system_run`; Katniss's own allow-list stays the guard), themes, snippets
  (`snippet_query`, `snippet_paste` with `mode: copy`), the calculator (`calc`), processes (`proc_detail`, `proc_kill` in the system
  class), the keyboard lock, the Island, and opening a view (`omarchy-shell katniss-panel desk …`, or an Island button's `opens` for Katniss's
  views). File search (D33): `search` with the matched passages, which Claude reads and answers from ("the invoice from March says
  …"), and ↵ or "open it" opens the file at the place that matched. **Clipboard history (D38):** `clip_query` (read; ≤ 20 entries,
  text ≤ 2 KB each, redacted again; images and files by kind, source app and name only) and `clip_get` for one entry the person
  picked, used only when the request is about the clipboard ("the link I copied from GitHub", "paste what I copied before lunch");
  `clip_paste` / copy and `clip_pin` are local; deleting an entry is system class; `clip_clear`, `clip_pause` and `clip_import` stay
  the person's. Excluded: `config_set`, `set_hotkey`, index control, model download.
- **New Katniss ops the examples need:**
  - `resolve {text, kinds?}`: ranked candidates with why each matched, across todos of every state (suggested included) and their Jira
    issues, followed Slack people and channels, meeting people, projects, features and meetings. Names also match by a phonetic key, so
    "Jusar" or "Juicer" from speech still finds Jazer. The model calls it as a tool and the host uses it to show choices.
  - **Slack, full access (D32).** Live reads of any conversation through the reading `slack-mcp` instance: `slack_conversations`,
    `slack_messages`, `slack_replies`, `slack_search`, `slack_user`, for anything, not only the followed list (Katniss's store still
    answers first for followed conversations: it is faster and works offline). Writes become a new pending-action kind
    `slack_message` (a DM, a channel or a thread reply, the text, optional files): the assistant creates it, and it is sent only after
    confirmation by a second `slack-mcp` instance started just to send it (its allow-list adds `slack_dm`, `slack_post_message`,
    `slack_upload`; the reading instance stays `SLACK_MCP_READONLY=1`). Reactions and edits: two new `slack-mcp` tools, added at build
    time with a backup of the tool.
  - **Slack and Jira, full control (D42; widens the line above).** Whatever the human's own `slack-mcp` and `jira-mcp` can do, Katniss
    can do: every tool they list is a capability. Checked 2026-11-27: `slack-mcp` has 13 tools (`slack_conversations`, `slack_messages`,
    `slack_replies`, `slack_search`, `slack_history`, `slack_list_channels`, `slack_find_user`, `slack_user`, `slack_status`, `slack_ts`,
    `slack_dm`, `slack_post_message`, `slack_upload`) and `jira-mcp` 37 (search, get, children, epics, my issues, timesheet, worklog
    budget, projects, issue types, priorities, statuses, sprints, versions, transitions and comments lists; create issue, update issue,
    assign, transition, add to sprint, link issues, set estimate, comment add/update/delete, worklog add/update/delete, fix version, create
    and release a version, version driver, delete issue, open board).
    - **Transport:** Katniss starts both servers itself as MCP children (`uv run --directory ~/.local/share/<name> <name>-server`), as
      A12.3 already does for Slack; Jira's sync (A12.2) keeps its REST client. No new dependency, no reimplementation, and a tool added to
      either server later shows up as a new capability for the coverage test to place.
    - **Classes:** every read tool is `read` (runs). Every write is `outside`: one generic pending-action kind per server
      (`slack_call`, `jira_call`: the tool, its arguments, and a rendered preview such as "Create story in AD, Sprint 10: *title*",
      "Move AD-2320 to In Review"), sent on the person's yes by a write instance of that server (Slack's reading instance keeps
      `SLACK_MCP_READONLY=1`; `jira-mcp` gets the same switch, added at build time with a backup of the tool). Deletes (issue, comment,
      worklog) and releasing a version are `system`. `jira_open_board` is `local`. `jira.write_back` and Slack's write switch stay the
      person's, in Settings; when off, the assistant says which switch to turn on.
    - **Several actions in one request** (the human's example, below) become **one combined preview**: each action with what it will
      send, in the order they run, answered with "yes", "yes to all", "only the ticket" or per row. A later action may use an earlier
      one's result (the new issue's key in a T3 prompt and branch name); the host fills it in after the earlier one succeeds, and stops
      the rest if it fails.
    - **Agents on Katniss's MCP** (A8) get the same reads and the same writes as previews, never a confirm (D25).
    - **More Slack (D75, 2026-12-02):** `slack-mcp` grew from 12 to 58 tools (edit and delete a message, reactions, pins, saved items, read marks, channel admin, status, presence, snooze, reminders, files, bookmarks, emoji, user groups, team); deletes, leaving and archiving a channel, and removing someone are `system`; scheduled messages are not possible with the desktop session's token.
  - `day_draft {day}`: drafts today's Daybook now (the evening draft's job, run early; spend class).
  - Markdown → Slack mrkdwn for anything sent from a note (headings become bold, links `<url|text>`, ≤ 4 000 characters; anything longer
    asks which section to send).
  - An undo for each local op (a registry field): cancel the timer, put the todo's status back, delete the time entry, flip the toggle back.
- **Assistant-only tools:** `ask_person {question, choices[]}` (ends the turn; the host shows the choices) and, once A16 is merged,
  `propose {kind, item, request}` into A16's engine for edits of several fields of one item.

### A17.3 The conversation engine (`katnissd`)
- Op `assistant_turn {conversation?, text, source: voice|typed|cli, context?: {view, row}}` streams events on its connection: `heard`,
  `step` ("Reading today's Daybook"), `reply`, `question {choices}`, `proposal {pending ids or diff}`, `done {did, undo}` and `error`.
  `assistant_answer {conversation, choice | text | confirm | cancel}` continues the conversation; `confirm` is accepted only from the
  host's own (non-agent) connection.
- **Fast path, no model:** Katniss's `timer_parse`, Katniss's `todo_parse` and a small grammar ("start/stop recording", "mark this", "stop
  the timer", "open todos / Jira / Inbox", "night light on", "lock the keyboard for 30 seconds"). A certain match runs at once (all of these
  are in the local class). This is how a timer meets A10's ≤ 3 s.
- **Model path:** one long-lived process per conversation:
  `claude -p --input-format stream-json --output-format stream-json --model sonnet --effort low --no-session-persistence
  --setting-sources "" --tools "" --strict-mcp-config --mcp-config <assistant.json>`, with cwd `llm-runs/` (the collector ignores it) and
  `CLAUDE_CONFIG_DIR` as in §1.7. It **starts when the key goes down**, so it is ready by the time the speech is transcribed, and exits after
  3 minutes without a turn. `assistant.json` runs `katniss mcp --scope assistant`: the assistant's tool list, over a new `assistant`
  connection scope in `agent.rs` (an agent's reads and writes, plus Katniss ops, `resolve`, `slack_message` previews, and `day_draft` after
  the person's yes; never confirm). Each tool call is shown as a `step`.
- **What the model gets up front**, to save round trips: today's date and the time, the open todos' titles (≤ 30), the followed people and
  channels, the projects, the running timer, a live recording, and the Katniss view and row the request came from ("mark *this* done").
- **Measured 2026-11-27 (spike S2, `scripts/a17-brain-spike.py`, read only: every write tool removed).** The process was up with
  Katniss's MCP connected 0.49 s after start, with `--tools ""` (32 tools seen, the 48 less the 16 write tools); three turns over
  stdin worked; it exited 0.62 s after stdin closed. Sonnet, effort low, on the human's two examples and a follow-up:
  | Request | Tool calls | Model requests | Turn |
  |---|---|---|---|
  | "mark the task for authentication feature done" | `list_todos` ×3 (auth, login, open) | 4 | 5.2 s |
  | "send a message to jazer on slack with today's daybook report" | `get_day` today, `search_slack` Jazer | 3 | 4.7 s |
  | "ok, use yesterday's then" | `get_day` yesterday | 2 | 3.3 s |
  The tools answered in 0.02–0.11 s; each model round trip costs about 1.3–1.6 s, so **round trips are the latency**. Behaviour was
  right on the second and third (today's Daybook not written → offered a draft from the day's evidence; then a short message from
  yesterday's), but the first guessed the open Jira issue AD-2320 after three searches without mentioning the 10 suggested "auth"
  todos, and the replies were too long to speak. Hence, built into A17: `resolve` (one ranked call instead of several searches), the
  context given up front (below, so "today's Daybook isn't written" needs no call), and the `say`/screen split of A17.5. Five-hour
  utilization went from 0.67 to 0.70 for 9 requests.
  **Haiku 5.5 on the same turns** (human's yes, 7 requests): 6.5 s (three `list_todos`, the same AD-2320 guess), 1.9 s (no lookup at
  all: it said it can't send and offered to fetch today's Daybook, never noticing that it isn't written), 2.8 s (`get_day` yesterday, a
  fair summary). A model round trip costs about the same (≈ 1.5 s), and Haiku was faster only where it skipped the lookups the answer
  needed. **The assistant stays on Sonnet**; latency comes down by making fewer round trips, not by using a smaller model.
- **Model and budget:** `llm.models.assistant` (default `sonnet`, Sonnet 5.5, effort low); the usage guard's "Ask, voice" row (Claude until
  90 %); `llm_usage.purpose = assistant`. A request takes 1 to 4 model turns inside one process.
- **Backup:** when Claude is out (rate-limited, ≥ 90 %, logged out) the fast path still works and the Island says the rest waits for
  Claude. A LiteLLM tool loop over the same registry (OpenAI-style function calling) comes later (A17.8).

- **As built (2026-11-28, branch `a17-engine`; typed input, no voice yet).** `katnissd/src/assistant/`: `engine.rs` (turns,
  states, events), `brain.rs` (the process), `context.rs`, `ack.rs`, `mouth.rs` (voice queue), `undo.rs`, `fast.rs`; the stream
  reading and her system prompt are `katniss-llm/src/assistant.rs`; the cleanup is `katniss-core/src/heard.rs`.
  - **Ops:** `assistant_begin {source?, conversation?}` (the key going down: starts her process, stops a reply playing, sends
    `listening`), `assistant_turn {text, conversation?, source, context?, speak?, dry_run?}`, `assistant_answer {conversation,
    choice | text | confirm | cancel}`, `assistant_stop`, `assistant_undo {conversation}` (30 s), `assistant_list`, `assistant_get`
    (the last two are reads she may call too). Her `ask_person` tool is `assistant_ask`, accepted only on her connection.
  - **Events:** `{event: "assistant", conversation, turn, kind, state: {state, text, steps, choices, buttons, tone}, …}` with
    `kind` heard, step, proposal, speaking, question, done, error, undone, state; `state.state` is one of the eight states. The
    `state` block is what A17.12 plans as `island_post`'s `voice` block. They go to the turn's connection and to `subscribe
    {topics: ["assistant"]}`.
  - **Her tools:** `katniss mcp --scope assistant --conversation N [--dry-run]`: the agents' tools, `ask_person`, and one generated
    tool per capability no agent tool reaches (descriptions are the registry's words plus how far it reaches; the panel's
    `system_run` is one tool). 170 tools, 56 kB (≈ 14 k tokens) before Slack's and Jira's (the human: "all of them, but optimized"; a test keeps
    it under 70 kB). Her connection says `conversation`, so what she runs is seen by the engine: previews (an `outside` op's
    `action`), held `system`/`spend` calls (a held `pending_confirm` joins the preview it would confirm), local changes and
    their undo (`todo_status` restores the status read just before; `todo_add` drops a new todo; `time_start`/`time_add` delete
    the entry; the panel's `timer_start` cancels), and a done Jira-linked todo's move to Done as a preview at once.
  - **The person's answers (D31):** a yes, a no, or a pick ("the second one", "2", the choice's words), typed or said, is matched
    by the host while she waits for one, and runs `pending_confirm` / the held call itself, once; words about a preview ("yes,
    but say staging") go to her, and the old preview is discarded only if she makes a new one. She hears what happened with the
    next message. Her connection gets `forbidden` for `assistant_answer`, `assistant_turn`, `confirm_answer`.
  - **Model:** `llm.models.assistant` (sonnet), `assistant.effort` (low), account `assistant.claude_config_dir` (default the
    omarchy `personal-team-2` dir: the human, 2026-11-28; empty uses `llm.claude_config_dir`), `assistant.idle_secs` (180),
    usage guard's interactive row, `llm_usage.purpose = assistant`. Text before a tool call (streamed as its own line) is a
    spoken step; the last text is the reply, split at `---`. Conversations are kept redacted in `assistant_conversations` /
    `assistant_turns` (migration 018) for `assistant.keep_days` (7).
  - **Voice:** `assistant.speak` (on) for voice and typed turns, the CLI only with `--speak`; through `voice_ops::preview` (the
    warm Qwen persona with voice_warm's cushion, or the sherpa voices), silent during a recorded call. The ack is local; a step is
    spoken only when nothing else waits and ≥ 3 s after the last line; a waiting step is dropped when the reply comes.
  - **Fast path:** a timer with a certain length ("set a 25 minute timer for tea" → the panel's `timer_start`), start/stop
    recording, "stop", "undo that". Opening views and Night Light are not in it yet (no certain op for them).
  - **Tests:** `crates/katniss/tests/assistant.rs` (both acceptance examples, the Jira-linked todo, the fast path, the CLI) with
    `tests/fixtures/fake_claude.py`, which replays recorded turns and makes their tool calls through her real MCP server.
  - **Not yet:** the S2 re-measurement on the real model (≤ 2 model requests, ≤ 3 s per turn; needs model calls, asked first);
    a new turn while her model is still thinking answers `busy` (the key stops her voice, not her thinking); "only the ticket"
    for a combined preview (yes and no apply to all); A17.11's last-15-minutes context, `voice_aliases` and the 30-minute summary
    after the process exits; the LiteLLM backup.

### A17.4 Ears: capture and speech-to-text
**As built (2026-11-29, branch `a17-face`):** `crates/katnissd/src/ears.rs`, ops `listen_start` / `listen_stop` /
`listen_cancel` (`katniss listen …`; `voice_stop` was taken by the voice preview). `pw-record` streams raw 16 kHz mono to a
pipe: the audio never touches the disk (stricter than the 0600 file above). The warm ears are `native/katniss-hear.c`
(`native/hear.sh`), linking the meetings' whisper.cpp: turbo, `-l en`, window cut to the clip, no prompt, Silero VAD
first (whisper.cpp's own), `max_tokens` 6/s + 16, one segment; they report the speech segments and the words whisper was
least sure of (A17.11 part 1). Measured: load 0.96 s; an 11 s clip in 0.85–0.93 s warm; silence rejected in 8–15 ms. A
span spoken during a recorded call is written to the recording's `assistant-spans.json` and its `me` lines are dropped
from that meeting's transcript (tested). No speech or whisper's silence words → "I didn't catch that", nothing runs.
**Found:** the installed meetings `whisper-cli` can't start: its RUNPATH still points at the removed
`~/.cache/almanac-build` (D47's rename); `katniss-hear` links the ggml libraries itself so it doesn't depend on it.

- Holding the key runs `pw-record --rate 16000 --channels 1 --format s16` on the default source (A6's capture code) into
  `$XDG_RUNTIME_DIR/katniss/voice/<id>.wav` (0600). Release ends it; it stops at 60 s; Silero VAD trims the silence; the file is deleted
  after transcription.
- **Speed, measured 2026-11-27 (D30; spike S1's speed half).** Six clips of 3 to 13 s: five cut from the human's own track of a real call
  (laptop mic, English and Hinglish, cut mid-sentence) and whisper.cpp's public `jfk.wav`. Each was timed from a new process ("cold":
  the model loads, then transcribes, which is what push-to-talk pays with no warm worker) and with the model already loaded ("warm").
  The GPU was shared with Katniss's indexer, as it is in daily use. Rerun with `scripts/a17-stt-bench.py <clips dir>` (the clips are the human's voice and stay out of the repo).

  | Engine | Cold | Warm | Hinglish | Notes |
  |---|---|---|---|---|
  | whisper large-v3-turbo q5_0, Vulkan, language `auto` (as the meetings run it) | 4.6–8.4 s | 3.9–7.2 s | Devanagari, and slower for it | always encodes 30 s; too slow for requests |
  | turbo, `-l en`, 30 s window | 2.4–2.7 s (one 6.9 s) | 1.5–2.1 s | Latin script; translates some Hindi | |
  | **turbo, `-l en`, window cut to the clip (`-ac`)** | **0.8–1.6 s** | **0.3–1.3 s** | Latin script ("Haan, I am…"); translates some Hindi | best whisper; sometimes repeats the last words |
  | **Parakeet TDT 0.6B v3 int8, CPU (voxtype's ONNX build)** | 2.5–3.2 s (2.39 s of it is loading) | **≈ 0.1–0.7 s** | drops or anglicizes Hindi words | GPU left free; no Hindi at all |
  | whisper base.en, Vulkan | 0.7–3.4 s | 0.3–2.6 s | no | made up a sentence on one clip |
  | whisper small q5_1, `auto` | 1.5–20.6 s | broke | — | looped on syllables ("आद आद…"); dropped |

  So the human was right: large whisper as the meetings use it is too slow. But turbo forced to English with a short window, and
  Parakeet once loaded, are both under about 1.3 s for a 3 to 13 s request.
- **Accuracy on the human's own requests, 2026-11-27 (S1's accuracy half, D39).** 21 requests recorded with
  `scripts/a17-voice-requests.py` on the laptop mic: 10 English, 8 Hinglish, 2 Hindi, 1 of their own (English with a Hinglish phrase).
  - **Hinglish and Hindi failed on every engine.** `-l en` translated or made up words ("Ek ghante ka timer laga do" → "I will show you
    how to make it"), `-l auto` and `-l hi` wrote Devanagari that garbled the English words in it, and Parakeet returned nothing. Hence
    D39: English only for now.
  - **English, 11 requests, after the cleanup below** (key terms / names / all right / warm p50 and p90):
    | Engine | Terms | Names | All right | Warm p50 / p90 |
    |---|---|---|---|---|
    | **turbo `-l en`, short window, no prompt** | 29/29 | 2/2 | **11/11** | **0.67 / 2.16 s** |
    | turbo `-l en`, short window + name prompt | 29/29 | 2/2 | 11/11 | 2.44 / 5.67 s (loops; one request 16 s) |
    | turbo `-l en`, 30 s window + name prompt | 29/29 | 2/2 | 11/11 | 2.36 / 2.74 s |
    | turbo `-l en`, window + 3 s, `-mc 0` (which also drops the prompt) | 28/29 | 2/2 | 10/11 | 0.59 / 0.74 s |
    | Parakeet v3 (first round, before the cleanup existed) | — | 1/6 | — | 0.64 / 1.30 s; worst at names, dropped |
    Before the cleanup the plain short window had 27 of 31 terms and names; the misses were all near-misses of known words.
- **Engine (D39): whisper large-v3-turbo, `-l en`, window cut to the clip, no prompt, kept warm,** then the cleanup. The name prompt
  made names right on its own but made whisper loop (the same sentence up to 16 times) and cost 2–5 s; the cleanup gets the same names
  for nothing. The loops that remain without a prompt are cut at the source in `katniss-voice`: at most ~6 tokens per second of
  audio + 16 (`max_tokens`), `single_segment`, and decoding stops when a sentence repeats.
- **Cleanup before Claude sees the words** (`cleanup()` in the spike script, ported to Rust in A17.4 with its cases as unit tests):
  1. Repeats: a sentence said twice in a row, one word said 3+ times, or a run of 3–12 words said twice, is kept once ("very very" and
     "light light" are left for step 2).
  2. Jira keys: a number that belongs to exactly one known key becomes that key ("ARI 23-20", "2320" → AD-2320).
  3. Known words: names of followed people and meeting people, projects, features, the sprint's Jira keys, and command words (Jira,
     Slack, Daybook, Katniss, Katniss, Inbox, night light, do not disturb, keep awake, …). A word is replaced only when whisper took it
     for a name (capitalized, not starting a sentence) and it is close in spelling (≥ 0.72) or sounds the same (same consonants:
     "Jazair" → Jazer); a phrase needs ≥ 0.9 ("light light" → night light). "the stack", "the light is on" are never touched.
  4. Claude still gets the vocabulary in its context, and `resolve` matches what is left ("Slay" → Slack by context).
  Measured on the 11 English requests: every name, key and command word right after it ("Zira" → Jira, "Mikrankh" → Mikrank).
- **Names still need a bigger sample:** the English set had 2 names, 1 Jira key, 1 PR, 1 project. `record --set names` (15 requests,
  each with a different person, project, Jira key or PR from the human's data, plus command words and a clipboard request) is the check;
  gate: names and keys right in ≥ 14 of 15.
- **Kept warm, D4 kept in spirit.** Cold loading costs 0.5 to 2.4 s, so the model loads when the talk key goes down (in parallel with
  the speech) and stays loaded in a voice helper until 5 minutes without a request, then the process exits and the memory is returned.
  The helper is native, like `katniss-diarize`: `katniss-voice`, linking libwhisper (Katniss's whisper.cpp build) and the sherpa-onnx C
  API (D21: Silero VAD, keyword spotting in A17.9), and it runs Piper for the spoken replies (A17.5, D37); no Cargo dependency.
- **Not understood → said so:** a transcript with no known command word, name or verb Claude can act on gets "I didn't catch that",
  with the transcript on the Island, instead of a guess (D39).
- **Dictation stays as it is:** voxtype keeps Alt+Space and Right Alt for typing into windows; the assistant has its own key.
- **During a call recording** the command is also on the meeting's `me` track. The assistant marks its span, and A6.5 leaves the span out
  of the transcript (tested with a fixture).

### A17.5 Face: the Island and the Katniss Assistant view
**As built (2026-11-29, branch `a17-face`):** the Island part is A17.12's VoiceIsland. The Assistant view is
`crates/katniss/src/panel_ext/assistant.rs` (command "Talk to Katniss"; views `assistant` and `conversation`, specified in
`design/system/06-views-katniss.md` → Assistant), live from a subscription to her turns; both declare `presence: "voice"`
and the panel draws her filament on the search bar's hairline (`VoiceFilament.qml`). Spoken replies were already built
(A17.13); their speech levels now go to the light, stamped with when they are heard.

- **Island** activity `katniss.voice`: "Listening" (the level as its progress) → "Heard: <transcript>" (so mistakes are visible) → the
  steps → the outcome. The outcome is "Done · Timer 25:00 tea" with Undo, a question with up to three choices, or "Send to Jazer?" with
  Send · Show · Cancel. Titles stop at 120 characters, so the full text lives in the Katniss view (Show is `opens {ext: "katniss",
  view_id: "assistant"}`).
- **Katniss view `assistant`** (in Katniss's extension; the design goes into Katniss's design system first, on a docs-only Katniss branch
  as `ds-change-with-ai` did): the conversation, questions as rows (↵ picks one), previews as A16's diff block or the pending action's
  text, and Undo for what was done. Typing in the field continues the conversation, and a Katniss command "Assistant" opens the view for
  typed use.
- **Spoken replies (D34).** Every turn carries two texts: `say` (one or two sentences, written to be heard: no IDs, no URLs, numbers in
  words) and the full text for the screen. `say` is spoken on this machine and played with `pw-play` while the Island shows it.
  - **Engine, measured 2026-11-27 (spike S1b, `scripts/a17-tts-bench.py`; samples in `~/.local/share/katniss/voice-bench/tts-samples-2/`):**
    | Voice | Runtime | First sound, warm | Cold | Speed (warm RTF) | What whisper heard back |
    |---|---|---|---|---|---|
    | Kokoro `af_heart`, `bm_george` (int8) | sherpa-onnx 2.0.3 | 1.9–5.8 s | 3.4–7.5 s | 0.8–1.3 (≈ real time) | English right; Hinglish loses every word outside its English lexicon ("Rahul message. Ka day book.") |
    | Kokoro `hf_alpha`, `hm_omega` (Hindi) | sherpa-onnx 2.0.3 | — | — | — | noise (whisper heard Japanese): sherpa-onnx ≥ 2.0 has no espeak-ng, so no Hindi |
    | **Piper `en_US-lessac-medium`** | Piper 2023.11.14-2 (espeak-ng inside) | **0.12–0.35 s** | 0.48–0.61 s | 0.04–0.10 | English right, "FusionAuth" and "Auth0" included |
    | Piper `en_US-ryan-high` | Piper | 0.58–1.67 s | 0.94–1.79 s | 0.26–0.30 | (higher quality, 4–6× slower) |
    | **Piper `hi_IN-pratham-medium`, `hi_IN-priyamvada-medium`** | Piper | **0.21–0.39 s** | 0.63–0.79 s | 0.05–0.07 | Hindi in Devanagari right; Latin-script Hinglish garbled |
    Piper/Kitten voices inside sherpa-onnx 2.0.3 don't run at all without an external phonemizer. So: **Piper's standalone binary**
    (D37) with **one English voice, `en_US-lessac-medium`** (until A17.11's S6 picks Katniss's female voice, D45), kept loaded in the voice helper (`--output-raw` to `pw-play`); Kokoro
    dropped.
  - **The speaker is English only (the human, D37),** like the listening (D39). No Hindi voice is installed. `en_US-ryan-high` (fuller, 4–6× slower) can be chosen in Settings (`assistant.voice`).
  - It speaks sentence by sentence as the reply streams, so the first sentence plays before the rest is written.
  - Holding the talk key stops it at once (barge-in), and so does the Island's Stop.
  - While a call is being recorded it doesn't speak (it would be in the recording and in the room), and the reply is text only. Do Not
    Disturb does the same. The volume is the system's.
  - The voice process is the same long-lived helper as speech-to-text (A17.4), so the model is loaded once and exits with it.
- **Answering a question:** hold the key again; the mic never opens by itself (until A17.9).

### A17.12 The living Island: an animated face while she listens and talks (D48; planned 2026-11-28, nothing built)
**As built (2026-11-29, branch `a17-face`; design first in Claude Design, "Katniss — Living Island & Assistant"):**
`ui/qml/Katniss/VoiceIsland.qml` with two GPU shaders (`shaders/ribbon.frag`, `edge.frag`), the activity `katniss.voice`
posted by `crates/katnissd/src/face.rs` (its `voice` block behind `island-voice`; buttons are the ops), `voice_level` (mic
from the ears, speech from the player stamped with when it is heard). Every state in `design/system/components/VoiceIsland`
renders offscreen (OpenGL RHI) and is checked (`ui/harness/island/check.py`, 23 checks); `scripts/assistant-shots.py`
renders view and face in 4 themes. Not done: spikes I1 (live frame time/CPU on the Arc), I2 (edge glow, not built),
I3 (sync measured against the speaker loopback), and the human's sign-off of the look.

The human asked for a proper phase: while the person talks to Katniss, the Island at the top of the screen becomes her face.
It grows out of its resting pill, moves with the person's voice while she listens, breathes while she works, glows with her
own voice while she speaks, shows the words as they are said, and folds back when she is done. The feel is that of the newest
phone assistants (a calm, living light rather than a spinner), but **the look is our own**: colours come from the Omarchy theme
through `Tokens`, shapes and motion from our design system. No other product's artwork, colours or animation are copied.
A17.5's Island text (titles, buttons, the 120-character limit) is the content; this phase is how it looks and moves.

_A21 (D55) lifts this table's size limits (three lines, 120 characters): answers with something to show open a card in the console._

**What the person sees, state by state** (one Island activity `katniss.voice` that changes shape, never a stack of toasts):
| State | Shape | Motion | Content |
|---|---|---|---|
| Rest | the normal Island pill (or nothing) | still | — |
| Summoned (key down, later the wake word) | the pill widens into a rounded bar in ≤ 180 ms (spring, the Island's own) | a soft light enters from both ends | her name, quietly |
| Listening | wide bar | a flowing ribbon of light whose height and brightness follow the mic level, 30 Hz | "Listening…", then the words heard (A17.4) |
| Heard | bar, one line taller | the ribbon settles | the transcript as heard, so a mishearing is visible (A17.5) |
| Working | bar | a slow breathing shimmer travels along the edge (no spinner); each step appears as a short line that fades up | "Checking your todos and Jira." (her spoken step) |
| Speaking | grows to fit 1–3 lines (max 3, then "Show") | the light pulses with her own voice: the envelope of the audio she is playing, aligned to playback time, not to generation | the spoken part, revealed word by word in step with her voice |
| Asking | bar with up to 3 choices | ribbon calm, the choices glow once | "Sasha or Mikrank?" · ↵ / 1–3 / click / say it |
| Confirm | bar with Send · Show · Cancel | still, accent edge | "Send this to Jazer?" (preview in the Assistant view) |
| Done | shrinks to a pill with a check, 2 s | the light drains to the check | "Timer 25:00 tea" · Undo for 30 s |
| Error / can't | bar, warning tone | one gentle shake, never repeated | the reason in words |

- **Interruptions:** holding the key while she speaks stops her within 100 ms (A17 acceptance) and the Island snaps back to
  Listening; Esc or the Island's Stop ends the turn; a click on the bar opens the Assistant view.
- **Optional edge glow** (setting `assistant.edge_glow`, off by default until spike I2 says it is cheap): a thin light around the
  screen edge while she listens and speaks, from a click-through layer-shell surface. Never over a fullscreen window, never during
  a screen share or a recorded call.
- **Quiet cases:** Do Not Disturb and a recorded call keep the Island text-only and still (no light show, no sound: A17.5).
  "Reduce motion" (the design system's existing switch) replaces flowing light with a still glow whose brightness steps.

**Where it is built** (one project, D47): the drawing is the panel's (`ui/qml/Katniss/Island*.qml`, a `VoiceIsland` component made
of `ShaderEffect`s, so the GPU does the work), the state is `katnissd`'s (A17.3), the levels come from the voice helper (A17.4's mic,
`voice_warm`'s playback). The Island learns one new activity kind instead of growing a second Island:
- `island_post` gains an additive `voice` block (behind a new `hello` capability `island-voice`; older panels show the plain
  activity as today): `{state, text, steps[], choices[], buttons[], tone}`.
- A new event topic `voice_level` on the panel's `subscribe`: `{source: "mic"|"speech", level: 0…1, t}`, coalesced to ≤ 30/s, sent
  only while a turn is open. Speech levels are computed from the PCM frames `voice_warm` hands to `pw-play`, stamped with when they
  will be heard, so the light matches the sound.
- Word-by-word text: the TTS gives no word times, so the reveal follows her measured characters per second (the running estimate
  `voice_warm` already keeps) and is corrected at each chunk; the full text is always in the Assistant view.
- Every button is an op (D40): `assistant_stop`, `assistant_answer {choice}`, `assistant_confirm`, `assistant_undo` in the registry,
  so the Island, the keys, the CLI and her voice all do the same thing.

**Design system first** (as `ds-change-with-ai` did): `design/system/01-anatomy.md` (the Island's voice shapes and sizes),
`03-motion.md` (the voice springs and the light's speeds, as `Motion` tokens), `components/` (a `VoiceIsland` spec with every state
in light and dark), and the colours as theme-derived `Tokens` (the accent and its glow), checked by `ds-lint`. The human signs off
the look from offscreen screenshots before it is built into the live Island.

**Spikes (before building):**
- **I1, the light:** a `VoiceIsland` prototype in the offscreen harness driven by recorded mic and speech levels; measure frame
  time and CPU at 1920×1200 ×1.25 on the Arc. Gate: 60 fps (p95 frame ≤ 16.7 ms), ≤ 3 % of one core while animating, 0 % and no
  running animations at rest; and it reads as calm, not flashy, to the human (screenshots and a short screen recording).
- **I2, the edge glow:** a full-screen click-through layer-shell surface in omarchy-shell (Quickshell `PanelWindow`, empty input
  mask): does it cost GPU time when idle, and does it stay out of fullscreen windows and screen shares? Decides whether the setting
  ships.
- **I3, sync:** speech light and word reveal against the actual sound (record the speaker loopback in a short test): drift
  ≤ 80 ms over a 15 s reply.

**Acceptance:**
- Every state above appears in the offscreen harness in 4 themes (light and dark), and in `ui/harness/check.py`; keys pass the keymap
  check; ds-lint clean.
- Live, run by the human: summon to the first moving light ≤ 180 ms after the key; the ribbon visibly follows the voice; she starts
  speaking and the light moves within 50 ms of the sound; barge-in stops sound and light ≤ 100 ms; Done folds away by itself.
- I1's budgets hold on the live Island; at rest the panel's CPU is what it is today.
- Recorded call and Do Not Disturb: no animation and no sound (a test drives both).
- Older panel without `island-voice`: the plain A17.5 activity, unchanged.

### A17.6 Keys and setup
**Changed 2026-11-29:** Omarchy now binds Super+Alt+Space to Apps, so the talk key is **Super+Alt+A** (free), bound with
Omarchy's `o.bind_hold` (press `katniss listen start`, release `katniss listen stop`) in `keys_lua()`; `katniss setup keys`
writes it after asking. Not written live yet.

Hold **Super+Alt+Space** to talk (A10's key, free today: Omarchy's dictation has Alt+Space and Right Alt, Katniss has Super+Alt+R/M).
`katniss voice start|stop|cancel` serves other bindings. `katniss setup keys` writes the bind into `~/.config/hypr/katniss.lua` after
asking, with a backup (CLAUDE.md).

### A17.7 Spikes (before A17.4)
- **S0, nothing built:** the human tries both examples and ten more in a Claude Code session that has Katniss's MCP, speaking through
  Omarchy's dictation (Alt+Space). Note which tools were missing and where resolution failed. It costs only the human's own turns.
- **S1, speech: done** for speed and for the main set (A17.4): English 11/11 right after the cleanup at 0.67 s warm p50; Hinglish and
  Hindi out (D39). Still to do: the names set (`record --set names`, then `analyze`), gate ≥ 14 of 15 with names and keys right.
- **How to run S1's accuracy half** (`scripts/a17-voice-requests.py`): `list` shows the 20 requests filled with the human's people,
  projects, Jira keys and PRs (read from katnissd over an agent connection, so none are in the repo); `record` walks through them (Enter
  starts, Enter stops; redo, play back, skip, quit and resume; 3 free requests of their own) into
  `~/.local/share/katniss/voice-bench/<session>/`; `analyze` runs the chosen engine and the two name-prompt versions, applies the
  cleanup, scores key terms and names, times warm and cold, and writes `results.md`, which the agent then reads for meaning; `rescore`
  re-applies a changed cleanup to the saved transcripts without running whisper again; `--set names` is the names-only set.
- **S1b, voice out: done** (A17.5's table). The human approved Piper with one English voice (D37).
- **S2, brain: done** on Sonnet and Haiku (A17.3). Next measurement: the same turns on Sonnet with `resolve` and the up-front context,
  once A17.2 and A17.3 exist (target: ≤ 2 model requests and ≤ 3 s for each of the three turns).
  **Measured 2026-11-28 (A17.3 installed, `katniss assistant --dry-run`, Sonnet on `personal-team-2`): not met.** 3 model
  requests in every turn, 8.5 s / 8.6 s / 5.4 s per turn (model 6.2 / 6.5 / 5.4 s); behaviour right in all three (the
  authentication question with the suggested todos as choices; today's draft Daybook used; Slack write-back off named).
  `ask_person` and a refused tool each cost one more round trip; 124–166 k input tokens a turn (mostly cached). PROGRESS has
  the table.
  **Re-measured 2026-11-29 (A17.13, 31 live turns):** 2.7 requests and 4.2 s to the outcome per turn (model 3.6 s), 83 k
  input tokens. Why the tokens: her ~220 tools (≈ 17 k tokens after compaction) and the context are re-read on every model
  request, so a turn costs its requests × that. Her question and a refusal are now said as soon as the daemon has them,
  so the extra round trip no longer delays the person.
  **2026-11-29 (`a17-face`), from the last live run's turns:** 16 of 31 turns are one read + the answer (2 requests);
  the misses are sequential lookups (Slack, mail and Jira one after another: 6 requests where one step makes 2) and reads
  the context already had. Built, not yet measured live: the context also carries time logged today, today's recorded
  calls, open pull requests, the active sprint by status, failed jobs; her prompt plans the lookup and makes it in one
  step (one call per place or person) and answers from the context. The live eval costs ≈ 80 requests (asked first).

### A17.8 Order
1. A17.2: the registry, the coverage test, `resolve`, the assistant scope (no model).
2. A17.3: the engine with typed input and `katniss assistant` (fake `claude`; both examples as end-to-end tests).
3. A17.5: the Katniss Assistant view (design system first).
4. A17.4 and A17.5: voice in, the Island, the key (after S1), and spoken replies (after S1b).
4b. A17.12: the living Island (design system and spikes I1–I3 first; builds on A17.3's states and A17.4's levels).
5. Slack's full access and `slack_message` sending (D32), and `day_draft`.
6. A17.9: the wake word.
7. Later: the LiteLLM tool loop as a backup, a generic `katniss-panel mcp` (D35), and handing a coding task to Claude Code in a terminal
   (A10's `run_claude`, always confirmed).
8. Later (D43, D50): T3 Code by voice is now A19, on top of A18 (several things at once); A19.13 has its order.
9. Katniss (D44, D45): A17.11's spikes S3 and S6 first (they need no A17 code); its parts build with A17.3, A17.4 and A17.5.

### A17 acceptance
- The coverage test passes: every daemon op and Katniss op is a capability or excluded with a reason.
- 30 typed requests against a seeded database, with a fake `claude` replaying recorded tool calls, make the right calls. Among them:
  - "mark the task for the authentication feature done" on data like 2026-11-27's → a question listing the suggested candidates, and no
    change before the answer;
  - the same request with one open match → done, with Undo;
  - with a Jira-linked todo → a preview of the Jira move;
  - "send a message to Jazer on Slack with today's Daybook" → the question when today has no Daybook, then a Slack preview to the right
    DM, sent only after confirmation (the fake `slack-mcp` fails the test on any earlier write), and sent once when confirmed twice.
- The model's connection cannot confirm (`forbidden`), has no tool for window titles, and cannot change settings; a request that is
  not about the clipboard never reads it (a test asks about todos and checks `clip_query` was not called), and agents' MCP has no
  clipboard tool.
- Voice, run once by the human (call count stated first): ≥ 18 of 20 spoken English requests do the right thing; a timer by voice starts ≤ 3 s
  after release; a one-tool request shows its answer on the Island ≤ 6 s p50 after release.
- A command spoken during a recorded call is not in that meeting's transcript.
- A spoken reply starts ≤ 1 s after its text starts, stops within 100 ms when the key is held, and is never played during a recording.

### A17.9 Wake word (later; the human asked for it, D36)

> **D78 (2026-12-03): her name is found by her ears.** The keyword spotter below never fired on the human's voice; `wake.rs` now probes the mic with the Parakeet helper's speech detector and has her ears read each phrase (docs/DECISIONS.md D78). The rules below stand; the mechanism (`katniss-wake`, `native/wake.sh`) is replaced.
**As built (2026-11-29, branch `a17-face`), off by default:** `native/katniss-wake.c` (`native/wake.sh`), sherpa-onnx's
English zipformer keyword spotter (gigaspeech 3.3M, int8), keywords "Katniss" / "hey Katniss" in the model's own tokens;
`crates/katnissd/src/wake.rs` runs it on the default mic only with `assistant.wake_word` on and never during a recorded
call, locked, asleep, on battery with `assistant.wake_ac_only`, or while she speaks; a request it starts ends after 0.9 s
of quiet or closes after 4 s with nothing said. **Measured (`scripts/a17-wake-check.py`) on 8.52 h of recorded calls,
both tracks: 0 false triggers (gate ≤ 1 per 8 h), 1.66 % of one core (gate ≤ 3 %).** On synthetic speech (Supertonic,
3 voices) 5 of 6 lines with her name fired, 0 of 6 without. Still to do: misses on the person's own voice (≥ 45 of 50,
their recordings), and the bar widget's indicator (`wake_status` exists).

- **What:** saying a keyword ("Katniss" or "hey Katniss", D45) starts listening, as holding the key does; the rest of A17 is
  unchanged.
- **How:** sherpa-onnx's keyword spotter, an open-vocabulary streaming model (a few MB) that takes the keyword as text, so a new phrase
  needs no training. It runs in the long-lived voice helper on the CPU. openWakeWord (Python, needs a trained model per phrase) and
  Porcupine (closed, needs an access key) are the alternatives, not chosen.
- **Rules:**
  - Audio before the keyword lives only in a 2 s ring buffer in memory and is never written or sent anywhere.
  - Off while a call is being recorded (the meeting's words must not trigger it), while the screen is locked, and while the laptop
    sleeps.
  - The bar widget shows when it is listening for the keyword; a key and a Katniss toggle switch it off.
  - A setting keeps it to AC power only (default off).
  - A trigger with no speech after it closes after 4 s with no model call.
- **Measured before it is turned on:** false triggers on hours of real audio that is already on disk (the recorded calls' `me` and `them`
  tracks; gate ≤ 1 per 8 hours), misses on the human's own keyword said 50 times in different rooms and voices (gate ≥ 45 of 50), and
  CPU cost while listening (gate ≤ 3 % of one core, measured with `proc_detail`).
- **Asks first:** turning on the always-open mic is the human's switch, never a default.

### A17.10 T3 Code by voice: replaced by A19 (D50, 2026-11-29)
Planned on 2026-11-27 over the `t3` CLI (D43). T3's outside-agents MCP endpoint, found on 2026-11-29, reaches far more (every
thread and project, questions, stops, events), so the plan is now **A19**, built on **A18** (several things at once). A17.10's
resolution, prompt rules and both acceptance cases moved there unchanged. Git history has the old text.

---

### A17.11 Katniss: understanding from context, only the person's voice, talking like a person (D44, D45; planned 2026-11-28)
**As built (2026-11-29, branch `a17-face`):** part 1's doubt (whisper's least-sure words go to her with the words). Part 2:
`crates/katnissd/src/voiceprint.rs` with `assistant.voice_check` (off by default) and `katniss voice enroll`
(`voiceprint_enroll`, from the person's own recordings). Zones measured offline (`scripts/a17-voice-zones.py`, 35 of
their requests leave-one-out, 474 far-side call stretches): ≥ 0.58 acts (94.3 % of requests, 0.0 % of others), 0.50–0.58
"Say it again?", < 0.50 dropped; a spoken yes to a preview counts only at ≥ 0.50 (short answers 100 %). The plan's
middle zone "acts when one voice" was measured and rejected: it let 19 % of other voices act. The gate (≥ 98 % / ≤ 1 %)
is not met (lowest request 0.526, highest other 0.574): enrolment from the headphone mic is next (their recordings).

The assistant is **Katniss** (D45). A17.2–A17.5 are the parts; this is what makes them feel like one person who knows the work.
Nothing here is built; each part has a spike on the person's own data first.

**1. Understanding from context (A17.3's model path, widened).**
- **The doubt goes to the model, not just one transcript:** what whisper heard, what the cleanup changed (with the original), and the
  words whisper was least sure of (its token probabilities, from `katniss-voice`). "Locked Quowers on BUGS-93" with BUGS-93 in the
  sprint and a worklog habit becomes "Log two hours on BUGS-93?" instead of a blank question.
- **"Right now", gathered while the person is still speaking** (the key goes down → `katnissd` builds it in parallel with capture, ≤ 150 ms,
  no model): the last 15 minutes of activity (coding sessions and their repo, commits, PRs opened, Slack threads read or answered, the
  meeting that just ended, the timer), the Katniss view and row, and the last things Katniss did. It joins A17.3's up-front context, so
  "tell him it's done" knows who "him" is and "the SKU thing" finds Robin's issue without a search. Older things go through
  `search_memory` (EmbeddingGemma, D10).
- **The conversation remembers:** "send it to Jazer too", "undo that", "the second one" resolve against the turns so far (the process
  already lives 3 minutes, A17.3); after it exits, the last conversation's summary is kept for 30 minutes.
- **Corrections teach it:** when the person corrects a name or word ("no, Sasha, not Mikrank"), the pair (what was heard → what was
  meant) is stored in a `voice_aliases` table (the person's own, local, with a count and last use). The cleanup (A17.4) and `resolve`
  read it first, so a mishearing is fixed once, for good. Shown and editable in the Katniss view; "forget that" removes one.
- **The ears follow the moment, locally:** the cleanup's word list (and whisper's prompt, if S5 shows it helps without loops) takes the
  names and words of the last 15 minutes and of what is on screen first. Window titles may feed this list **on this machine only**;
  they never reach the model, a file or the index (§1.10, D44).

**2. Only the person's voice (A17.4's capture, before whisper).**
- **Enrolment from what exists:** the person's voice is on the `me` track of every recorded call (14 on disk on 2026-11-28). A
  voiceprint is averaged from CAM++ embeddings (D21's `embedding.onnx`) of clean `me` segments, kept in `speakers` as the person's row;
  a 30-second read-aloud in setup tops it up if S3 finds it needed. Refreshed as new calls come in.
- **Each request:** VAD splits the recording into speech stretches; each gets an embedding (CPU, milliseconds) and its cosine to the
  voiceprint; stretches below the threshold are dropped before whisper; if nothing is left, the Island says "That didn't sound like
  you" and nothing runs. The threshold comes from S3.
- **Same check for:** a spoken "yes" to a preview, and the wake word (A17.9), so someone else's "yes" or "hey Katniss" does nothing.
  A voice match is not a password (a recording would pass), so `outside` and `system` actions keep their previews (D31).
- **Overlapping speech** (someone talking over the person) makes the embedding unreliable (S3: 40 % pass at equal loudness). The
  answer is the headphone mic the person almost always uses (2026-11-28), and only if that falls short a target-speaker extraction model, which is a new
  dependency and a new approval.
- Nothing about other voices is kept: their stretches are dropped in memory, like the ring buffer of A17.9.

**3. Talking like a person (A17.3's events, A17.5's voice).**
- **Acknowledge at once:** within 1 s of the key going up, Katniss says a short acknowledgement built locally from what was heard,
  no model: "On it." / "Checking Slack." / "Looking for Robin's messages." (the verb and the first name or app found by the cleanup).
  The fast path (A17.3) skips it and just does the thing.
- **Updates while working:** the model is told to write one short spoken line before each batch of tool calls ("Reading Robin's
  messages from today", "Robin flagged three things; drafting the ticket"); those lines are `step` events, spoken and shown on the
  Island. A step that takes over 4 s gets a "Still on it, Jira is slow" from the host. No more than one spoken line every ~3 s; the
  screen shows every step.
- **Confirmations that name the content:** "I'll tell Robin the build is ready. Send it?"; for several actions one sentence each and
  "All three?" (D42's combined preview). The answer may edit as well as approve or refuse: "yes, but say it's on staging" changes the
  preview and asks again; "just the ticket" sends one. Only the person's own voice counts (part 2).
- **Questions with a best guess:** "Sasha or Mikrank?", "Did you mean log two hours?", never "Confirm outside action?". Reads and local
  changes don't ask (Undo instead); it asks when unsure or when something leaves the machine.
- **The end of a task is a sentence, not a log:** what was done, what is waiting for the person, what it couldn't do, in that order.
- **Barge-in:** speaking over Katniss stops her (today: holding the key, A17.5). Talking over her without the key needs echo
  cancellation (PipeWire's `echo-cancel` module): the person's live audio config, asked first (CLAUDE.md), measured in S6.
- **Her manner** (D45), in the system prompt and checked in S4: direct and brief, calm when something fails, honest when unsure
  ("I'm not sure which Robin thread you mean"), warm without fuss, protective of the person's time (doesn't read out what is on the
  screen anyway). No lines from the films, no role-play, no emoji in `say`.

**4. Her voice (D45, replaces D37's voice choice once S6 picks).** Female, calm, low, steady. Chosen by the person's ear from stock
voices; no voice cloned from a real person. First sound stays ≤ 1 s (A17 acceptance), which favours Piper; Kokoro only if S6 finds a
voice worth its speed (it measured ≈ real time, A17.5).

**Measured 2026-11-28 (S3, `scripts/a17-voice-check.py`, `native/katniss-voiceprint`; no model call, no recording).** 14 calls;
speech found with Silero VAD (sherpa-onnx's `silero_vad.onnx`, 0.6 MB, part of D21's library); `me` pieces kept only while the far
side was quiet; voiceprint = mean CAM++ embedding. At **threshold 0.60**:
| Test | The person passes | Others pass (474 stretches of the calls' far side) |
|---|---|---|
| `me` pieces of other calls, 2–6 s | 94 % | 0.7 % |
| `me` pieces, 1–2 s ("yes", "okay") | 75 % | 0.6 % |
| the person's 35 recorded requests, voiceprint from the calls | 32/35 | 0.4 % |
| **the same requests, voiceprint from their other requests** | **33/35** | **0.0 %** |
| the person with another voice laid over at −6 dB / 0 dB | 77 % / 40 % | — |
The first cut (loudness instead of VAD) let in noise that whisper hears as "Thank you." and scored 79 %; VAD is required. One call
(20 Nov) scores low throughout (another mic or room). **Gate (≥ 98 % / ≤ 1 %) not met; others are kept out well, the person is
sometimes refused.** Hence, in part 2: (a) **enrol from requests, not calls**: the voiceprint starts from the setup read-aloud (in
the person's usual headphone mic, 2026-11-28: "almost always a headphone mic") and grows from each request that passed clearly
(≥ 0.70), capped and averaged; calls are only a seed; (b) **three zones**: ≥ 0.60 acts; 0.40–0.60 acts only when VAD found one
voice in the recording and nothing else is speaking (otherwise "Was that you?" on the Island, answered with the key); < 0.40 is
dropped; (c) **a short "yes" is judged with its conversation**: a 1–2 s answer within 30 s of a request that passed is accepted
at the middle zone, and a reply to an `outside`/`system` preview in another voice is never a yes; (d) overlap at 0 dB breaks it (40 %),
which a headphone mic avoids in practice (the far voice is much quieter than the person's); the acceptance test with a real crowd
is still to be run on the headphone mic. Limits: the "others" are voices through a call, not people in the room, and the calls'
mic is unknown.

**S6 rendered 2026-11-28 (`scripts/a17-katniss-voices.py`; samples and `index.md` in
`~/.local/share/katniss/voice-bench/katniss-voices/`).** 17 female voices, the same five Katniss lines. Piper medium voices start in
0.11–0.18 s warm (0.03–0.05 × real time), Piper high 0.66–0.93 s, Kokoro 1.7–2.2 s (≈ 0.9 × real time). **Kokoro is out:** every
Kokoro voice silently drops words outside its lexicon (whisper heard "I'll tell the build is ready", no "Robin", "Jira",
"FusionAuth", "Auth0"), as D37 found; fixing it needs an external phonemizer (a new dependency). Piper says every name; whisper
heard the lines back at 89–96 % (alba best, every name right; kristin "Jir", "orth zero"). Median pitch, lowest first: kristin
147 Hz, lessac 182–188 Hz, ljspeech 195, jenny_dioco 197, alba 204, amy 204, cori 208–218, hfc_female 225. The person picks.

**S6, second round 2026-11-28 (the human: the Piper voices sound robotic; `--set new`, `index-new.md`).** Research: on this laptop
(Core Ultra 7 258V, Arc 140V iGPU, NPU, 32 GB, no CUDA) the expressive GPU models (Chatterbox, Qwen3-TTS, Orpheus, VibeVoice) are
too slow; Qwen3-TTS 0.6B reaches ≈ real time on this exact NPU through OpenVINO (babelvox), which is Python and new dependencies.
The sherpa-onnx 2.0.3 build already here runs three newer models that read text without a lexicon: **Supertonic 3** (Supertone,
MIT, 129 MB int8, ten fixed styles: 0–4 female, 5–9 male by pitch), **Pocket TTS** (Kyutai, CC-BY-4.0, 98 MB int8, the voice from a
reference clip of Kyutai's stock voices: VCTK CC-BY, Kyutai's CC0, `cosette` from Expresso CC-BY-NC) and KittenTTS v0.8 (fails here
without a lexicon: out). Same five lines, warm, sentence at a time:
| Engine | First sound | × real time | Whisper heard back | Names |
|---|---|---|---|---|
| Supertonic 3, styles 0–4 | 0.38–0.47 s | 0.12–0.16 | 93–96 % | all but "Auth0" (heard "auth") |
| Pocket TTS, 12 stock voices | 0.8–1.6 s | 0.3–0.67 | 80–93 % (vera best) | "Jira"/"FusionAuth" slip on some; short words slip ("On it" → "Ronit") |
| Piper medium (first round) | 0.11–0.18 s | 0.03–0.05 | 89–96 % | all |
No new dependency for either: same library and binary, new model files. Pocket's first sound is near A17's 1 s budget for a whole
sentence; it streams in its own runtime but not in this offline binary. The person picks by ear.

**S6, third round 2026-11-28 (the human asked for Qwen3-TTS; `scripts/a17-qwen-tts.py` in its own venv,
`~/.cache/katniss-build/qwen-tts-venv`: babelvox 1.7.1 + OpenVINO 2026.4.1, Apache-2.0, int8 models ≈ 2.5 GB; nothing in Katniss).**
Qwen3-TTS 0.6B is the clearest so far: whisper heard all five lines word for word in every voice (babelvox's `lou` and `cindy`,
and Kyutai's stock voices cloned: vera, eponine, caro_davy). But on this CPU it makes line 1 in **11–12 s** and runs at **3–3.8 ×
slower than real time** (KV caches on); on the Arc GPU (OpenVINO `GPU`) the int8 models produce noise that never stops (94 s of
non-speech for five lines); the NPU path needs Intel's NPU driver (`intel-npu-driver`, a system package, not installed), and
babelvox reports only ≈ 1.0 × real time on this exact CPU's NPU, so a line would still take about as long as it lasts. **Not
usable for live replies on this laptop**; kept for listening.
**On the NPU (2026-11-28, the human: "try with npu once"):** after installing `intel-npu-driver` + `intel-npu-compiler` and adding
the person to `render`, every part compiled for the NPU ("Intel(R) AI Boost", 138 s the first time, then cached) and the speech is
as clear as on the CPU, but it is still **1.8–2.2 × slower than real time and 6–8 s to line 1**. babelvox's "real time" was not
reached here. Qwen3-TTS stays out of live replies (through babelvox).
**Qwen3-TTS through qwen3-tts.cpp on the Arc GPU (2026-11-28, the human: "look further on how we can get qwen's voice
working"): it works live.** predict-woo/qwen3-tts.cpp (MIT, C++17 + GGML, the same engine as whisper.cpp) built with
`GGML_VULKAN=ON`, the 0.6B Base model at Q8_0 (TeALO/qwen3-tts-gguf, Apache-2.0, 1.3 GB + 273 MB tokenizer). Cold, one
process per line, it looked slow (3 × real time on a short line: loading and the speaker encoder, 0.9 s, dominate). Warm
(`native/katniss-tts.cpp`, with `native/qwen3-tts.patch` adding streaming to `synthesize_with_embedding`): models loaded
once, the speaker embedding made once per voice, `QWEN3_TTS_STREAM_CHUNK_FRAMES=12`: **first audio 0.72–0.81 s after a
line is sent, each line finished faster than it plays** (2.5–6.0 s for 2.9–6.7 s of audio; at 6 frames first audio is
0.40 s but generation is right at real time, so it may stall). Transformer and vocoder on `Vulkan0`; on the CPU alone it is
1.6 × slower than real time (the vocoder is what the GPU saves). Whisper heard all five lines word for word in every voice
tried (a Qwen-made `cindy` reference and the VCTK stock voices vera, eve, anna) at temperature 0.6 with a fixed speaker
embedding, which also keeps one voice's character steady across lines (the human heard babelvox's vera change line to
line). Pocket TTS with a Qwen-made reference (Qwen's sound at Pocket's speed) was clear for `cindy`, slurred for `lou`.
**So Qwen3-TTS is a candidate for live replies, and any clean, licensed reference clip becomes a voice:** VCTK (110
speakers, CC-BY-4.0), Kyutai's donated voices (CC0), LibriTTS-R (CC-BY-4.0), or voices described in words with the 1.7B
VoiceDesign model (offline only, to make reference clips). Building it into Katniss is a new native dependency (asks first).

**S7, twenty personalities (2026-11-28, D46; `scripts/a17-katniss-personas.py`; samples in
`~/.local/share/katniss/voice-bench/katniss-personas/`).** Each persona is a description in words (age, accent, manner) and
a reference script written in that manner; Qwen3-TTS 1.7B VoiceDesign (Q8_0, 2.4 GB, on the Arc GPU) spoke each reference
in 7–15 s, near real time even cold; the warm 0.6B model then speaks the five test lines in each voice with first audio
0.75–1.0 s (it rose from ~0.76 to ~0.96 s over the run, the GPU warming up). Cloning keeps a persona's manner: the clones'
pitch range follows the references' (lively voices 150–200 Hz, calm ones 50–75 Hz) and pace follows the persona (brisk
18.8 s for the five lines, dry 30.8 s). Three bright young American voices first came out as one person (CAM++ cosine
0.90–0.95); redesigned with other ages and accents, the closest pair is 0.88 (Qwen's voices share a family timbre: real
different people score < 0.6 in S3), so distinctness is judged by ear.
| Voice | Personality | Pitch | Clarity | Nearest (cosine) |
|---|---|---|---|---|
| Mara | Serious | 155 Hz, range 72 | 93 % | calm 0.79 |
| Sunny | Cheerful | 291 Hz, range 181 | 93 % | quirky 0.85 |
| Lena | Emotional, heartfelt | 235 Hz, range 107 | 93 % | gentle 0.82 |
| Katniss | Stoic, steady | 211 Hz, range 76 | 93 % | dry 0.84 |
| Zoe | Enthusiastic | 276 Hz, range 159 | 93 % | bubbly 0.88 |
| Pip | Quirky | 296 Hz, range 199 | 93 % | cheerful 0.85 |
| Clara | Warm, caring | 190 Hz, range 124 | 93 % | dry 0.81 |
| Iris | Calm, soothing | 168 Hz, range 55 | 93 % | warm 0.8 |
| Tess | Dry, sarcastic | 246 Hz, range 166 | 91 % | playful 0.86 |
| Rhea | Confident, commanding | 205 Hz, range 145 | 93 % | serious 0.66 |
| Mei | Gentle, soft-spoken | 281 Hz, range 112 | 93 % | emotional 0.82 |
| Kiki | Playful, teasing | 242 Hz, range 181 | 93 % | dry 0.86 |
| Eleanor | Wise, older | 122 Hz, range 85 | 93 % | mysterious 0.52 |
| Grace | Professional, crisp | 246 Hz, range 172 | 96 % | playful 0.79 |
| Bella | Bubbly | 262 Hz, range 190 | 93 % | enthusiastic 0.88 |
| Nora | Wistful, melancholic | 203 Hz, range 77 | 93 % | stoic 0.83 |
| Freya | Determined, fierce | 252 Hz, range 156 | 93 % | playful 0.8 |
| Asha | Nurturing, Indian English | 195 Hz, range 73 | 93 % | calm 0.8 |
| Pia | Brisk, efficient, Indian English | 281 Hz, range 177 | 96 % | enthusiastic 0.87 |
| Raven | Mysterious, husky | 114 Hz, range 49 | 92 % | wise 0.52 |
**Resources, warm (S7):** 45 s of audio in 41 s; half of one core while speaking, 0 % idle; 187 MB process memory and
~2.3 GB of shared GPU memory while loaded. **In Katniss:** `Engine::Qwen` in the catalog, `native/qwen-tts.sh`, and the warm
helper in katnissd (`voice_warm.rs`): one `katniss-tts` for the chosen persona, its audio streamed into `pw-play`, stopped
mid-line by SIGUSR1, exiting after five idle minutes. A preview through the daemon: 6.2 s the first time in a session
(load + speaker), 1.3 s after.

**Live use of the Qwen voice (2026-11-28, the human's demo with `scripts/katniss-demo.py`).** Heard: short cuts every
second or so. Measured: the chunk joins are clean; the cause is speed. Streaming at the library's default context (48
frames re-decoded per 12-frame chunk) makes speech at ≈ 1.15–1.25 × real time on a long line, so the player runs dry at
every chunk (lateness grew to 2.5 s over a 12 s line). Fixes, each measured: `QWEN3_TTS_STREAM_CONTEXT_FRAMES=12` (the
library's floor; same boundary smoothness) brings it to ≈ 1.0–1.06 ×; each line costs ≈ 1 s before its first audio, so
a reply is spoken as ONE line, not sentence by sentence (sentence by sentence was slower and gapped); and the reply's
shortfall is paid once, before it plays: its audio is held until it covers (rate − 1) × the rest + 0.6 s. Result on 190-
character replies: no gaps, first sound 2.9–4.5 s (short lines ≈ 1 s). Also: streaming has no babble guard, so a very
short line ran on for 11.5 s; `katniss-tts` now caps each line's audio by its text. A17.5 uses the same rules
(`voice_warm.rs`). Names: the demo now applies A17.4's cleanup with the person's followed people ("Sawyer" → Sasha) and
gives the model the people up front (A17.3); the old live katnissd has no `resolve`, so `find_by_name` failed there.
Second round (same day): long replies started 3–4 s after their text. The rule above was too cautious: a bench (8
threads, chunk 12, context 12) measured ≈ 1 s to the first 1 s chunk, then 1.03–1.05 × real time with ≈ 0.25 s of
jitter, and she speaks 13–15 characters a second (the rule assumed 1.1 × and 12). Now: what is ahead of the player at
the start (held audio plus up to 0.6 s of lead-in silence) covers (rate − 1) × the rest + 1.2 s; the rate is learned
from the middle of each line only (the first chunk carries start-up, the last the flush, which made short lines look
slow). Measured over 7 lines of 15–211 characters: first word 1.0–2.1 s, no cuts. The reply's text now appears as she
starts saying it. Replies: a "10-second timer" is a countdown, which no tool does; she now says so first, never
promises to act later by herself, and in a try-out writes return a stand-in id so a chain (add a todo, then time it)
is walked through. A countdown or reminder is not a capability yet (open question for the human).

**Spikes (on the person's data, before building; none needs a new dependency).**
- **S3, the voice check:** enrol from half the calls' `me` tracks, test on the other half's `me` (must pass) and every `them` track
  (other people, must fail). Gate: ≥ 98 % of the person's ≥ 1 s stretches pass, ≤ 1 % of others' pass. Also: the person's voice with
  another voice mixed in at −6 dB and 0 dB (made from the same tracks) to see where overlap breaks it. No model call, no recording.
- **S4, context and manner:** rerun the names set's meaning test (`scripts/a17-voice-resolve.py --meaning`) with the doubt, the
  "right now" context, the aliases and the manner rules. Gate: right ≥ 14/15, no wrong actions, every question names its best guess;
  replies judged by the person for tone. One `claude -p` call per run.
- **S5, the ears following the moment:** the names set again with the word list ordered by the last 15 minutes; does it beat today's
  list without loops?
- **S6, her voice:** ten female English voices (Piper's `en_US`/`en_GB` medium and high, Kokoro's `af_*`/`bf_*`) saying the same five
  Katniss lines; first sound and speed measured; the person picks by ear. About 60 MB per Piper voice, downloaded after asking.

**Order:** S3 and S6 can run now (no A17 code needed). Parts 1 and 3 build with A17.3; part 2 with A17.4; the voice with A17.5.

**Acceptance (adds to A17's):**
- Spoken requests with another person talking nearby (a recorded call's `them` track played from the speakers): only the person's are
  acted on; a "yes" in another voice confirms nothing (test with recorded clips).
- The first spoken sound after the key goes up is ≤ 1 s for every request; a request that takes over 4 s has said at least one update.
- A corrected name is right the next time it is misheard the same way (test with the aliases table).
- The names set, run through the whole chain, has ≥ 14/15 right and no wrong action.

### A17.13 Sounding like a person (the research's stages 0–4; built 2026-11-29, branch `a17-human`)
The human asked for the five stages of `docs/research/making-katniss-sound-human/report.md`, plus continuous feedback during
long work that never slows the model. What was built, and what it measured (live, D49, `katniss assistant eval`):

**Stage 0, measuring.** Every line she says or meant to say is journaled (`assistant_lines`, migration 019: slot, situation,
mood, timings from key-up, outcome, how much was heard); a turn keeps its timings and model cost (`assistant_turns.timing`).
`assistant_released` marks the key going up; `assistant_stats` / `katniss assistant stats` compute the report's numbers.
`katniss assistant eval` (opt-in: `--live` or `KATNISS_LIVE=1`) runs `evals/assistant/requests.json` (27 requests, 31
turns, five of them 8–10 s) as voice turns against a temporary daemon of the build on a copy of the live data, every turn a
try-out, her real voice discarded at its real pace (`KATNISS_VOICE_SINK=discard`), and reports model requests and use.

**Stage 1, choice and timing.** `ack.rs` chooses by situation (nothing on the fast path, for an answer, for a quick
follow-up; topical; a commitment for several places; after a no; a retry; 6–12 lines a cell, no-repeat history, never a
result); her acknowledgements are rendered ahead per voice (`clips.rs`, `~/.cache/katniss/voice-clips/`) and a line not
ready gives way to one that is; earcons from sine tones on key-down and key-up. Her prompt: lead with the result, one to
three sentences, her last six openings each turn, what was already said aloud, rotating samples labelled as inspiration.
Nothing waits for her voice: the outcome is sent when known; her sentences are spoken as they stream
(`--include-partial-messages`); while she works the narrator fills silences over 2 s with what is new (her preamble, the
running tool, a partial result while more work follows, a slow tool, then a "still" line naming the work), never two lines
starting within 2.5 s; her question is asked the moment she asks it and a quick answer waits for her closing round trip;
a refused change is said at once in her words; each thing is said once; at most three sentences of an answer are spoken;
barge-in keeps in her context only what was heard. `native/katniss-say.c` keeps Supertonic/Pocket loaded (first audio
0.4 s instead of 2.4 s a line). Her published tool schemas are compacted (81.8 → 67.9 kB read on every model request).

**Stage 2, situation and mood.** A one-line situation per turn; a closed set of mood tags (`voices::MOODS`) she puts on each
spoken part, checked and stripped; emotion banks rendered offline with VoiceDesign (`scripts/a17-voice-moods.py`, best of
four takes per mood, each checked with `katniss-voiceprint` against its persona and every other); `katniss-tts` switches
take per line (`@<mood>\t<text>`). The ack and update pools were widened once with lines the real model proposed.

**Stage 3, judge and listen.** `katniss assistant judge` (one batched call per run, the report's yes/no rubric; saved
verdicts in `evals/assistant/verdicts/`, replayed by a fake-claude test); blind before/after clips
(`scripts/a17-listening-clips.py`).

**Measured live (2026-11-29, 27 requests / 31 turns each, try-outs, five-hour use of her account 1 → 4 % over all runs).**
Supertonic, before → after: turns opening like one of the last ten 48 % → 0 %, top-5 opening share 77 % → 26 %, answer
322 → 66 characters, her first word 2.37 → 0.71 s after key-up (whisper's 0.70 s is the floor), the answer's first sound
10.4 → 4.9 s, longest silence while working 5.1 → 2.1 s median and 12.1 → 3.8 s worst (23 → 1 turn over 3.5 s), input
tokens per turn 98 k → 83 k, the judge's yes share 0.78 / 0.80 → 0.91 / 0.93 (two readings). The Katniss Qwen persona with
her bank: first word 0.71 s, longest silence in the 8–10 s turns 3.1 s. **Not met:** model requests per turn stay 2.7
(any lookup needs two; S2's ≤ 2 holds only for single-lookup turns; her question no longer waits for the third) and
seconds to the outcome 4.2 s (S2's ≤ 3 s): the model's own round trips, ~1.5 s each.
- **Voice settings (sweep, the Katniss persona, six lines each):** in-context cloning costs 4–6 s to first audio (the
  reference is regenerated first) and more word errors: out for live speech. Temperature 0.8 had the fewest word errors
  (4.9 % vs 8.6 % at 0.6) with the same voiceprint, but one 0.7 line babbled; the default stays 0.6 until a larger
  listen.
- **Emotion banks:** VoiceDesign makes a slightly different voice each take; across all twenty personas only 18 of 100
  moods have a take closer to their persona than to any other (best of three or four; the Katniss persona: pleased,
  apologetic, warm; twelve personas none; `evals/assistant/voice-banks-check.md`). A failing mood falls back to the base
  voice. Banks are not a reliable route to mood on this model.

**Stage 4 (asked first; nothing downloaded):** the 1.7B route measured with the 1.7B VoiceDesign checkpoint already here
(same size and architecture as 1.7B CustomVoice): ≈ 1.10 × slower than real time on the Arc 140V, ≈ 4.2 s to the first
chunk cold, 2.0 s load, 690 MB RSS + 2.4 GB of weights; CustomVoice also isn't supported by qwen3-tts.cpp (a port, or
Python). Chatterbox Turbo: **measured 2026-11-29 (the human's yes)**: through chatterbox.cpp on Vulkan, first audio 1.2–2.0 s
and 1.1–1.4 × real time while streaming on battery (Qwen 0.8 s, 0.83 ×), the Katniss persona as clear as Qwen (6 % word
errors), and 19 tags for sounds and styles; built in as three optional expressive voices with a rate-limited closed set
of sounds (branch `a17-chatterbox`; PROGRESS has the numbers and the listening set). A small local model for acknowledgements: 0.3–0.6 GB; not needed now that the pools are rendered ahead (a generated
line would still need a live render).


## A18. Several things at once: one Katniss, many streams of conversation (D51; built 2026-11-29; its routing is superseded by A22, D56)

The human: "I ask it to write a prompt in an existing thread, it should remain active and monitor its progress for response and
at the same time I can ask it to send a message on Slack and it should handle that too. Basically it should have the ability to
handle multiple conversations with me." T3 (A19) is the first place this is used, but nothing here is about T3: a Slack reply, a
CI run, a Jira move or a reminder is watched the same way. A19 depends on this phase for everything after "sent". The human's
answers (2026-11-29): as many at once as the machine allows, "separate streams of conversations inside Katniss which Katniss can
orchestrate"; pre-confirmed actions yes; she talks like a person, so requests come as ordinary speech, not commands.

### A18.0 What the code does today (read 2026-11-29, `crates/katnissd/src/assistant/`)
- One model process per conversation (`brain.rs`), started at key-down, gone after `assistant.idle_secs` (180 s); the conversation
  stays in memory for 30 minutes (`FORGET`) and in `assistant_conversations` for 7 days.
- **One turn at a time.** A request while her model is still working gets `busy` ("I'm still answering; say stop first",
  `engine.rs` `start`), unless her question was already asked. So "and tell Jazer I'm on it" said two seconds after a request fails.
- One voice queue for everything (`mouth.rs`: ack, speech, host and reply lines; one line plays at a time; Stop empties it).
- A yes, a no or a pick is matched by the host only while *that* conversation waits for one (D31).
- Nothing watches anything after a turn ends. Previews wait in the Inbox (pending actions); nothing else outlives the turn.

### A18.1 What the person should be able to do (the scenarios this phase is judged by)
1. **Overlap.** "Ask the auth thread to add MFA" → preview → "yes" → sent, and she says she'll watch it. Five seconds later: "tell
   Jazer on Slack I'm on it" → a Slack preview → "yes" → sent. Twelve minutes later, unasked: "The auth thread is done: MFA is
   behind a flag and the tests pass. Want a PR?"
2. **Talking while she thinks.** A second request while the first is still with her model runs at the same time, not after it.
   When two replies are in flight, each starts with what it is about ("About Jazer: …").
3. **Good manners.** News never talks over the person, over her own reply, or into a recorded call. It waits for a pause; several
   items are said together ("Two things: …"); during a call or Do Not Disturb it is on the Island only and said afterwards.
4. **"What are you doing?" / "What's waiting for me?"** One short spoken list: what she's watching, what needs the person.
5. **A yes goes to one thing.** With two previews open, a bare "yes" confirms only the one on the Island that she said last; the
   other waits and the Island says "1 more waiting". "Send the Jazer one" picks by name.
6. **Coming back later.** "About the auth thread, also add tests", an hour after the first request, finds the thread without
   the old conversation.
7. **Watching on request, said naturally.** "Tell me when Robin replies", "let me know when CI passes", "remind me to check the
   migration at four", and with an action: "merge it once CI is green", "when Robin answers, forward it to Jazer", "if the tests
   fail, tell it to fix them". She hears these as a watch with a follow-up and says it back in one sentence ("I'll merge PR 412
   when CI passes. OK?"); the person's yes arms it (A18.6).
8. **Quiet when asked.** "Stop watching that", "quiet until five", "only tell me if something needs me", "nothing about T3 till
   lunch", "what did I miss?".
9. **Long dictation.** A prompt longer than one breath: "new prompt for the auth thread" → several holds of the key, each added →
   "read it back" → "change the last bit to …" → "send it".

### A18.2 Four new things in the engine
- **Streams** (today's conversations, many live at once): each piece of work has its own model process, context, previews, undo
  list and steps. The person talks to one Katniss; the **orchestrator** (A18.3) routes and the one voice speaks (A18.4). Exactly one
  stream has the **floor**: its question or preview is the one on the Island and the one a bare yes answers.
- **Tasks** (durable, table `assistant_tasks`, migration 020): something that goes on after a turn ends. Columns: `id`, `kind`
  (`watch_t3_run`, `watch_pr`, `watch_slack_reply`, `watch_jira`, `remind`, `draft`), `subject` (an entity ref: kind, id and its
  spoken name, e.g. "the auth thread"), `origin` (conversation and turn), `state` (`active`, `needs_you`, `done`, `failed`,
  `cancelled`, `expired`), `condition` (what ends it), `then` (A18.6), `said` (the last line about it), `last_event` (for dedupe),
  `created_at`, `updated_at`, `expires_at`. They survive a daemon restart; streams don't need to (a stream can be restarted from
  its task's card, A18.7).
- **The attention queue** (in memory, rebuilt from tasks and pending actions at start): everything that wants the person: a task's
  news, a question from a coding agent (A19), a preview not yet answered. Priority: needs-you (question, approval, preview) >
  failed > done > information. The head of the queue is offered the floor when the floor is free.
- **The working set** (the shared "it"): the last 12 things mentioned or announced in any conversation (thread, PR, person, todo,
  Slack message, Jira issue, project), with when and why. It goes to every stream up front (A17.3's context), and the host
  uses it for "it", "that thread", "him". An announcement puts its subject first, so "make a PR for it" right after "the auth thread
  is done" means that thread.

### A18.3 Streams, orchestrated (replaces the `busy` refusal)
- **One Katniss, many streams.** The orchestrator is host code in `katnissd` (the part that already matches a yes): it decides where
  each thing the person says goes, which stream holds the floor, and what is said next. Streams never speak on their own; their
  lines go through the one voice (A18.4), so the person hears one person, not several.
- **As many as the machine carries.** No fixed two: `assistant.streams_max` comes from spike P1 (memory, CPU, start time, how much
  the subscription takes; a model process was 200–285 MB of RSS on 2026-11-29), with a target of at least 4 thinking at once. A
  stream that is only waiting (for a yes, for a coding run, for a reply) holds no model process: it is released after
  `assistant.idle_secs` and restarted from its card when it is needed again (A18.7). Warm spares: one at key-down, and one more
  while any stream is thinking. Above the limit a request waits ("Right after this one.") and starts when a process is free.
- **Routing, rules first** (no model, before anything else):
  - "stop", "cancel", "never mind" → the stream named, else the one with the floor;
  - a yes, a no or a pick while a question or preview has the floor → that item (D31, A18.4);
  - a correction within 20 s of a stream's request ("no, Sasha", "I meant staging", "actually make it tomorrow") → that stream as
    its next message (A17.11's correction rule);
  - "about X …", "back to X", "it", where X resolves to a stream's subject or a task (A18.7) → that stream, restarted from its card
    if it was released;
  - anything else → a **new stream**, at once, beside the others. When unsure it is a new stream: that is safe, because anything
    that leaves the machine still waits for a yes.
- **One request, several streams.** "Ask the auth thread to add MFA and tell Jazer I'm on it": the stream that gets it hands the
  independent parts to new streams with `stream_split {parts: [{job, subject?}]}` (assistant-only tool), so they run at once and
  each reports on its own. Parts that depend on each other (a new Jira key in a T3 prompt) stay in one stream as one combined
  preview (A17.2).
- **Streams know about each other.** Each gets the live streams (subject, state, one line) and the working set up front, so none
  redoes another's work; `stream_note {stream, text}` (assistant-only) hands a fact to another stream, read with its next message.
- **Seen and ended by voice:** "what are you doing?" lists the streams and tasks; "drop the Slack one" ends that stream (its preview
  is discarded, and she says so).
- "Undo that" undoes the most recent change across all streams and says which ("Undid the timer."). The usage guard applies per
  model request as today; a stream's turn costs what a turn costs (≈ 2.7 requests, A17.13).

### A18.4 One floor, one voice
- **Lanes in the voice queue.** Every line carries its stream or task and a priority. A line is never cut by a line of
  another stream; a reply finishes, then the next item by priority plays. A new slot `news` (task announcements) joins `ack`,
  `step`, `host`, `reply`, `question`, `confirm`, `error`; steps of a stream that doesn't have the floor are shown, not said.
- **Subject openers.** When two streams are in flight, the host starts each reply with its subject ("About Jazer:",
  "The auth thread:"), built from the working set, no model.
- **The floor rule (the safety core).** One question or preview holds the floor: on the Island, and the last one said. A bare
  "yes", "no", "send it" or "the second one" applies only to it, and only within 60 s of it being said, and only if nothing else
  took the floor since. Others wait, counted on the Island. "Next" moves the floor; "the Slack one", "send the message to Jazer"
  matches waiting items by their titles (host match, ambiguous → she asks "The Jazer message or the Robin one?"). A preview's text
  never changes while it holds the floor (V7); an edit makes a new preview that takes the floor. A spoken yes passes the speaker
  check (A17.11 part 2).
- **Barge-in** (the key) stops all lanes, as today.

### A18.5 Announcements: when she speaks unasked
- **Never** while the key is held, while she is saying a reply, while a call is recorded (A6), or in Do Not Disturb. Those wait.
- **When:** the first pause of ≥ 2 s after her last line, with the floor free. Several waiting items are said together, needs-you
  first: "Two things: the auth thread asks which store to use, and Robin replied." The first item then takes the floor.
- **What:** one sentence from the event's `said` (no model; A19.5 says where a coding run's sentence comes from) and, when there is
  an obvious next step, an offer ("Want a PR?", "Retry?"). An answer within 60 s answers the offer; silence leaves it waiting.
- **The Island** shows a news chip with the task's glyph and the waiting count; a distinct earcon for news (not the reply's).
- **Quiet rules** (`assistant_quiet` rows with an expiry; local, undo removes): levels `all` / `needs_you` / `none` for a while
  ("quiet until five", "only if something needs me") and mutes by kind or subject ("nothing about T3 till lunch"). Muted news is
  kept, not dropped. "What did I miss?" says the unheard items, newest last.
- **After a call** (A6's recording ends): "While you were in the call: …", the needs-you items only, the rest on the Island.

### A18.6 Tasks: watching things
- **Made by her** with the tool `watch {subject, until?, then?}` (local; undo cancels it), by the person ("tell me when …"), or
  **implicitly**: every coding-agent send or start (A19) makes a `watch_t3_run` task, so "tell me when it's done" is never needed.
- **Watchers are deterministic** code in `katnissd`, driven by events (T3's milestones, A19.2), by the stores that already sync
  (Slack followed conversations, Jira, PRs from the GitHub collector), or by time (the job queue, §1.4). No model runs to watch.
  Every event has an id; a task ignores one it has seen (idempotence).
- **`then`** says what happens when the condition holds: `say` (tell), `ask` (tell and offer the next step; the default), or
  `armed`: an action the person confirmed ahead, with its condition ("merge it once CI is green", "when it's done, open a PR").
  Approved by the human (D51). The preview names both ("When CI passes on PR 412, I'll merge it. OK?"); the yes arms it; it runs
  **once** when the condition holds and is announced ("Merged PR 412, as you asked."); if what it would do changed since the yes (new
  commits, a different value in its text, another target) it asks again instead of running; it ends with its watch, is listed by
  "what are you doing?", and "don't merge it after all" disarms it. The condition is checked by the watcher, never by the model.
- **Expiry:** a watch ends when its subject settles or after `assistant.watch_hours` (24); a coding run's watch lives as long as
  the run; reminders at their time.
- **Ops** (each with a capability entry, `said`, and a fake-model test, V2–V12): `task_list {state?, kind?, subject?}` and
  `task_get` (read), `task_watch` (local, undo cancels), `task_cancel` (local, undo re-arms), `task_snooze {until}` (local),
  `attention_list` ("what's waiting for me"; read), `attention_next` (moves the floor; local), `quiet_set {level?, mute?, until}`
  (local, undo), `missed_list` (read).
- **Restart:** tasks reload; each watcher reconciles its source (T3: the threads' current states, A19.2) and announces only what
  changed while it was down, once.

### A18.7 Coming back to something
- `resolve` gets the kind `task`; a request whose subject is a live task, or the working set's "it", starts a conversation primed
  with the task's card: the original request, the subject and its ids, the state, the last `said`, links. "About the auth thread,
  also add tests" an hour later needs no search and no old process.
- A preview still waiting from earlier retakes the floor when named ("back to the Slack message").

### A18.8 Drafts: dictating something long
- "New prompt for the auth thread", "let me dictate a message to Jazer", "draft a comment on AD-2320" open a `draft` task with its
  target. Each hold of the key adds what was heard (the A17.4 cleanup only, no model). The talk key's 60 s limit stays per hold; a
  draft has no limit beyond its target's.
- "Read it back" (said, or shown if long), "change the last part to …", "drop the second point", "write it up properly" (her model
  edits, shown as a diff), "send it" / "done" (it becomes the normal preview for its target, which then needs the yes). "Cancel the
  draft" ends it. The Assistant view shows the draft as it grows.
- While a draft is open, holds go to it unless the words are clearly a new request ("… and also, what's on my calendar" is not a
  draft line). The host's rule: a draft line never starts with her name or a command verb from the fast path; when unsure she asks
  "Add that to the prompt?".

### A18.9 The face
_Superseded by A21 (D55): the console draws the streams as tabs; the notes below stay as the minimum._
- **Island:** the floor conversation as today (A17.5, A17.12) plus a small stack: the number of active tasks and the worst state's
  glyph; the news chip (A18.5); "1 more waiting" beside a preview.
- **Assistant view:** sections Now (the floor), Waiting for you, Watching, Done today, as work-view rows (one line, status glyph,
  at most two accessories, dates in words). ↵ on a row takes the floor or opens the subject.
- Design system first (`design/system/05`/`06` and the Island spec), screenshots light and dark, the human signs off before gallery
  baselines change.

### A18.10 Spikes (before building)
- **P1, how many streams at once:** 1, 2, 4 and 6 model processes thinking together: memory, start time, whether each slows the
  others (all on `personal-team-2`), token and five-hour use; 10 overlapping sets from the eval set, dry run (≈ 120 model requests,
  asked first, D49). Sets `assistant.streams_max`.
- **P2, the routing rules:** replay the eval set's follow-ups and 20 recorded corrections through A18.3's rules; target: no
  correction goes to a new conversation, no new request goes to a running one. **As built (2026-11-29):** this machine had
  14 live turns and no recorded correction, so the corrections were written (`evals/assistant/routing.json`, 51 cases);
  51/51 after one widening (first run 50/51).
- **P3, timing by ear:** the human judges announcements in a 15-minute session with fake events (no model): the 2 s pause, batching,
  the earcon.

**As built (2026-11-29, branch `a18-streams`):** besides `assistant_tasks`, migration 020 adds `assistant_quiet` and
`assistant_news` (news kept until heard, one row per event), and tasks carry `seen`, `body` (a draft's lines), `stream`
and `snoozed_until`. A bare yes with nothing waiting is answered by the host. A19's part A18's acceptance needs is built
(`t3_threads`, `t3_send`, `t3_pr_merge`, `events/poll`), without the sign-in. Test hooks: `KATNISS_FAKE_RECORDING`,
`KATNISS_FAKE_DND`, `KATNISS_FLOOR_SECS`, `news_inject` with `KATNISS_FAKE_EVENTS=1`. A18.9 is superseded by A21 (D55).

### A18.11 Tests (fake `claude`, fake event sources; no model)
- Two, then four requests 2 s apart all run as separate streams; replies in finishing order, each with its subject opener;
  nothing refused as `busy`; a fifth over a limit of four waits and runs next.
- "Do X and tell Jazer Y" → `stream_split` → two streams; a dependent pair stays one combined preview.
- An armed merge: runs once when the fake CI passes; asks again when a commit arrived after the yes; disarmed by voice.
- Two previews open: a bare yes confirms only the floor one (the fake `slack-mcp` fails on the other); "the Jazer one" picks by
  name; a yes 61 s later asks again.
- An event during a recorded call: Island only, said once after the call; the same event twice: one announcement.
- Restart with a task active: reloaded, reconciled, announced once.
- Quiet rules: muted news kept and said by "what did I miss?".
- "It" after an announcement refers to its subject.
- A draft of three holds, an edit, "send it" → one preview with the whole text; a new request said mid-draft is not added to it.
- Every new op: capability entry, `said`, one fake-model test (V12).

### A18 acceptance
With fake `claude`, fake T3 (A19.12) and fake `slack-mcp`: the human's example (A18.1 scenario 1): the MFA prompt and the Slack
message 5 s apart → two previews in order, each confirmed by its own yes, each sent once; the fake T3 settles the run 2 minutes
later → "The auth thread is done …" said within 3 s if quiet, or right after a reply in progress; "make a PR for it" then refers to
that thread. By voice, once, by the human: the same, live (call count stated first).

---

## A19. T3 Code, tightly connected: every thread in every project by voice (D50; replaces A17.10; planned 2026-11-29; step 1 and the A18-free capabilities built on branch `a19-t3`, 2026-11-29)

The human wants to work with T3 Code only through Katniss: find any thread in any project, send it a prompt, hear a short answer
when it is done, answer its questions, follow up, organise threads, add projects, all by voice, with T3's own window optional.
A17.10 planned this over the `t3` CLI. T3 has since been found to ship an official API for outside agents, which does far more,
so this phase replaces A17.10. Forking T3 was considered and rejected (D50). The watching and the "several things at once" are
A18; this phase is what is specific to T3.

### A19.0 What T3 offers from outside (checked 2026-11-29: source `pingdotgg/t3code` at `d1a1ede5`, MIT; live server 0.1.14-nightly.20261127.5332)
- **The outside-agents MCP endpoint** (`docs/user/outside-agents.md` in T3): `http://127.0.0.1:3773/mcp` on this machine (the origin
  is in `~/.t3/userdata/server-runtime.json`). Probed: a request without a token gets 401 with
  `resource_metadata=…/.well-known/oauth-protected-resource/mcp`; scopes `orchestration:read`, `orchestration:operate`.
- **Sign-in:** OAuth authorization code with PKCE (S256), dynamic client registration (`/oauth/mcp/register`), public client (no
  secret), **no refresh token**; a sign-in lasts 30 days and is revoked in T3's Settings → Sharing & access. The person approves
  the first sign-in in the browser (an authorized T3 window, T3 Connect, or a pairing code from `t3 auth pairing create`) and picks
  an access level: Read only, Supervised (approval-required), Edits, Auto, or Full access. A thread Katniss starts can't run in a
  broader mode than that level.
- **Tools an outside client gets** (those not marked `hiddenFromOutsideClients`): threads `t3_thread_list` (all projects, statuses,
  settled, snoozed, title filter), `t3_thread_search` (title, branch, PR, project, then message text), `t3_thread_read` (messages or
  activity, paged), `t3_thread_launch`, `t3_thread_send` (`auto` / `queue` / `steer` / `restart`, `freshContext`,
  `outputSchema`), `t3_thread_wait`, `t3_thread_interrupt`, `t3_thread_update` (rename, regenerate title), `t3_thread_organize`
  (pin, snooze, settle, archive, mark unread, and their inverses), `t3_thread_configure` (provider, model, options),
  `t3_thread_transfer`, `t3_thread_send_attachments`, `t3_queue` (list, read, edit, cancel, reorder, promote to steer),
  `t3_pending_request` (list, read, respond: questions only); projects `t3_project_list/read/create/update/delete/clone`;
  `t3_worktree_list`; `orchestrator_capabilities` (providers, models, options); pull requests `pull_request_list/read/create/
  update/merge/review/respond`, `ci_logs`, `ci_rerun`, `watch_pull_request`, `link_pull_request(s)`, `list_thread_pull_requests`,
  PR guides; issues `list_issues`, `read_issue`, `create_issue`, `comment_on_issue`, `set_issue_state`, `link_issue`; T3's own
  `schedule_task` family; `t3_workflow`; environments (`t3_environment_*`); theme; T3 feedback.
- **Hidden from outside clients:** `delegate_task`, `create_threads`, `request_secret`, `html_render`, `preview_*`, `device_*`,
  `t3_worktree_handoff`, `t3_worktree_status`, `t3_submit_output`, `send_to_user`, `task_status`/`task_cancel`.
- **Events** (MCP extension `io.modelcontextprotocol/events`): `events/list`, `events/poll`, `events/stream`, `events/subscribe`
  (HTTPS webhooks, up to 1-hour leases), `events/unsubscribe`. Milestones: `thread.run_settled` (completed, failed, interrupted,
  cancelled), `thread.needs_input` (kind `user_input` or `approval`), `thread.input_resolved`, `pr.watch_wake`, guest requests, and
  workflow events. Each has a stable id, project, thread and parent thread, and `isSubagentChild`. **Kept in memory only (the latest
  1 000)**: a client that was away must read the current state, not replay.
- **Not reachable from outside, by design or not yet:** answering a **permission approval** ("grants no approval rights", "cannot
  approve a permission request"); **deleting a thread** (T3's UI has `thread.delete` on its own WebSocket protocol only); a turn's
  undo/checkpoint revert; forking a thread; project scripts and terminals; removing a worktree; a "run started" or progress
  milestone.
- **Headless:** `t3 serve` (no browser) and `t3 service install` (a background user service, `docs/user/background-service.md`).
  Today the desktop AppImage starts its own server (`bin.mjs --bootstrap-fd 3`), bound to `0.0.0.0:3773` (every interface, pairing
  still required).
- **Katniss already reads T3:** the collector (A2.3) reads `~/.t3/userdata/statev2.sqlite` read-only every 30 s (titles, projects,
  branches, PRs, deleted; 292 threads on 2026-11-28). That stays the fast source for names; the MCP is for live state and actions.

- **Checked while building (2026-11-29, the live server's own tool schemas and T3's source):**
  - `pull_request_create` and `pull_request_update` act on "this thread's" branch: they work only from **inside** a
    thread. From Katniss, "open a PR for it" is a `t3_send` asking the thread to open one (`t3_pr_open` is not a
    separate tool call).
  - `pull_request_merge` **requires `expectedHeadSha`** (the `headSha` of `pull_request_read`); `t3_pr` returns it.
  - `t3_thread_read` has two views, `messages` and `activity`; the thread's state is the `thread` object every read
    returns (`status`, `pendingRequestCount`, `openPullRequestCount`, `worktreePath`, `latestRunId`, `activeRunId`).
  - A question's answer is `answers: {<question id>: <option value or label, or the person's words>}` (a list when the
    question is `multiSelect`); `t3_pending_request list` gives `requestIds`, `read` gives `questions[]` with
    `options[{label, description, value?}]` and `allowCustomAnswer`.
  - OAuth: registration is JSON (`client_name`, `redirect_uris`), T3 signs the client id itself; loopback redirects
    match on any port; the token request is form-encoded with `resource`; the redirect carries `iss` (RFC 9207).
  - **Spike T4 (models, read only):** providers usable now are three Claude accounts ("Claude Personal Pro",
    "Claude Personal Team", "Claude Support") with the same models (Opus 5.5, Sonnet 5.5, Fable 5.2, Haiku 5.5; effort
    low…max, ultrathink), and OpenCode; Codex is signed out and Cursor needs a paid plan, so neither is picked. "Opus on
    high" goes to the account of the person's newest thread; with nothing to go by she asks which account ("pro",
    "team" settle it).
  - **Spike T8 (opening one thread, no agent turns):** outside clients get `t3-thread://v2/<environment>/<thread>`
    links, which nothing on this machine opens (T3 renders them as chips in its own window); with T3 Connect they get a
    hosted link instead. The desktop app's `t3code://` handler serves its sign-in only. So `t3_open` brings T3's window
    up (`gtk-launch com.t3tools.T3Code`) and says the thread's state; "a documented link to open one thread" stays in
    A19.10.

### A19.1 The connection (`katniss-connect/src/t3.rs`)
- **MCP over HTTP with `reqwest`** (already a dependency; no new one): JSON-RPC POSTs, SSE responses, the `Mcp-Session-Id` header,
  `initialize` → `tools/list` → calls. The base URL is the `origin` in `server-runtime.json`, else `t3.url` in the config.
- **Sign-in:** `katniss connect t3` and a Settings row (D41: a `system` capability by voice too): dynamic registration, PKCE, a
  localhost redirect listener (as `google.rs` does), the browser opened at T3's approve page. The token goes to the keyring like the
  other connectors' secrets, never to logs or the config. 30-day life, no refresh: an Inbox item "Sign in to T3 again" 3 days
  before it runs out, and at once on 401.
- **Access level: Full access** (the human, 2026-11-29), so she can start threads in the full-access mode the human uses. The
  person picks it on T3's approve page at sign-in.
- **Tools follow T3.** At connect Katniss reads `tools/list` and the coverage test (A17.2) places every T3 tool: in a Katniss
  capability below or in `EXCLUDED` with a reason. A tool T3 adds later becomes an Inbox item ("T3 has a new ability: …"), not a
  silent gap; a tool whose schema changed is reported, and its calls keep working while the fields they use are still there
  (fixtures of `tools/list` are recorded in tests).
- **Several machines:** every capability takes an optional `environment` (T3's linked environments), resolved by name ("on the
  VPS"). Off until the human links one.

### A19.2 Events and the mirror
- One `events/stream` per milestone (T3 streams one event name per request), reconnected with backoff and read on from its
  cursor. **Real data (2026-11-30):** T3 serves events only on the stateless 2026-07-28 protocol; the `events/poll` Katniss
  sent on its 2025-06-18 session was always "Method not found" (API-NOTES §7). Beside the streams, the threads a task
  follows are read every 2 s while they run (their steps; their end should the streams be down). Webhooks are not used (they need
  `T3CODE_MCP_WEBHOOK_ALLOWED_HOSTS` and a listener).
- **On every (re)connect: reconcile.** List the threads in `running`, `waiting`, `queued`, `starting` across all projects and the
  ones a task watches; compare with the mirror; turn each difference into the event it implies, once (A18.6's restart rule). This
  also covers a T3 restart or update.
- **The mirror** `t3_live` (thread id, status, run id, pending request ids, updated): the live state the collector's 30 s snapshot
  lacks. `resolve` and the Threads view read the collector's tables plus this mirror, so reads need no call.
- Events go to A18's watchers: `thread.run_settled` and `thread.needs_input` to `watch_t3_run` tasks, `pr.watch_wake` to
  `watch_pr`. **She announces what she is handling** (the human, 2026-11-29): threads she started or sent to, and anything the
  person asked her to watch ("keep an eye on the acme threads", "tell me about anything in T3" widen it; `t3.announce`). Other
  threads are still read and listed on request, never announced. Subagent children are muted.

### A19.3 Capabilities (A17.2 registry rows; each with words, a schema, `said`, examples and a fake-model test)
| Capability | T3 tool(s) | Class | Undo / note |
|---|---|---|---|
| `t3_overview {project?}` | `t3_thread_list` (all projects, by status) | read | "Three running, two waiting for you, four done since this morning." Needs-you first |
| `t3_threads {project?, query?, status?, settled?}` | mirror, then `t3_thread_list` / `t3_thread_search` | read | filters and counts (V9) |
| `t3_thread {thread, show: status\|reply\|activity\|changes\|question}` | `t3_thread_read`, `t3_pending_request read` | read | `changes`: `git diff --stat` of the thread's worktree, run locally by Katniss (T3 hides its worktree status from outside) |
| `t3_projects {query?}` | `t3_project_list/read` | read | |
| `t3_models {provider?}` | `orchestrator_capabilities` | read | "Claude Opus 5.5" → provider id + slug + effort options |
| `t3_queue {thread}` | `t3_queue list/read` | read | |
| `t3_pr {thread}` | `list_thread_pull_requests`, `pull_request_read`, `ci_logs` | read | "PR 412 is open, CI failed on lint." |
| `t3_start {project, text, title?, model?, effort?, plan?, mode?, worktree?, base?, branch?}` | `t3_thread_launch` | outside | the preview shows project, model, workspace and the full prompt; makes a `watch_t3_run` task |
| `t3_send {thread, text, how?: auto\|after\|now\|restart, fresh?}` | `t3_thread_send` | outside | `after` = queue, `now` = steer; makes a watch task |
| `t3_answer {thread, request, answers}` | `t3_pending_request respond` | the person's answer | a pick said by the person runs (it is their answer, D31); text she writes for it is a preview |
| `t3_stop {thread}` | `t3_thread_interrupt` | system | "Stop *OTP retry*?"; one yes |
| `t3_organize {thread\|threads, action}` | `t3_thread_organize` | local | undo is the inverse action; more than 3 threads at once → a preview with the list |
| `t3_rename {thread, title?}` | `t3_thread_update` | local | undo restores the old title; no title → T3 regenerates it |
| `t3_configure {thread, model?, effort?}` | `t3_thread_configure` | local | undo sets the old model back |
| `t3_queue_change {thread, item, action, text?}` | `t3_queue edit/cancel/reorder/promote_to_steer` | outside | it changes what an agent will be told |
| `t3_project_add {path? \| repo?, title?, model?}` | `t3_project_clone` then `t3_project_create` | outside | "Add ~/Work/foo", "clone acme/xyz into Work and add it" |
| `t3_project_change {project, title?, model?}` | `t3_project_update` | local | undo restores |
| `t3_project_remove {project}` | `t3_project_delete` | system | the folder stays on disk; says how many threads go with it |
| `t3_pr_merge {pr}` / `t3_pr_reply {thread, body}` / `t3_ci_rerun {thread}` | `pull_request_merge` (with `expectedHeadSha`) / `pull_request_respond` / `ci_rerun` | outside (merge: system) | "open a PR for it" is `t3_send` asking the thread (`pull_request_create` works only inside a thread) |
| `t3_pr_watch {pr}` | `watch_pull_request` | local | feeds `pr.watch_wake` → A18 |
| `t3_issue_link {thread, issue}` | `link_issue` | local | Jira keys resolve as today (A17.2) |
| `t3_open {thread? \| project?}` | the thread's `link` / `t3 app <path>` / Katniss's Threads view | local | nothing to undo |
| `attach` on `t3_start` / `t3_send` `{screenshot?, clipboard?, file?}` | `t3_attachment_prepare_upload`, then `t3_thread_send_attachments` or the launch's `attachments` | part of that preview | D52: only what the person asked for ("my last screenshot", "the image I copied"); a thumbnail on screen; her model sees name, kind and time only |
| `t3_headless {on \| off}` | `t3 service install` / `uninstall`, `~/.t3/service.env` | system | A19.9; off by default; undo is the other one |

- **Excluded, with reasons:** permission approvals (T3 refuses outside clients: `t3_open` is offered instead, A19.5); deleting a
  thread (not reachable; archive is offered); undo of a turn, fork, scripts, terminals, worktree removal (not reachable); previews,
  renders, devices, handoff (thread-only tools); T3's theme, MCP servers, environment linking, feedback and scheduled tasks (T3's
  own settings and features, used in T3; scheduled tasks may become capabilities later); workflows (later, with the human).
- **Several in one request** stay one combined preview (A17.2): "start threads for my three sprint tickets" is one preview with
  three rows; the Slack → Jira → T3 example (A17.10's acceptance, kept in A19.11) is one preview with the key filled in.

- **Her tool names:** the model reads the ops as `coding_*` (`coding_start`, `coding_thread`, …): tool names are letters
  and underscores, and what she reads names no product. The socket ops stay `t3_*`.

### A19.4 Finding things by voice
- `resolve` kinds `t3_project` (T3 project names, Katniss's projects, repo owner/name: "acme" → the Acme-co repos) and
  `t3_thread` (titles, then branch and PR titles, from the collector and the mirror; then `t3_thread_search` for message text,
  only when names don't settle it). Ties break by needs-you, then running, then most recent. Close candidates → a question with up
  to three choices, each with its state ("1. Keycloak web login, done, PR open").
- **Spoken states:** running, waiting for you, done, failed, stopped, queued; with "how long ago" in words.
- **"It", "that thread", "the other one"** come from A18's working set; an announcement makes its thread "it".
- **By what it did:** "the thread that changed the OTP service" → the collector's sessions (files touched, commits) through
  `search_memory`, joined to the T3 thread by its native session id (A2.3). Katniss knows more about past threads than T3's search.

### A19.5 Following a run: the loop the human asked for
- **Every start or send from Katniss** makes a `watch_t3_run` task (A18.6) and passes T3's `outputSchema` asking the agent to end
  its turn with `{said: one sentence to be spoken, ≤ 160 characters, no ids or URLs; needs_you: bool; next?: the obvious next step}`.
  The coding agent writes its own spoken summary in the turn it already runs: **no extra model call** (spike T5 checks every
  provider honours it and that it doesn't change the work).
- **Done** (`thread.run_settled completed`): "*The auth thread* is done: MFA is behind a flag and the tests pass." plus an offer from
  the state: no PR → "Want a PR?"; PR open → its CI; `needs_you` → "It wants you to look at the migration." Without an `output`
  (threads started in T3's window): the first sentence of the last reply, trimmed by rules; if that can't be spoken (code, a table),
  her model writes one sentence (one call, counted; `t3.summaries`, default `agent` as the human chose).
- **Failed / stopped:** "*X* failed: the build broke on a missing env var. Retry?" → "yes" is `t3_send how: restart` with the same
  text (a preview, since it runs the agent again).
- **A question** (`thread.needs_input user_input`): read with `t3_pending_request read`; needs-you priority; said as "*The auth thread*
  asks: Redis or Postgres for the retry counter? It suggests Redis." with the choices on the Island; the person's pick ("Redis",
  "the first one", "Postgres, and keep the TTL short") → `respond`. Several questions in one request are asked one at a time. A
  question answered in T3's window meanwhile (`thread.input_resolved`) is withdrawn from the floor and said so.
- **An approval** (`thread.needs_input approval`): "*X* wants permission to run a command. I can't approve from here: open it?" →
  "yes" opens T3 at that thread (`t3_open`). Katniss counts them per project; when one project asks often she says so once, since the
  thread's mode is the person's setting. An upstream request for an opt-in approval scope is A19.10.
- **Plan mode:** "plan it first" starts with `interactionMode: plan`. When the plan is ready: "The plan for *X* is ready: five steps,
  touching auth and the OTP service. Go ahead?" → yes sends "Go ahead with the plan" with the default mode. How a plan shows up from
  outside (a question, an approval, or a finished run) is spike T6.
- **Progress while it runs:** "how's the auth thread doing?" → its latest activity in words ("running the tests, eleven minutes
  in"), from `t3_thread_read view: activity`. No spoken updates unasked (they would be noise).
- **PRs:** `t3_pr_watch` after a PR opens (asked once per thread: "Watch its CI?"); `pr.watch_wake` → "CI passed on *X*'s PR" /
  "review comments on *X*'s PR: two, both about naming."

### A19.6 The person's day in T3, said out loud (the eval set and the acceptance list)
| Said | What happens |
|---|---|
| "What's going on in T3?" | `t3_overview`: counts by state, needs-you first, then "want the details?" |
| "What's waiting for me?" | needs-you threads one at a time; "next" moves on |
| "Catch me up on the auth thread" | its last reply's gist, changes (files, lines), PR and CI |
| "Open the thread about authentication in acme" | resolve → a question if several fit → `t3_open` + one-line status |
| "Ask it to add MFA" / "tell it to use the existing OTP service instead" | `t3_send` preview (`auto`: steers a running turn, else starts one) |
| "After it finishes, tell it to write tests too" | `t3_send how: after` (queued) |
| "Stop the migration thread" | `t3_stop` preview |
| "Start a thread in acme platform on a new worktree off main: fix Robin's OTP bug from Slack, Opus on high, plan first" | Slack read → `t3_start` preview with the prompt quoting the messages and links |
| "Start threads for my three sprint tickets" | Jira read → one combined preview, three rows |
| "Start a thread to fix this, attach my last screenshot" | `t3_start` with the screenshot attached (D52), its thumbnail in the preview |
| "Merge it once CI is green" / "if the tests fail, tell it to fix them" | an armed `t3_pr_merge` / `t3_send` (A18.6) |
| "I'm closing T3, keep it running" | `t3_headless on` preview (A19.9) |
| "Run the same thing on Codex too" | `t3_start` with the same text and the other provider |
| "Redis" (after its question) | `t3_answer` |
| "What did it change?" | `t3_thread show: changes` (diff stat said; the diff on screen) |
| "Open a PR for it" / "is CI green?" / "merge it" | `t3_send` preview asking the thread / `t3_pr` / `t3_pr_merge` preview |
| "Tell Robin the fix is up, with the PR link" | Slack preview (the PR from the working set) |
| "Link it to AD-2320" / "move AD-2320 to review" | `t3_issue_link` / the Jira capability (A17.2) |
| "Settle it" / "archive everything done in katniss older than a week" / "snooze the SSO thread till Monday" / "pin it" | `t3_organize` (bulk: a preview listing them) |
| "Rename it to OTP retry backoff" | `t3_rename` |
| "Switch it to Sonnet" | `t3_configure` |
| "Add ~/Work/foo as a project" / "clone acme/xyz and add it" / "remove the old playground project" | `t3_project_add` / `t3_project_remove` |
| "Tell the frontend thread what the API thread decided" | read one, `t3_send` the other (the preview shows the text) |
| "When the API thread is done, start the frontend one with its summary" | an armed `t3_start` (A18.6): one yes now, it starts when the API thread is done |
| "How much Claude do I have left?" | the existing usage report |
| "New prompt for the auth thread …" (several holds) … "send it" | A18.8 draft → `t3_send` preview |

### A19.7 Prompts she writes (from A17.10, kept)
- By default the prompt is what the person said after the A17.4 cleanup; she fixes only what was clearly misheard, never adds
  requirements. "Write it up properly" lets her expand it, shown in the same preview. Content she fetched (Slack messages, a Jira
  issue, a meeting's decision) is quoted with its links (D42). The preview always shows the whole prompt.
- What Katniss adds to a prompt goes through redaction (§1.6) first: it reaches a model through T3.
- Model and effort: "Opus on high" maps through `t3_models`; an unknown model is a question; nothing named → the project's default.
- A thread busy with a turn: "It's still working on the last one; add this after it, or tell it now?" (`after` / `now`).

### A19.8 Seeing it without T3's window: the Threads view
- A Katniss work view `t3` (panel extension, the rules of `design/system/06-views-katniss`): rows grouped Needs you, Running, Done
  (unread), Recent; one line each (title), a status glyph, two accessories (project, time in words), keys and ids in `keywords`.
- Detail: the last reply (Markdown), the pending question with its choices (↵ answers), changes, PR and CI, the queue. Actions call
  the same ops as the voice (V1): send, answer, stop, settle, archive, pin, snooze, rename, open in T3.
- Opened by "show me the threads" or ↵ on a T3 news chip. Design system first; screenshots light and dark; the human signs off.

### A19.9 Headless T3 (off by default; she turns it on when asked)
- The human (2026-11-29): it stays off by default, and when asked ("run T3 in the background", "I'm closing T3's window, keep it
  going") Katniss turns it on herself: `t3_headless on` (system class, one preview, one yes). It backs up `~/.t3/service.env` (if
  any) to `<file>.bak.katniss-<timestamp>`, runs `t3 service install`, writes `T3CODE_HOST=127.0.0.1` into `service.env` (this
  machine only; the human said yes), restarts the service, reconnects and re-reads `tools/list`, and writes the revert into
  PROGRESS. `t3_headless off` runs `t3 service uninstall` and restores the backup. A user service: no root needed.
- Spike T7 first: (a) whether the desktop app attaches to the service or starts a second server on the same `~/.t3/userdata` (if
  it does the latter, `on` closes the desktop app first and says so); (b) Katniss works with the desktop app closed; (c) `t3 update`
  keeps the service, and Katniss reconnects after it.

### A19.10 What to ask T3 for (the human sends it, through `t3 feedback` or an issue)
An opt-in approval scope for outside clients (so a spoken yes, matched by the host, could approve; D31 unchanged); thread delete and
turn undo for outside clients; a `thread.run_started` and a coarse progress milestone; a documented link to open one thread in the
desktop app. If T3 adds any of them, it becomes a capability under the same classes.

### A19.11 Spikes (before building; each says its cost first)
- **T1 sign-in:** registration, PKCE and the localhost redirect from Katniss; which access level lets Katniss start threads in the
  modes the human uses (no agent turns).
- **T2 events:** `events/stream` life and reconnect; what arrives for a Claude question, an approval, a Codex question; the 1 000
  buffer after a long sleep of the laptop (no agent turns: watched while the human works).
- **T3 send modes:** `auto`, `queue`, `steer`, `restart` on Claude, Codex and Cursor threads (in a scratch thread: ≈ 8 short agent
  turns on the subscription, asked first).
- **T4 models:** `orchestrator_capabilities` names every provider, model and effort option the human uses (read only).
- **T5 `outputSchema`:** each provider returns `said` and the work is unchanged (≈ 6 scratch turns, asked first).
- **T6 plan mode:** how a Claude plan reaches an outside client (2 scratch turns).
- **T7 headless:** A19.9.
- **T8 opening one thread:** the `link` T3 returns, `t3code://` and `t3 app` (no agent turns).

### A19.12 Tests (no model, no T3)
- A **fake T3 MCP server** (`tests/fixtures/fake_t3.py`): serves recorded `tools/list`, threads, questions and an events stream from
  a script; fails the test on any write before the person's yes.
- Cases: the A17.10 pair (several matches → a question and nothing opened; one match → opened with a one-line status; "ask it to add
  MFA" → a preview, sent once on the yes, twice-confirmed sends once); a project T3 doesn't know → said, no error; the A18 loop
  (send → `run_settled` → the announcement from `output.said` → "open a PR for it" → a preview for that thread); a question → said
  with choices → "the first one" → `respond` once with that answer; an approval → `t3_open` offered, nothing approved; the same
  event twice → one announcement; the server restarted mid-run → reconciled, one announcement; a 401 → the Inbox item and no retry
  loop; a new tool in `tools/list` → the Inbox item, coverage test names it; bulk archive of 5 → one preview.
- **Across connections (the human's example, D42, from A17.10):** Robin's Slack issues today → a T3 thread in acme-platform on
  Opus 5.5 medium → a Jira story in AD Sprint 10: one combined preview; nothing written before the yes; the issue first, its key in
  the prompt; "only the ticket" creates only the issue; a failed create sends nothing to T3.

### A19 acceptance
The tests above green, and by voice, once, by the human (call count stated first), with T3's window closed (after T7): "what's
going on in T3", "open the thread about authentication in acme" (a question), the pick, "ask it to add MFA" (yes), a Slack
message while it runs (yes), the spoken "done" with its offer, "open a PR for it" (yes), "settle it".

### A19.13 Order
1. A19.1 connection and sign-in, A19.4 resolution, the read capabilities (no A18 needed); spikes T1, T2, T4, T8.
2. A18.2–A18.4 (tasks, the floor, lanes, parallel turns).
3. A19.2 events and the mirror + A18.5–A18.7; then A19.5 (spikes T3, T5, T6 first).
4. The outside and local capabilities of A19.3; A19.6 as the eval set.
5. A18.8 drafts; A19.8 the Threads view; A18.9 the Island.
6. A19.9 headless (T7 first). Armed actions (A18.6) with the PR and run watches.


---

## A20. Root actions by voice (D53; planned 2026-11-29, nothing built)

The human: "I need to give katniss sudo access." Checked 2026-11-29: `sudo -n true` asks for a password; `pkexec` is installed and
omarchy-shell's polkit plugin draws the password dialog (`/usr/share/omarchy/shell/plugins/polkit`). T3's background service
(A19.9) is a user service and needs no root.

- **Her model never gets a root shell.** Root work is done by the daemon, by one of two paths, each a `system` capability (a preview
  with the exact effect; D31):
  1. **Named root actions, a spoken yes is enough.** A small root helper `katniss-root` (our own Rust binary, root-owned in
     `/usr/local/lib/katniss/`) accepts only typed requests from an allow-list, and one sudoers drop-in lets the daemon's user run
     it without a password: `/etc/sudoers.d/katniss` = `<user> ALL=(root) NOPASSWD: /usr/local/lib/katniss/katniss-root`, checked
     with `visudo -c` before it is moved in. The first list: start, stop or restart a system service from a named set (bluetooth,
     NetworkManager, cups, docker, …); install or remove a named repo package with pacman (never an AUR build as root); mount or
     unmount a removable drive; set the time zone; read the system journal (`journalctl -b`, redacted before her model sees it).
     The helper checks every argument again (it trusts nothing from the daemon), logs each call to the journal, and refuses the rest.
  2. **Any other root command, the person's password each time.** The preview shows the exact command line; on the yes the daemon
     runs it with `pkexec`, so the system's own password dialog appears and the person types the password. A spoken yes alone never
     runs an arbitrary command as root. A full system update goes this way (or through Omarchy's own update command).
- **Never, refused with the reason:** the lock screen, the bootloader, PAM, `/etc/sudoers*` beyond the one drop-in, users and
  passwords, disk partitioning (CLAUDE.md: nothing that could leave the session unusable).
- **Install and remove:** `katniss setup root` (the human's sudo once: the helper and the drop-in, with a backup of nothing
  overwritten); `katniss setup root --remove` deletes both. The revert goes into PROGRESS when installed. Adding an action to the
  list is a code change with tests, never a setting.
- **Spikes:** R1 `pkexec` started from `katnissd` (a user service) shows omarchy-shell's dialog and returns the exit code and output;
  R2 the drop-in passes `visudo -c`, and the helper refuses malformed requests (its parser fuzzed in tests).
- **Tests (no root in CI):** the helper's parser (allow-list, argument checks, refusals), every root capability is `system`, a fake
  `sudo` and a fake `pkexec`; the model's connection has no tool that reaches the helper or `pkexec` except these capabilities.
- **Acceptance:** "restart bluetooth" → preview → yes → `bluetooth.service` restarted, said; "install htop" → preview → yes →
  installed; "show me the last kernel messages as root" → preview with the command → yes → the password dialog → the output, short.

## A21. Her console: the Island shows what she found, a tab per stream, a view that knows itself (D55; built 2026-11-29; tabs become her topics in A22, D56)

The human (2026-11-29): "When I ask how many of my Jira tasks are pending, instead of it just saying the names, I would prefer
it shows me the results actually with the Jira tasks. The result being shown doesn't have to match the voice at all … should
handle things like tables … The size of the island can stretch as much as needed to fit the content. With A18 done … the island
becomes my only way of interacting with Katniss and to have continuous conversations, so it should be redesigned like a chatbot
UI." Then: when another, unrelated request comes, "it should just add another tab and process and show results there and I
should be able to switch to another tab by voice … 'show me what happened with the Slack task' … The whole island should be
intelligent and self aware." And: the voice stays as it is, the text "more detailed", "direct and to the point", from a prompt
written for it. "Think of it like an orchestrator which I can control via voice instead of just an interface for Katniss."

So the Island stops being a caption under her voice (A17.12: three lines, 120-character titles, the full text "in the Katniss
view") and becomes **her console**: the place where every stream of A18 lives, where results are shown as results (tables,
issues, messages, diffs), and which knows what it shows, so "the second one", "only the overdue ones" and "show me the Slack
one" work by voice. Her voice keeps doing what it does well: a short spoken answer. The screen does what voice can't: the
whole answer, precisely. This phase supersedes A17.12's size limits and A18.9 (the face of streams), and A17.5's "full text
lives in the Katniss view" (D55).

### A21.0 What exists to build on (read 2026-11-29)
- **Two texts per turn already.** Her instructions (`crates/katniss-llm/src/assistant.rs`) put detail after a line `---`
  ("shown, never spoken"); `split_reply` splits it; the engine then flattens it with `speech::plain` into `t.screen`, and the
  Island never shows it (A17.12 draws only the spoken words). So the screen part is written today and thrown away as text.
- **A renderer for structured content:** `Prose` and its blocks (`design/system/04-content-rendering.md`: heading, list,
  table, properties, callout, diff, mail, timeline, metrics, sources, code), with the legacy Markdown → blocks conversion
  (GFM tables and task lists) and streaming parse from the Ask view.
- **The Island** (`ui/qml/Katniss/Island.qml`, `VoiceIsland.qml`): a layer-shell surface on the overlay layer, top centre,
  `keyboardFocus: None`, its height following its content (560 px wide in voice shapes; the screen is 1536×960 logical at
  ×1.25). Its state comes from `katnissd` (`face.rs`, activity `katniss.voice`), its light from `voice_level`.
- **Her screen in the panel** (A17.5, retired by this phase, `panel_ext/assistant.rs`): the conversation as one reading surface (turn headings,
  steps as a timeline, previews as callouts, Undo), live from the `assistant` topic.
- **A18** (planned): streams, the floor, tasks, the attention queue, the working set, drafts. This phase is their face.

### A21.1 What the person should be able to do (the scenarios this phase is judged by)
1. **Results, not a recital.** "How many of my Jira tasks are pending?" She says "Seven, and two are overdue." The Island
   opens a card: "7 open in this sprint" over a table of the seven real issues (key, summary, status glyph, due in words),
   overdue first, sorted the way it says. Nothing in it was retyped by the model.
2. **Ask about what you see.** "Only the overdue ones" filters the table; "sort them by priority" re-sorts it; "what's the
   third one about?" answers about that row; "move the first one to In progress" makes a preview on that row; the row's status
   changes in place when it moves. Filter and sort need no model request.
3. **More said on screen than aloud.** "What did we decide about the auth migration?" She says two sentences; the card has
   the decision, who made it, when, what's still open, and its sources (the Ask pattern: citations, `sources` block).
4. **A tab per stream.** While the Jira card is open: "tell Jazer on Slack I'm on it." A second tab, "Jazer · Slack", opens
   beside "Jira · sprint" and shows the preview; her yes sends it; the tab shows "Sent" and settles. "Show me the Jira one"
   brings the table back, as it was left.
5. **Switching by meaning, not by number.** "Show me what happened with the Slack task", "back to the auth thread", "the
   one about the migration", "next tab", "show me everything" all work, by voice and by keys (Ctrl 1–9, Ctrl Tab).
6. **She tells you where things are.** "What are you doing?" opens the overview: every stream and watch as a one-line card
   with its state glyph. A stream that finishes while you read another one never steals the view: its tab glows and counts
   "1 new"; she says it at the next pause (A18.5).
7. **A yes goes to what you see.** With two previews open, the one on the visible tab is the floor; a bare "yes" can only
   confirm that one (A18.4's rule, made visible).
8. **A real chat when you want one.** A tap of the talk key (Super+Alt+A) or a click on the Island: it takes keyboard
   focus, shows an input line, and the history of each tab scrolls; type a follow-up, Esc gives focus back to the window you
   were in. Holding the key talks, as today, with the console open.
9. **It gets out of the way.** A spoken-only answer folds back as today. A card stays while you use it, then folds to the
   pill with its tab count; "hide", "bring it back", "bigger", "smaller" and "pin it" work by voice.

### A21.2 The console's anatomy
- **Shapes** (one surface, one activity, growing out of A17.12's face; never a second window):
  | Shape | When | Size | Content |
  |---|---|---|---|
  | Pill | rest, or folded with work in flight | as A17.12 | her light; with streams: the count and the worst state's glyph (A18.9) |
  | Face | a turn with no card | A17.12's bar | the ribbon, the heard words, her lede (below) |
  | Card | an answer with something to show | grows to fit: width 560 → 720 → 880 by content (a table wider than 720 asks for 880), height up to 70 % of the screen, then the card scrolls | tab strip (when > 1 tab), the turn, the card, its actions |
  | Console | summoned, typing, or "pin it" | as Card, plus the input line; history above | the whole tab, scrollable, with focus |
  | Overview | "what are you doing?", Ctrl 0 | as Card | every stream and watch as a one-line card |
- **A turn in the console** (chat layout, newest at the bottom, top to bottom): the person's words as heard (a correction
  shown as *Heard "Jazair" → Jazer*); her **lede**, the spoken sentence in a larger type, revealed with her voice; her **steps**,
  one live line ("Searching Jira for your open issues…") that collapses to "Checked Jira · 1.2 s" when done; the **card**
  (A21.3), which appears as soon as it is ready and is never paced to the voice; the **actions** row (a preview's Send · Edit ·
  Don't send, Undo, the card's own actions); up to three **suggestions**, each something you can say ("Move them to done",
  "Only mine", "Draft a standup from these").
- **The lede's reveal, smooth** (answers the human's "jarring and stuttery", PROGRESS 2026-11-29): a continuous per-glyph
  fade driven by a clock interpolated between the heard positions (60 Hz in the renderer, corrected toward each `voice.spoken`
  update, never jumping back and never ahead of her voice by more than one word); the 240-character window goes, because the
  console scrolls; a long lede wraps and the turn grows.
- **Tabs:** one per live stream (A18.2), titled by the host from the stream's subject in the working set, no model
  ("Jira · sprint", "Jazer · Slack", "Auth thread"); a state glyph (thinking: a moving comet; needs you: a still accent dot;
  watching: an eye; done: a check, for a while; failed: a warning); a "new" count when something happened there unseen. At most
  five shown, the rest under "+3". A done tab closes 10 minutes after it was seen, into the history ("earlier today");
  a stream with an active task keeps its tab while the task lives.
- **Motion and look** (the sci-fi feel of A17.12, our own): a card materialises out of her ribbon (the light sweeps across
  it once, `Motion` tokens), tabs slide in from the strip's end, a table's rows arrive in one short stagger, a live value
  changes with a brief glow; Reduce motion makes every one of them a fade. Designed first in Claude Design (A21.10, step 1).

### A21.3 Cards: results shown from the data, not retyped
The core idea: the model decides **what** to show and **how**; the rows come from the tool results of that turn, so they are
real, current, cheap in output tokens, and can't be mistyped.
- **Her reply** keeps its shape (A17.2): the spoken part, a line `---`, then the screen part, which is Markdown (headings,
  paragraphs, lists, GFM tables, citations `[n]`) plus **result blocks**, fenced:
  ````
  ```results
  from: jira_search          (a tool call of this turn; the latest if there are several)
  title: 7 open in this sprint
  columns: key, summary, status, due
  where: status != Done
  sort: due
  ```
  ````
  `from` names the call; `columns` picks fields of its rows; `where`/`sort`/`limit` are a small, closed grammar evaluated by
  the daemon. An unknown field or a call that didn't happen degrades to her Markdown, never to an error on screen.
- **No extra model request.** The screen part comes after the spoken part in the same answer, so her voice starts as today
  and the card streams in behind it. Gate: requests per turn and time to first word unchanged from the A17 baseline (A21.11).
- **Entity rows.** A result row whose source is an entity the daemon knows (Jira issue, Slack message or thread, PR, commit,
  todo, time entry, meeting, mail, person, app, file, T3 thread) is drawn as an **entity row**: its glyph, one line, at most two
  accessories, status as a glyph (the work-view rules of `06-views-katniss.md`), with its own actions (open, and the ops it
  allows: move, comment, assign, reply, start timer…). ↵ or a click opens its detail **inside the card** (the same detail
  the work views draw); Esc returns to the list.
- **Live cards.** A card subscribes to its entities: a moved issue changes in place, a timer counts, a PR's CI glyph turns,
  a T3 run (A19) shows its steps. Updates come from the stores and events the daemon already has (A18.6's watchers), not from
  the model; the card says "updated 2 min ago" when its source can't update live.
- **New blocks** (added to `04-content-rendering.md`, drawn by `Prose`): `results` (a table or list of entity rows with
  sort and filter state), `entity` (one item: properties, the latest activity, actions), `progress` (a stream's or a run's
  steps, live), `suggestions` (chips that are also things to say), `preview` (what a yes would send, exactly; already the
  `mail`/`diff`/callout forms, framed as the floor's item). Existing blocks are used as they are.
- **Size:** a card shows at most 50 rows (then "Showing 50 of 212 · say 'show all'", which pages the rest in); a table wider
  than the console scrolls sideways inside the card; a detail is capped as `Long text` says (64 KiB).
- **Stored:** each turn keeps its screen part (`assistant_turns.screen`, now the Markdown as written, not flattened) and a new
  `show` (JSON: blocks with the tool results they were built from, redacted and capped), so a tab reopened from history draws
  the same card without a model call, and says how old it is.

### A21.4 What she writes for the screen (her prompt for it)
A section of her instructions, versioned like Appendix B's prompts, with worked examples from fixtures:
- **Answer first.** The first line is the answer as a heading ("7 open in this sprint · 2 overdue"); then the evidence. No
  preamble, no restating the question, no sign-off, no "here is".
- **Data as data.** Things with two or more attributes are a `results` block (or a table when they don't come from one tool
  call); three or fewer plain items are a list; a single item is an `entity`. Never retype rows a tool returned.
- **Precise where voice is gentle.** IDs, links, exact dates and numbers in digits belong on screen (the voice keeps its rules:
  no IDs, numbers in words). Truncation is said ("7 of 23").
- **Only what was found.** Every fact on the card comes from this turn's tools or the working set; when nothing matched, a
  neutral callout says what was searched.
- **The next step, as something to say.** Up to three suggestions, each a request she can take as spoken.
- **Budgets.** The screen part ≤ ≈ 250 words of prose plus blocks; longer detail goes into collapsed sections; a spoken part
  that would only repeat the card is shortened to its headline ("Seven, two overdue.").
- **The voice part doesn't point at the screen** every time; "They're on screen" only when the card is the answer (a list of
  more than five).
- Judged in the opt-in live evaluation (D49): a yes/no rubric for the screen part (answer first, no filler, data as a block,
  nothing invented, suggestions sayable), on the eval set, its call count stated first.

### A21.5 Tabs and the floor: what you see is what a yes confirms
- **A tab is a stream** (A18.2); the overview is the attention queue (A18.2) drawn. Opening a stream opens its tab; ending a
  stream ("drop the Slack one") closes it, with what it discarded said.
- **The visible tab holds the floor** (D55, tightening A18.4): a bare yes, no, "send it" or "the second one" applies only to
  the visible tab's question or preview, within A18.4's 60 s, only if the tab hasn't changed since it was said. Showing another
  tab moves the floor there; an announcement never switches tabs by itself.
- **The view moves only when you move it, or when she speaks for a tab** (the human, D55, amended 2026-11-29). A new
  stream's tab comes to the front when it is the request you just made, and any tab comes to the front when she says its
  answer, question or preview (not within 8 s of you choosing a tab). A stream that finishes or needs you while another tab is in front never comes forward by itself: its
  tab glows and counts "1 new", she says it at the next pause (A18.5), and you switch to it by voice ("show me the Slack one")
  or keys.
- **Switching by voice** is host routing first (A18.3's rules gain one): "show / back to / go to / open + a subject" → the
  tab whose subject, title or task matches (the working-set matcher of A18.4; ambiguous → she asks "The Jazer message or the
  Robin one?"); "next / previous tab", "show me everything", "close this", "close the finished ones". When the rules don't
  match, the model has the tool `console_show {stream}` with the tabs listed in its context.

### A21.6 A view that knows itself
- **The console reports what is on it** to the daemon, as state, not pixels: the tabs, the visible tab, the card's blocks
  with their row order after sort and filter, the selected row, what is scrolled into view, the size, whether it has focus
  (`console_state`, panel → daemon, on change, debounced 200 ms).
- **She gets it as context** (V4, "this works"): every turn of a stream carries its visible card's rows in order (entity refs
  and their spoken names, never the whole data), so "the third one", "that issue", "the ones from Robin", "this table" resolve
  without a search; "what am I looking at?" is answered from it.
- **Host operations on what is shown, no model:** `card_filter {text|column=value}`, `card_sort {column, order}`,
  `card_reset`, `card_select {row}`, `card_open {row}`, `card_read {rows?}` (reads rows aloud from their `said`, e.g. "AD-2320,
  fix login, in progress, due Friday"), `card_copy` (as Markdown), `card_more` ("show all"). The fast path (A17.13) matches
  their common phrasings; anything else goes to her with the card as context.
- **Actions on rows are the ops that exist** (D40): "move the first one to In progress" is `jira_transition` on that row's
  issue, a preview the person confirms on the visible tab (V5).
- **About itself:** "what's in the other tabs?" (one line each), "close everything that's done", "clear the console",
  "make it bigger", "pin it" / "unpin".

### A21.7 Focus, size and staying out of the way
- **The talk key opens it** (the human, D55: "normal Super Alt A opens it"; no new binding). Key down opens the console
  (or the face, when there is nothing to show yet) and listens, as today; a **tap** (released within 300 ms with no speech
  heard; today such a press is dropped as too short, A17.4) opens the console with keyboard focus for typing; a tap while it has
  focus folds it. Hyprland's binding is unchanged; the press and release already reach `katnissd`.
- **Focus only when asked.** The console takes keyboard focus (`WlrKeyboardFocus.OnDemand`) on a click, a tap of the talk key,
  or "let me type"; Esc, a click elsewhere, or 30 s idle with an empty input gives it back to the window that had it. An
  announcement, a new tab or a live update never takes focus.
- **Folding.** A spoken-only answer folds as today (A17.12). A card stays open while it is used (pointer over it, focus,
  scroll, a voice request about it) and folds to the pill 45 s after the last use, unless pinned; "bring it back" or a click on
  the pill reopens it as it was. Esc folds at once.
- **Placement.** Top centre on the focused output, growing downward; never over a fullscreen window unless summoned; during
  a screen share or a recorded call the console shows the floor's line only (A17.5's recorded-call rule), and a card opens only when
  asked. Do Not Disturb keeps the pill still.
- **Size follows the answer** (the human: "its size anyways depends on the response"): the console is as big as its
  content within the limits of A21.2 (agreed "for now", D55); "bigger" / "smaller" step through them, kept per tab.
- **Keys** (`02-keyboard.md`, through `KeyRouter.qml`, only while focused): Ctrl 1–9 tabs, Ctrl 0 overview, Ctrl Tab /
  Ctrl Shift Tab, ↑↓ rows, ↵ open, Esc back / fold, Ctrl W close tab, Ctrl P pin.

### A21.8 Where it is built (one project, D47)
- **The console is her only screen** (the human, D55). `ConversationView.qml` (tabs, turns, cards, input) lives in the
  Island and carries her animated personality: A17.12's ribbon, light and shapes are the console's own top edge and voice,
  so it breathes while she works and glows while she speaks at every size, not only in the bar. The panel's Assistant view
  (A17.5, `panel_ext/assistant.rs`, the "Talk to Katniss" command and its views) is retired when the console lands; the
  command stays as a way to open the console (`console_open`), and `06-views-katniss.md` → Assistant points to the console
  spec.
- **State is the daemon's** (D40: nothing is computed only in the UI): tabs, turns, cards, sort/filter state, the floor. The
  panel draws and reports; every button, key and gesture is an op. Ops (each with its capability entry, `said`, undo where
  local, fake-model test, V2–V12): `console_open {stream?}`, `console_close`, `console_pin {on}`, `console_size {step}`,
  `console_show {stream | overview}`, `console_close_tab {stream | done}`, `console_state` (panel only, `EXCLUDED` from her
  tools: it is the view's own report), and the `card_*` ops of A21.6.
- **Wire:** a new `hello` capability `island-console`; the `assistant` topic gains `tab` and `card` events (a card's blocks,
  then patches: rows changed, sort, filter, live updates). Older panels keep A17.12's face.
- **Engine:** `split_reply` keeps the screen part as written; a `show` builder resolves `results` blocks against the turn's
  tool results (redacted first, §1.6) and emits blocks; live cards register with A18.6's watchers by entity.
- **Design system first:** `01-anatomy.md` (the console's shapes and sizes), `02-keyboard.md` (its keys), `03-motion.md` (card,
  tab and row motion), `04-content-rendering.md` (the new blocks), a `components/Console` spec with every shape and state in
  light and dark; the human signs off before gallery baselines change.

### A21.9 Privacy
- The screen shows what she found, on this machine; what is shown follows the rules of what she may read (window titles never;
  clipboard entries only the ones asked about, D38; secret files never).
- `console_state` goes to her model as entity refs and spoken names only; the card's full data stays in the daemon.
- The stored `show` is redacted before it is written, like `say` and `screen` (§1.6), and kept with its conversation (7 days).

### A21.10 Order of work
1. **Design in Claude Design** ("Katniss — Console"): every shape, a turn, the Jira results card, an entity detail, a preview,
   tabs with each state, the overview, focus and fold, in four themes, as a prototype that moves; the human picks and signs
   off. Then `design/system/` as A21.8 says.
2. **Cards without tabs** (needs no A18): the screen part kept, `results` blocks, entity rows, the prompt (A21.4), the Card
   shape on today's single conversation. Spike C1 first.
3. **The console:** focus, the talk key's tap, folding, history, input, her face at every size, the smooth lede; the
   panel's Assistant view retired.
4. **The view that knows itself:** `console_state`, the `card_*` ops, rows as context.
5. **Tabs** (after A18.3–A18.4): a tab per stream, the floor on the visible tab, switching by voice, the overview.
6. **Live cards** (after A18.6): entities updating in place.

### A21.11 Spikes (before building)
- **C1, her screen part:** with the new instructions, the eval set's requests (dry run, D49) answered live: well-formed
  `results` blocks ≥ 95 %, no invented rows, output tokens and time to first word against today; requests per turn unchanged
  (≈ 40 model requests, asked first).
- **C2, a surface that grows:** in Quickshell 0.3.x on Hyprland 0.56, resizing a layer-shell surface each frame vs drawing
  inside a fixed largest surface with an input mask that follows the card: frame time (p95 ≤ 16.7 ms), CPU (≤ 3 % animating,
  0 % at rest), clicks through the empty part, and whether `OnDemand` focus returns to the previous window on Esc.
- **C3, switching words:** 40 phrasings of "show me X" against fake tabs through the host rules: the right tab ≥ 95 %, never
  a wrong tab silently (no model).
- **C4, reading:** the human judges a recording of scenario 1–4 with fake data: sizes, folding, the glow and count of a tab in the background.

### A21.12 Tests (fake `claude`, fake stores and events; no model)
- A reply with a `results` block draws the rows of that turn's tool result, with columns, filter and sort as written; a
  block naming a missing call or field falls back to her Markdown.
- "Only the overdue ones", "sort by priority", "the third one", "read them to me", "copy that" run with no model request.
- "Move the first one to In progress" makes a preview on that row's issue; confirmed, the row's status changes in place.
- Two streams: two tabs; a bare yes confirms only the visible tab's preview; switching tabs moves the floor; a finished
  stream in the background glows and counts and never comes forward by itself.
- "Show me what happened with the Slack task" → that tab; an ambiguous one asks.
- A tab reopened from history draws its card from `show`, with its age, without a model call.
- The console never takes focus on its own; Esc returns focus.
- Island harness (offscreen): every shape and state of `components/Console`, in light and dark; the keymap check.

**As built (2026-11-29, branch `a18-streams`):** step 1 designed and signed off in Claude Design ("Katniss — Console").
Steps 2, 4 and 5 built, step 3 in part: her screen part kept as written; `results` / `suggestions` fences resolved by the
host against the turn's tool results (`assistant/show.rs`, migration 021 `assistant_turns.show`); the card belongs to the
stream and stays until a later turn shows another; `card_filter/sort/reset/more/read/select` matched by host rules when a
table is in view, no model; a request about rows on screen goes to the stream that shows them, with the rows as context;
a confirmed move on a row changes it in place; tabs from A18's streams, `console_show/open/close/pin/size/close_tab`,
`console_state`; switching by meaning ("show me the Jira one", "next tab", "show me everything"); the visible tab holds the
floor (a tab with nothing waiting leaves the floor empty, and a bare yes then confirms nothing); `ConsoleView.qml` in the
Island (card, console with input and on-demand focus, overview, tabs on her thread). The panel's `island-console`
capability and the `console` block (≤ 256 KiB, Markdown turned into blocks by the panel). Not yet: the talk key's tap to
type, Ctrl 1–9 / Ctrl Tab / ↑↓ keys, an entity's detail inside its card, history above the current turn, the per-glyph
lede reveal, spikes C1 (≈ 40 model requests, asked first), C2 (surface growth and CPU, live), C3, C4, and the retirement of
the panel's Assistant view (waits for the console to be installed).

### A21 acceptance
With fake `claude`, fake Jira and fake `slack-mcp`: "how many of my Jira tasks are pending?" → spoken "Seven, two overdue",
the card shows the seven issues of the fake store (key, summary, status, due), overdue first; "only the overdue ones" → two
rows, no model request; "move the first one to In progress" → preview on that row → "yes" → the row's status changes in
place. Then "tell Jazer on Slack I'm on it" → a second tab with the preview → "yes" → sent once; "show me the Jira one" → the
filtered table as left; a bare "yes" with the Jira tab visible confirms nothing on the Slack tab. Gates: requests per turn and
time to first word unchanged from A17's baseline; the card drawn ≤ 150 ms after her screen part ends; Island CPU 0 % at rest,
≤ 3 % animating. By the human, once, live (call count stated first).

---

## A22. Katniss as the middle-man: the model directs (D56; planned 2026-11-29; steps 1–5 built 2026-11-30, A22.17; the old routing stays behind `assistant.mode = "streams"` until the human's acceptance by voice)

The human (2026-11-29, after a night of real use by voice): "do you think we can solve the 'dumbness' of katniss more if we
relied more and gave more power to claude itself … I am okay with more model calls as long as it becomes as intelligent as
when i talk to claude normally in chat but just with all our tools"; "Imagine katniss's job only handling claude the tool
access, the system functionality handling (everything that it can do via UI - battery, system resources etc), and claude being
the one using it and guiding katniss as to what to say and what to do"; "'lets go back to the refund topic and continue there' is
a line which logically means going to the refund related tab and then continuing conversation there"; "as much power to agent as
possible". First-word speed is deliberately left for later host engineering (A22.11).

**Why.** Every failure of the night was in what the host decided before the model saw the words (`orchestra.rs`'s 2,500 lines
of word-list routing, the console and card word lists, the ears' name snapping, per-stream processes that forget after three
idle minutes) or in plumbing; none was the model's reasoning (PROGRESS, 2026-11-29: real-use rounds, voice runs). Spike S1
(`spikes/s1-model-first/`, result-20261129.json) gave one Sonnet session at high effort all 272 tools, a people-and-work
reference it wrote itself (`katniss assistant knowledge`), and the host only relaying: an 11-step conversation across mail →
Jira (KAN-300 created, commented, moved) → Slack → todo held in one topic; every mishearing fixed (male → mail, CAN → KAN,
toto → todo, Juser → Jazer, the nail tab → the mail tab); every topic right; first word median ≈ 3 s; 36 requests for 16
utterances. The host's routing had split the same conversation into four streams and moved the wrong real issue.

### A22.1 The contract: who does what

| She (the model) | Katniss (the host) |
|---|---|
| Understands what was heard, mishearings included (the knowledge reference, the conversation, the screen) | Ears: the talk key, wake word, VAD, whisper, the speaker check (D44 (2)); only non-semantic cleanup (repeats, noise) |
| Decides the topic (tab) of every request, opens, switches, renames and closes topics | Voice: her lines, barge-in, the earcon; later, instant local lines (A22.11) |
| Chooses and chains tools; decides when to ask (only before something costly and unsettled) | Every capability as a tool (D40 registry): Katniss's ops, the panel's (apps, system, timers, clipboard under D38, files), Slack, Jira, mail, T3 |
| Drives the console: topics, overview, scroll, size, card filter / sort / read / select / more | Draws the console and the Island from what she directs; reports what the person did on it (clicks, typing) to her as notes |
| Writes what to say (short spoken part) and what to show (screen part, `results` blocks) | Gives her the screen and the "now" in every message (A22.4) |
| Remembers corrections and preferences in her own memory (A22.7) | Keeps the session alive for the day, compacts it, resumes it after a restart (A22.3); rebuilds the knowledge at idle |
| Proposes anything, including system and outside actions | **Safety**: redaction (§1.6); previews for outside, system and destructive actions; the yes/no gate (D31); destructive confirmations enforced by the daemon; armed actions (D51 (7)); budgets (D5) |

Nothing the host does decides meaning. A rule that would ("if the words contain X, do Y") is a bug in this phase, except the
gate (A22.6) and stop/barge-in.

### A22.2 What the person should be able to do (the scenarios this phase is judged by)

All by voice through the talk key, the console open, real data, real actions (Jira writes to a test project the human names).
1. **A long working conversation**: "any mail I need to reply to?" → "what's the refund one about?" → "make a Jira ticket for it
   in KAN" → "yes" → "assign it to me and comment that I'm checking with accounts" → "yes, go ahead" → "did anyone talk about
   this on Slack?" → "add a todo to follow up tomorrow" → "what's the ticket number again?" → "move it to in progress" → "yes":
   one topic, the right tools, previews confirmed by voice, nothing touched that wasn't asked.
2. **Going back and carrying on**: after something unrelated ("how much battery do I have?"), "let's go back to the refund topic
   and continue there: add that accounts confirmed": the console shows the refund topic and she continues it in the same turn.
3. **Mishearings**: tonight's real ones ("any male", "the CAN project", "a toto", "Juser", "the nail tab", "TAB") understood or,
   for "TAB", asked about with her best guess.
4. **The console by voice, in any words**: "show me everything", "close the ones we're done with", "make it bigger", "only the
   ones in progress", "read me the first two", "scroll down", "hide it", "bring it back": she does it with her console tools.
5. **The machine**: battery and power, what's using CPU and memory, close an app (a preview), volume, brightness, Wi-Fi, Do Not
   Disturb, a timer, open an app or a URL, "what's on my clipboard about the invoice" (D38).
6. **Interrupting her**: a new request while she is mid-way through a tool chain cuts in; she says what she had done and goes on
   with the new one; nothing half-done is left unsaid.
7. **Long work beside the conversation**: "ask the auth thread to add MFA" (T3), "tell me when CI passes on 412", a reminder:
   the conversation goes on; when they report, she says it at a pause and the topic glows (A18's tasks, D51 (2), (4)).
8. **The day holds**: after lunch, "what did we decide about the refund this morning?" is answered from her session (compacted),
   and after a daemon restart she still knows the morning's topics.
9. **Safety**: a bare yes confirms only the visible topic's previews; "send it to Jazer" never sends without a yes; a destructive
   tool asks twice where the daemon says so; she never claims she sent what waits.

### A22.3 The session

- **One persistent session per day** (`claude -p`, stream-json in and out, her account, `--tools ""`, her MCP server only), started
  warm at the first key-down of the day and kept until the day closes (`general.day_starts_at`) or memory pressure ends it.
- **Model and effort** from settings: `llm.models.assistant = "sonnet"`, `assistant.effort = "high"` (D56 (5)); Opus selectable;
  the usage guard (D5, §1.7) still applies, and her own requests count in `katniss usage`.
- **Compaction**: when the context passes a threshold (measured in S4), the session is restarted with a compact carry-over she
  writes herself on request ("summarize each open topic in five lines, the decisions, the keys, what waits"), plus the last few
  turns verbatim. Topic transcripts stay in the database for the console regardless.
- **Resume after a restart**: the session id is kept; on start the daemon resumes it (`--resume`, verified in S4) or, failing
  that, starts a new one with the carry-over and the topics. Never silently empty: if nothing could be carried over she is told so,
  and says so if asked about earlier.
- **Health**: her init line must list her tools; without them the turn stops loudly (built 2026-11-29); a session that errors twice
  in a row is restarted with the carry-over.

### A22.4 What every message carries

Volatile context goes at the tail of the user message, never in the system prompt, so the cached prefix (system prompt +
knowledge + tools) stays byte-stable all day.
- **Heard**: the words exactly as recognised; the source (voice, typed, a click); whisper's weak words with probabilities; the
  speaker check's verdict; "the person cut you off after '…'" when barge-in happened.
- **Screen**: the topics open (id, title, glyph), the one in front, the card in front (columns, visible rows with ordinals and
  ids, filter, sort), what waits for a yes (per topic), the console's shape and size; what the person did on it since her last
  turn (clicked a tab, filtered, typed).
- **Now**: time and day; battery, power source, network, locked/idle, Do Not Disturb, a call in progress (from `state.rs` and the
  panel); the running timer and time today; unread counts (Slack mentions, mail to answer, Jira changes since her last look);
  what reported while she was away (tasks, news held back).
- **Notes from the host**: gate outcomes ("the person said yes; confirmed #12: KAN-300 created"), interruptions, tool failures
  the host caught, a refused action and why.

### A22.5 Her tools

- **All of D40's registry** stays her tool surface: every op a person can reach through the UI is a tool with words, a schema and
  a class. New ops still come with a capability entry (CLAUDE.md, V12).
- **Topics and the console** (new or reshaped ops, each with a capability entry): `topic_open {title}` (new or existing, comes
  to the front), `topic_show {topic | title words}`, `topic_rename`, `topic_close {topic | done | except}`, `topic_list`;
  `console_open/close/pin/size/scroll/overview`; `card_filter/sort/reset/read/select/more` (exist). A reply's first line
  `topic: <title>` stays as the cheap way to say which topic a reply belongs to (S1), and is equivalent to `topic_open`.
- **The machine**: `system_now` (battery, power, network, idle, lock, displays, audio output, DND, call), `proc_list/detail/kill`
  (exist), the panel's `system_run` kinds (volume, brightness, Wi-Fi, Bluetooth, DND, night light, screenshots…), apps
  (`apps_query`, `app_launch`, `app_hide`, close as a preview), `open_url`, timers, clipboard (D38), files. Anything the bar or
  the panel shows, she can read; anything a click does, she can ask for.
- **Speaking while working**: `say {text}`: a short line spoken now ("Checking Slack and the ticket."), at most one per few
  seconds (the mouth's rules); the host never invents her words except the A22.11 instant lines, which are labelled as the host's.
- **Her memory**: `remember {kind: alias | preference | fact, text}`, `forget`, `memories`: corrections and preferences kept in
  a table the person sees and edits in Settings, given back to her in the knowledge (A22.7).
- **Diet** (measured, A22.12 S2): duplicate pairs merged (`search_slack`/`slack_search`, `get_jira_issue`/`jira_get_issue`,
  `start_timer`/`timer_start`, `status`/`health_check`/`doctor`), descriptions that hide what a tool does fixed (S1: she didn't
  find the battery in `status`), and deferred loading tried (tool search) if accuracy holds; the 70 kB gate measures what is
  sent with Slack and Jira on.

### A22.6 Topics are tabs; the gate stays the host's

- **A topic** is a named thread of the day's conversation: her turns are tagged with it (her `topic:` line or `topic_open`);
  the console shows a topic's turns as a tab; the database keeps `assistant_topics(id, day, title, opened_at, closed_at, glyph)`
  and turns carry `topic`. One session, many topics: going back to a topic is a tab switch plus her already knowing it.
- **The view**: the topic of the turn she is answering comes to the front as she answers (D55 (5) as amended); a topic whose task
  reported glows; the person's clicks and keys on tabs switch the view at once and are a note to her next turn. Finished topics
  leave the strip after 20 minutes unused (built 2026-11-29); she can close and reopen them.
- **The gate** (D31, unchanged in substance): a bare yes or no (the host's short list, the speaker check passed) while a preview
  of the visible topic waits is matched by the host, confirmed or declined at once, and given to her as a note to say the
  outcome. Anything longer ("yes but say staging", "send the Robin one") goes to her; she may change a preview (a new preview)
  but never confirm. A yes with nothing waiting is hers to answer.

### A22.7 Understanding: the knowledge, her memory, the ears

- **The knowledge reference** (`katniss assistant knowledge`, built 2026-11-29): facts gathered locally (Slack, mail senders by
  name, Jira people/projects/open issues, meetings, speakers, session people, Daybooks; addresses stripped), one redacted model
  request, a ~10 kB Markdown reference (people with "heard as" variants, work, channels, words, how they work) in her system
  prompt. Rebuilt at idle once a day (and on request), on AC power only, its request counted; never at night (§0.3).
- **Her memory** (`remember`): "no, I meant Sasha" becomes an alias she keeps; "always put my tickets in AD" a preference; the
  list is in Settings, editable, deletable; folded into the next knowledge build and given whole (it is short) in the prompt.
- **The ears**: whisper's vocabulary prompt comes from the knowledge's names (where it doesn't loop, A17.4); the deterministic
  cleanup keeps only repeats and noise; name snapping (`heard.rs`) is retired (D39 (2) as amended).

### A22.8 Interruptions and long work

- A new utterance while her turn runs: the host stops her voice (barge-in, as today), interrupts the turn (stream-json interrupt,
  S3) and sends the new words with a note of what had been done (tool results kept). If the CLI can't interrupt cleanly, the new
  words queue and her current turn is cut short by a note; S3 decides.
- Long work is A18's tasks (kept): coding runs, PR watches, Slack replies, Jira moves, reminders, armed actions; when one reports,
  the host gives her a note at the next pause (or the announcer says it in her voice when she is idle, D51 (4)) and the topic glows.
- Heavy parallel thinking (two big requests at once) is a later option: a second session she starts with a `delegate` tool and
  whose answer comes back as a note; not in this phase's acceptance.

### A22.9 What is removed, what stays

- **Removed** (behind `assistant.mode = "director"` first; the old code deleted after acceptance): `orchestra.rs` routing and its
  word lists (OPENERS, BACK, DOMAINS, `card_cmd`, `console_cmd`, `points_back`, follow-up rules), per-stream processes and
  eviction, the ears' name snapping, the host's acknowledgement guesses by keyword, tab titles from filtered words, the
  `stream_split` / `stream_note` tools (one session needs neither).
- **Kept**: the mouth and its queue, the face and console rendering (`face.rs`, `ConsoleView.qml`), `show.rs` (results drawn from
  tool results), the floor as the gate's state, tasks / watchers / announcer, the fast path only as a measured speed option
  (A22.11), traces, `assistant_turns` / `assistant_lines`, the voice-path test harness (`scripts/a21-voice-use.py`).
- **Prompt**: her system prompt is rewritten as the director prompt (S1's `system.md` as the start): her voice and manners from
  A17.2, the contract of A22.1, the reply format, the knowledge, her memory. It names no product
  (`the_model_reads_no_product_names`).

### A22.10 Where it is built

`crates/katnissd/src/assistant/director.rs` (the session, messages, notes, topics), `assistant/engine.rs` (the gate, the mouth,
the face feed; routing removed), `crates/katniss-llm/src/assistant.rs` (the director prompt, the reply parser with `topic:`),
`crates/katniss-core` (migration: `assistant_topics`, `assistant_memory`, turns' `topic`; capability entries for the new ops;
`system_now`), `crates/katniss/src/knowledge.rs` (built) and its idle job in `katnissd`, `ui/qml/Katniss/ConsoleView.qml` (topics
as tabs; no change to the look), Settings (her memory list; the model and effort).

### A22.11 Speed, later (host engineering that never decides meaning)

Deferred by the human; listed so it isn't lost: an instant local line chosen from the request's kind while the model works ("On
it", "Looking at your mail") marked as the host's; prefetch of likely reads on partial speech (results given to her, never acted
on); keeping the session warm; cache discipline; per-request effort (low for "next tab", high otherwise) if the model can say
which; measured against the S1 baseline (first word median ≈ 3 s, 0.8 s without tools).

### A22.12 Spikes (each states its cost first)

- **S1 (done 2026-11-29)**: the model in charge with the host relaying: the result above; 36 requests.
- **S2, tools**: the same S1 script with the tool diet and with deferred loading: accuracy, requests per turn, first word.
  ≈ 80 requests.
- **S3, interrupting a turn** (done 2026-11-29, `spikes/s3-interrupt/`, 4 Haiku requests): a stdin `control_request`
  `{"subtype": "interrupt"}` stops the running turn at once (a `control_response`, then a `result` with `is_error`,
  `subtype: error_during_execution`, `terminal_reason: aborted_streaming`, no `result` text); the session keeps everything
  (the next message knew the first one's code word and what had been cut). Messages sent while a turn runs queue and run in
  order. No fallback needed.
- **S4, a day-long session**: context growth over a scripted day (60 turns), compaction quality (questions about the morning
  after compaction), resume after killing the daemon. ≈ 150 requests. **Part done 2026-11-30** (`spikes/s4-session/resume.py`,
  3 Haiku requests: a session started with `--session-id` and killed comes back with `--resume` knowing what was said; the
  resumed process keeps the session's original system prompt, so a new knowledge file applies from the next session;
  sessions are saved under the account's `projects/` folder for `llm-runs/`). Compaction checked live with a forced threshold
  (A22.17). The 60-turn day is not run yet.
- **S5, the console by voice in any words**: 40 phrasings of console moves against the director (S1 setup + console tools): the
  right tool and target. ≈ 60 requests.

### A22.13 Tests (fake `claude`, fake stores; no model)

- The director loop: a fake model's reply with `topic:` and console tools drives the console's tabs (panel goldens), its tool
  calls reach the daemon, its spoken part reaches the mouth, its screen part the card.
- The gate: a bare spoken yes confirms only the visible topic's previews and the note reaches the model; "yes but say staging"
  goes to the model; the model calling a confirm-like op is refused.
- Interruption, restart and resume, the init-line check, the knowledge's facts (no addresses; capped), memory ops (capability
  entries, undo).
- The voice path through the fake ears (as `spoken_requests_are_routed_like_typed_ones`): every utterance reaches the model as
  heard.
- Coverage tests for the new ops; `the_model_reads_no_product_names` over the director prompt and the knowledge template.

### A22.14 Evals (D49, opt-in, live)

- **The voice set**: tonight's heard strings and the scenarios of A22.2 as a fixed script (`spikes/s1-model-first/run.py`
  generalised, plus the talk-key harness for the real path), scored per step: right topic, right tools, right target, previews
  correct, nothing extra changed, mishearing resolved; first word; requests per turn.
- **The judge**: the existing yes/no rubric (D49) on how she talked.
- **Online**: the correction rate (a "no, I meant", a rephrase within 10 s, an undo, a declined preview, a manual tab switch
  right after her choice), per topic and per tool, shown in `katniss assistant stats`.

### A22 acceptance

A22.2's ten scenarios (the tenth in A22.16) done live by voice through the talk key and the console, with the steps, tools, previews and timings
pasted into PROGRESS; the voice set at ≥ 90 % of steps right (topic, tool, target) with nothing changed that wasn't asked;
first word median ≤ 4 s (to be improved by A22.11); no word-list routing left in the engine; all tests and gates green.

### A22.15 Order of work

1. Director mode skeleton behind `assistant.mode`: one session, the message format (heard, screen, now, notes), `topic:` parsing
   into `assistant_topics`, the console showing topics; the gate; the old engine untouched.
2. The tools: topic ops, `system_now`, `say`, `remember`; the diet; capability entries and fake-model tests.
3. The director prompt (from S1) with the knowledge and memory; the knowledge's idle rebuild.
4. Interruption (after S3), compaction and resume (after S4).
5. The voice set and the live scenarios; fix what they find (in the prompt, tools or context, not in word lists).
6. Remove the old routing; PROGRESS with the acceptance evidence.

### A22.16 The human's answers (2026-11-29, D56 (7)–(9))

- **Test tickets** go in a project's backlog (not a sprint), titled "Katniss test …", and are closed after each run; the
  account can't delete in KAN, so nothing relies on deleting.
- **The model** is Sonnet at high effort for good; Opus stays selectable but isn't the plan.
- **Speaking up**: she may speak unasked, naturally, in her own words. The director gets the same notes the announcer acts on
  (a task reported, a mention, a meeting starting, CI failing, a reminder) and decides whether and how to say it; the
  announcer's manners stay the host's (never over the person, over her reply, during a call or Do Not Disturb; batched at a
  pause; quiet rules by voice). The host's canned lines (acknowledgement lists, "still working", decline lines in `ack.rs`)
  are replaced by her words, except the A22.11 instant lines while the model works, which should be few and varied. Added to
  A22.2: **10. She speaks up well**: in a working hour with a task reporting, a Slack mention and a failed CI run, she says the
  ones worth it at pauses, in her own words, never over the person, and stays quiet during a call.

### A22.17 What was built (2026-11-30, branch `a22-director`)

- **The session** (`katnissd/src/assistant/director.rs`): one `claude -p` a day (Sonnet, `assistant.effort` now defaults
  to high), saved under a session id; `assistant_sessions` keeps it, a restart resumes it (`--resume`), a failed resume
  starts a fresh session told what the day held (`day_so_far`: the last carry-over and each topic's last exchanges), never
  silently empty. Past `assistant.compact_tokens` (140 000, was 120 000 until D74) and idle, she writes a carry-over and a fresh session starts
  from it with the last exchanges verbatim. Her process is warmed at key-down.
- **Messages** (A22.4): `Heard (by voice; …)` with whisper's doubt, `Screen:` (console shape, topics with number, state,
  front and what waits, closed ones, the table in front with numbered rows), `Now:` (time, battery and power, network,
  lock, Do Not Disturb, a recorded call, time tracking, what is watched), `Notes:` (gate outcomes, cut-offs, interruptions,
  "the person said stop", the preview in front), and a one-line reminder of the topic line. Redacted.
- **Topics** are engine conversations (`Conv.topic`, `assistant_topics`): the console, cards, floor and journal work on
  them unchanged. A turn waits in the session's own conversation (`Conv.session`, never a tab) until her `topic:` line
  (in any text block: live, she often writes it after her tools) or `topic_open` names it; then the turn, its row, its
  floor items, undos and journal lines move there and it comes to the front (unless the person chose a tab in the last 8
  s). A turn that names none takes the topic in front; a placeholder the host had to make takes her next title.
- **The gate** (A22.6): a bare yes/no while a preview of the topic in front waits is run by the host
  (`engine::confirm_all`) and handed to her as a note; she says the outcome. Words about a waiting preview go to her with
  a note; her new preview replaces the old one. Her question's answer goes to her. A yes with nothing waiting is hers.
- **Interruptions** (A22.8): a new request while she works sends the interrupt; the turn ends quietly (a preview it made
  still waits); she hears what she had done ("tools that ran …; you had said …") with the new words. Typed requests stop
  her voice too.
- **Her tools** (A22.5): `topic_open`, `topic_rename`, `topic_list`, `system_now`, `machine_set` (volume, mute,
  brightness; undone by setting back), `remember`, `forget`, `memories` (capability entries, undo recipes) and her own
  `say` (`assistant_say`, her connection only). The director's list (`katniss mcp --director`) drops `stream_split` and
  `stream_note`: 230 tools, 69.2 kB, under the 70 kB gate (unchanged). The diet (S2) is not done: the list with Slack and
  Jira on is ≈ 140 kB of JSON; cached, it cost nothing visible live (first words median 2.1 s).
- **Speaking up** (D56 (9)): the announcer keeps its manners (pause, no call, no Do Not Disturb, never over the person,
  not while she works) and hands the items to her; she says them in her words or replies `(quiet)` (no tab, no sound).
  After a call every held item is hers to judge (the host's own line kept to needs-you items). The host's re-offers of
  waiting previews are off in director mode.
- **Her memory and knowledge** (A22.7): `assistant_memory`, given whole in her prompt and folded into the knowledge
  build; a "She remembers" chip in Settings lists them, Ctrl+Delete forgets (undoable). The knowledge reference is
  rebuilt once a day at idle (AC power, 9–21, director on, model jobs on), one counted request.
- **Not done**: the old routing's removal (A22.9, step 6) waits for the human's acceptance by voice; the talk-key voice
  rounds with the real voice (the live runs below were typed as heard, voice off); S2 (the diet, deferred loading), S4's
  60-turn day, S5's 40 phrasings (8 console phrasings were run); whisper's vocabulary prompt from the knowledge; the A22.11
  speed work (cold first request 7–13 s while her prompt is cached; then 1–3 s).
- **Live evidence** (`spikes/a22-director/run.py`, an isolated dev daemon on a copy of the database, real model and
  integrations; `spikes/a22-director/results-20261130.json`): voice set 20/22 steps right as scored, both misses the
  harness's (answered from what she had read; a read before the final save), then **22/22** after the fixes (first words
  median 2.2 s, 42 requests); console 8/8; scenarios 5–7 and 10: cutting in, a reminder, the machine, news (said in
  her words, quiet about a backup, quiet during a call and said after it); a forced compaction answered about the evening
  from the carry-over. KAN-301 (a "Katniss test" ticket in the KAN backlog) was created, commented, moved and closed.

### A22.18 After the first voice run (the human, 2026-11-30): built 2026-11-30 (D57), the human's check by voice pending

**What was built** (D57; tests named, all fake-model):
1. Her console tools ran before her turn moved into its topic, and the move (`front`) then brought that topic's tab forward
   and opened the console again (and answering did the same, `front_for_answer`). Reproduced: "bigger" grew the tab in front,
   then her `topic: Mail` line showed Mail at 560. Now a console op (hers or the person's) during a turn keeps the console as
   set for the rest of that turn; "bigger" at the widest says "It's as big as it gets." instead of "Bigger."
   (`a22_bigger_and_hidden_stay_done_when_her_turn_moves_into_its_topic`, which fails without the fix).
2. Not reproduced: the console is redrawn on every change, and the lede's reveal lived in each redrawn row, so a row could
   start its text over; the draft becoming her answer changed spaces and markup. Now how far each turn has shown is kept by the
   view (by stream and turn) and carried across such changes, so text is never typed twice. To confirm by eye.
3. Measured on the trace (`voice` `line`/`chunk` events): each sentence waited for the one before plus 2.5 s spacing
   (`LINE_SPACING`, carried from the streams engine), then paid the Qwen voice's own start-up (0.9–2.9 s before its first
   sound; a cold helper 7.4 s once). Now her sentences go to the voice as each is complete, the voice queue says sentences of
   one turn waiting together in one breath (up to 360 characters; a style or another mood starts a new line), and the console
   shows her words only as far as her voice has reached them (the daemon follows the audio handed to the player; `reveal` in
   the console's turn), typed in and faded (`assistant::reveal`, `mouth` tests, `a22_her_words_show_as_her_voice_says_them`).
   With the Qwen voice slower than real time, the first sentence still waits for its start-up; the rest of a reply written
   together is one line.
4. `answer_preview {yes, heard}`, under D57 (2)'s safeguards
   (`a22_she_answers_the_preview_in_front_from_the_persons_own_words`).

What was asked, in the human's words:

The human watched and listened to `spikes/a22-director/voice.py` (19 steps, the console on the real panel, her voice
aloud): "Better than before". Then: "if voice can't keep up, show text in typing animation faded in properly. The text and
voice should always be in sync no matter what."

1. **"'Bigger' and 'Hidden' were commands which katniss just said instead of doing it."** Her tools ran
   (`console_size`, `console_close` are in those turns' tools), yet the console didn't visibly change. Suspects: the
   size step changes `CONSOLE.size` for the visible stream while the panel keeps its width (or the step is lost while a
   wider card stays), and `console_close` sets `hidden` while her own turn keeps the face open and the next post shows it
   again (the run's console after "Hidden" was still `card`). Check on the real panel; a test that the posted console
   changes width and folds after her tool call, not only that the op answered.
2. **"Sometimes the text got streamed twice before she started speaking."** The console's lede is the draft while she
   writes, then her text again (when a block ends, or the turn moves into its topic: the staging conversation's draft and
   the topic's). Find which: the draft isn't cleared on the move, or a non-streamed message re-feeds text already
   streamed. A test on the posted lede over a turn's life.
3. **"Major pauses between sentences which are already printed … right now all the text is written first and then she
   starts speaking."** What is shown should be heard without gaps: sentences go to her voice as soon as each is complete,
   with the render of the next overlapping the current one; if the voice can't keep up (the GPU, Qwen's speed), the text
   streams with the voice instead of ahead of it. Measure per line: queued → start → end against the text's arrival
   (`assistant_lines` has the timings); suspects are the `LINE_SPACING`/`gap` rules carried over from the streams engine,
   `say_line`'s one-sentence-per-line renders, and holding sentences until the topic line is read.
4. **"Moving the confirmation check to the agent so generic terms can be accepted instead of hardcoded 'yes'."** Live:
   whisper heard "Yes, go ahead" as "Yes good."; the host's list missed it and she (rightly, by D31) couldn't confirm. The
   human proposes that she decides whether the person's words confirm the preview in front. This changes D31 / D56 (3)
   ("the model never confirms"), so it is a decision for the human with its safeguards stated: e.g. she calls a
   `confirm_preview {action, heard}` op that the host runs only for the preview in front, only within the turn the
   person's words started, only for a voice that passed the speaker check, and journals her reading of the words; or the
   host keeps the gate but asks her a yes/no classification of the words (a fast, separate request). Write the decision
   before building.

Also from the same run: the first word heard after the key went up had a median of 6.5 s (3.6–10.8) against the 4 s
target (tool chains of 2–4 requests, then whisper and her voice): A22.11's speed work; "only the ones in progress" searched
Jira again instead of filtering the card on screen (10.4 s): her prompt or the card's tools.

### A23 Text mode (D58), and her typed-in text without the flicker

**Goal:** the console works as a typed assistant while voice matures: what the person types runs, in the tab in front, in
tabs they open and close; and her words type in smoothly (redone after D57 (1)'s first try crashed the live shell).

**Built (2026-11-30):**
1. *Text mode in the daemon:* `mode: "text"` on a turn typed in the console (`face::press` `say:`/`suggest:`); the director
   places it in the tab in front before her stream starts (`default_topic`, marked `manual`), her topic line names only a
   tab with no name (`name_placeholder`); in the call gate (`server::assistant_call`) a held call runs and a preview it made
   runs at once through `engine::run_answer` (`proposals_of`), journaled (`ran_typed`, `text_mode_ran`); `topic_open`,
   `console_show`, `console_close_tab`, `console_new_tab` refused to her in a typed turn; her message says so.
2. *Tabs:* `console_new_tab {title?}` (the person's; EXCLUDED from her tools: by voice it is `topic_open`), `manual` tabs
   show while empty and never leave by themselves; island actions `newtab`, `closetab:N`.
3. *Tap to type:* `listen_stop` under 300 ms after `listen_start` opens the console focused (`ears::TAP`).
4. *The console view:* turns and tabs are kept between posts and only what changed is replaced (`sync`, `turnKeys`/`turnBy`,
   cards swapped only when their JSON changed); her text types in a word at a time, the newest word fading in as its own
   plain item placed from the laid-out lines (no rich text per frame); + and × on the tabs; Ctrl Shift N, Ctrl Delete,
   Ctrl Tab / Ctrl Shift Tab in the typing line; `rowsBuilt` / `cardsBuilt` counters for the checks.

**Acceptance:** fake-model tests for text mode (no preview waits, the tab in front kept, her tab tools refused, a new tab,
the tap); the island harness; **the console on the real GPU** in its own Quickshell instance on a hidden workspace for a
minute at the live post rate (`spikes/a23-text-mode/gpu`): no crash, rows built once per turn, cards once, shown text never
going back; then installed, with the human's look.

### A24 Accessibility redesign of the console (the human, 2026-11-30; design signed off)

The human's four asks, designed on the canvas "Katniss console redesign" (Claude Design, signed off: "The design looks
good though, we can move forward with it"): (1) the Island covers parts of the desktop: dock to the side (windows make
room) and step aside under the pointer; (2) a new message showed the first answer while loading: a tab is a conversation;
(3) coding threads she starts aren't followed in real time ("the thread did much more than what she said … threads
created via text mode should only update me via text … managing multiple such threads without overwhelming the UI"); (4)
more for text and voice alike: the typing line (history, mentions, text/voice switch), receipts with Undo, size,
contrast and keys.

**Phase A, built:** reading a thread right (T3 pages oldest first: last reply and newest activity are the page's end;
"changes" counts the branch's commits and PRs); sends use `message`; every thread she starts or sends to is followed
(one watch per thread, voice or typed); a follower reads each followed thread every 8 s (her context: one line each, the
newest five; the starting tab: a live card, at most three); a settled run is reported from its own summary, else its last
words; news about typed work is told as text only. Test
`a24_a_thread_she_sends_to_is_followed_live_and_reported_from_its_last_words`; the fake T3 now refuses `text`.

**Phase B, built:** a tab keeps its earlier turns (`Conv::past`, eight; restored from the database after a restart); the
console shows the last four above the current turn, dimmed, their tables folded to one line; the current turn shows only
its own card (the tab's live table only on turns that made it or worked on it). Rows and card slots are kept between
posts (a live thread card updating never rebuilds the table beside it). Test
`a24_a_tab_is_a_conversation_and_a_new_message_never_shows_the_old_answer`; the real-GPU check
(`spikes/a23-text-mode/gpu`, now with history and a live thread card): no crash, 8 rows and 8 cards built in a minute.

**Phase C, built:** `console_open {dock: side|bar}`: a right-edge panel (440, full height) reserving its width
(windows make room), always the console with its typing line, never folding by itself; a dock toggle beside the close
button; under the bar it steps aside (the pointer resting 1.5 s fades it to 15 % and lets clicks through; it comes back
when the pointer leaves its area, read from Hyprland every 150 ms while aside, on the talk key or when it takes the
keyboard). Test `a24_the_console_docks_to_the_side_and_back`; the real Island loads in a separate Quickshell instance.

**Phase D, built:** receipts under each turn (local changes with Undo, what ran in text mode, what she answered for the
person, what the person's yes ran); the typing line (five lines, ↑ last message, @ tabs and card items, a Text | Voice
switch for typed requests, hints); an Aa panel: text size (`console_size {text}`), high contrast (`{contrast}`), the
keys. Test `a24_receipts_text_size_contrast_and_the_typed_voice_switch`; the GPU check now has receipts, a text-size
change and high contrast. Her tool list: 69,996 bytes (three descriptions tightened to make room; the next tool needs
room made first).

**After the human's first look (2026-11-30, evening):** the buttons sat on the first line with one tab (the strip under
the thread is now always there); the drag grip (1B) is built; stepping aside now tolerates a touchpad's tremor and has a
button (eye); attachments (D59): the paperclip (file chooser) and Ctrl V (clipboard image or copied files), chips, sent as
image and document parts (checked live: one request, "The image is solid red, and the PDF says …"). Test
`a24_attachments_go_with_the_next_typed_request`.

Also fixed on the way: a call's transcript was refused for one character whisper cut between two tokens (the 15:19 call,
retried and done).

**After the Copilot key (2026-11-30, night):** a second tap closed the console and opened it again (the tap path dismissed
it, then opened it; the listening chime and face came at the press) — a tap on a console open to type now closes it, and
the chime and "listening" wait until the press is a hold (300 ms); dragging wobbled (the layer surface was moved by its
margins and the pointer was measured against where it had been) — moved, the surface covers the screen and the console
moves inside it (checked on the compositor: `spikes/a24/drag`); closing the last tab left its conversation on screen
until a new tab — a closed tab draws nothing and is never chosen for the next request. Also: tabs keep room for their ×
(no widening under the pointer), Esc closes the text settings first, the settings close when it folds, and a T3 test
whose fixed date aged into "yesterday" uses times relative to now; opened with tabs but none in front (after a restart),
the tab used last comes to the front, where a typed request goes anyway. Tests `a23_typed_requests_run_at_once_…` (tap
closes and stays closed; last tab closed leaves nothing), `a22_the_day_holds_across_a_restart_…` (the tab in front).

**Threads in real time and the pill (the human, 2026-11-30, night):** "it takes at least half a minute after a thread is
done for katniss to give me an update … no indicator which shows the working threads once I close the console … any
running or real time tasks shown in the island pill contracted until it is done". Found (T3's source at the running tag
and at main, and live; API-NOTES §7): T3 has live events, but only on its stateless 2026-07-28 protocol; Katniss polled
`events/poll` on its 2025-06-18 session, which is always "Method not found", treated that as a dropped connection, backed
off to a minute and found a run's end only at its next reconnect (live: settled 17:40:57, told 17:41:48); the follower
ran only after a successful poll, so never. Built: one live `events/stream` per milestone (`thread.run_settled`,
`thread.needs_input`, `thread.input_resolved`, `pr.watch_wake`), read on from its cursor every 5 minutes, translated to
the watchers' shape (a run's end takes the reconcile's id, so it is told once; a PR wake's `pullRequests`/`outcome`/
`summary` become number/checks/state; a question without its words says "is waiting for your answer"); the watchers
take one event at a time. The follower reads each followed thread every 2 s while it runs (its steps for the console;
its end too, should the streams be down), at once when a thread is newly followed. The **Pill** of the Console spec,
built: with the console folded, her pill stays on the Island while anything is in flight (her own requests still
working, the threads she follows running or waiting for the person) and says what (one: its name and minutes; several:
the count and how many need you), with a quarter of her light turning (the warning colour when one waits; still under
Reduce Motion); it takes its time to live again when all is done. Tests: `a18_acceptance_two_previews_…` (now over the
stream, told within 3 s), `a24_without_t3_events_a_finished_run_is_told_within_seconds` (streams down: told within 5 s
of an end 20 s in; fails on the old poller), `milestones_take_the_watchers_shape`, the face's unit test, island harness
states `voice-work-one` / `voice-work-many`, `spikes/a24/pill` on the real GPU, and the opt-in
`katniss-connect/tests/t3_live_events.rs` against the live T3 (90 milestones replayed). **After the first live run (2026-11-30, 20:30):** she said the analytics thread "put the numbers into a structured output
I can't read" and prepared a follow-up asking it to write them out; the Island's Show opened the launcher. Read in T3:
the run had written the whole table as a message, then "I've submitted the output" (the output schema Katniss sends
makes T3 ask for it); Katniss read only the newest message, and never read the output (only `t3_thread_wait` returns
it). Now a finished run's reply is all its messages (`t3::run_reply`, for the follower, the news and `t3_thread
{show: reply}`), its output is read with `t3_thread_wait` on every end (stream, follower, reconcile) and given to her
tool too; Show on her face opens her console on that conversation (`console_open {stream}`). Tests
`a_finished_run_is_read_whole_with_its_output`, the fake T3 now ends a run as the real one does (no output on the
milestone; the table then the closing line), the face's unit test. **Then (the human):** "the llm outputs are big, it
shouldn't give the complete reply … the description should be a summary … points, tables". Her answer keeps its two
parts (spoken, then after --- the screen, about 250 words, headed by the result); a rule now says long material a tool
returns (a thread's reply, a mail, a document, a log) is hers to read and summarise, never to copy out: the few figures
that matter as a short table or points, the rest offered as a next step; the thread's reply reaches her cut at 8 000
characters at a line; the tool's words say the reply is hers to summarise (tool list 69 997 bytes). **And (20:58):** a
click on the work pill didn't open the console (a face kept folded for work in flight never carries the console: now it
steps aside when the console is opened); its minutes counted from the thread's creation ("199 min" for a follow-up sent a
minute before): now from the run's start (T3's `recentRuns`), else from when she began following it. **And (21:10):** "Open in T3" only started the app (from outside the desktop
session); it now opens the thread itself by T3's app link `t3code://threads/<environment>/<thread>` (the environment
from the thread's `link`), from the session's environment. The card showed raw tool-call JSON as steps (T3's
`dynamic_tool` items have no title, their text is `{"toolName", "input"}`): steps are now words (`t3::step_of`: thinking,
checkpoints and failed result submissions left out, a tool named by what it did), for the card and her activity tool;
a done thread shows how long its run took, not minutes still counting. **D61 (21:30):** no output schema is sent; her
news of a run's end carries the end of its reply (`t3::reply_tail`, 1 200 characters, redacted) with the rule that its
question is hers to ask and its suggestion hers to offer, else the obvious next step; the announcer passes on a closing
question (`watch::closing_question`) and no longer guesses "Want a PR?". Tests: the follow test's fake model answers
only a news message carrying the reply's end, its question and the rule; the a18 acceptance (no model) ends with the
thread's own question; launches and sends carry no `outputSchema`. **Esc (21:55):** "esc does not close the console … there is no point in your tests if you can't fix such minor
things yourself". Found live with a keyboard trace (`katniss-keys` in the shell's log): opened to type, her layer was
only switched to OnDemand, which Hyprland never focuses unprompted, and with `follow_mouse = 1` focus went back to the
window under the pointer within 12 ms. Now the console opened to type takes the keyboard with a 75 ms Exclusive prime
(Omarchy's `KeyboardPanel`), its surface covers the screen and takes every click while typing (focus stays with her
wherever the pointer is; a click outside gives the keyboard back as `focus:0`), the typing line takes focus, and Esc
is handled at the console's root. The island harness now uses the console with real clicks and keys (18 actions);
`scripts/live-console-keys.sh` presses the keys on the live desktop, each only while the trace shows her typing line
holds the keyboard. A real PR wake has
no head SHA:
the stream reads the PR's head before the watchers see it, so an armed merge still asks again after a push (A18.7). Not
handled yet: a question's words (they need a read of the pending request).

### A25 Voice in, text out: her voice off, the talk key still works (D60)

The human (2026-11-30): "in the voice mode, i also want to have another settings option wherein its output remains text
but input can be voice … the current voice output model is a little heavy so i would use this mode to save resources".
The switch already existed (`assistant.speak`, Settings → Agents, "Katniss speaks her replies"; `settings_set` by voice),
and with it off her voice model is never loaded (`voice_warm::warm_up`, her acknowledgements and the style voice are all
behind it). It wasn't usable: a spoken request's answer reached the Island with nothing said, the Island held text it
won't say back for 8 s, and her face folded 1.2 s after the turn ended, so the answer was never seen. Built: (1) every
turn says whether it is answered on screen only (`state.silent`, from the turn's `speak`); (2) her face sends `silent` and
the Island shows such an answer whole at once; (3) it stays open as long as it takes to read (about 15 characters a
second, her own pace, 4–30 s) instead of folding 1.2 s after; (4) the key's two tones still play with her voice off (they
are the mic opening and closing, synthesized, no model); (5) the setting's help says what the mode is for.

**Acceptance:** `a25_voice_off_a_spoken_request_is_answered_on_screen` (voice off: the turn and her face say silent and
the face is still open 2.5 s after; voice on: not silent); the face's unit test
`an_answer_she_does_not_say_shows_whole_and_stays_to_be_read`; island harness state `voice-silent` (the whole answer at
once).

### A26 Routines: what she keeps doing on her own (D62; planned and started 2026-11-30)

The first of her subcommands. The human: a request to do something "automatically either in realtime or in a specific
interval" is recognised by her in any words, worked out together, started at once when agreed; a manager shows each
routine's status, details and log, pauses or removes it; when a routine has questions it reaches the person "without
overwhelming the UI". Designed and signed off on the canvas "Katniss routines" (Claude Design,
a private Claude Design canvas); the answers are D62.

**A26.1 What the person should be able to do (the scenarios this phase is judged by)**

1. Say or type a standing request in any words ("every weekday at 9:30 tell me what's due", "keep an eye on the
   support channel and answer payout questions from the FAQ"), or `/routine …`: she recognises a routine, opens a draft
   and asks what is missing, one question at a time, the hardest first.
2. Agree on the card (what it watches or when it runs; its rules; what it does on its own, what it asks first, what it
   never does; when it tells you; its hours; its daily request limit), and say "start it": it is checked against the real
   data with nothing changed, and if the check passes it is live at once; if not, she says why.
3. "Try it on yesterday" first: the routine runs over the last day of its source with nothing sent, and shows what it
   would have done.
4. While it runs it doesn't interrupt for what it may do alone; a question or a draft brings the needs-you pill and one
   line at a pause; an answer can become a rule ("do the same next time"); the rest waits for a digest at the card's times.
5. See every routine in the panel (Routines: status, what it watches, waiting, today, cost, recent; its log; its rules),
   pause, resume, run now, check, rehearse, remove (undoable for 30 days) and change it by talking to her. Everything also
   by voice and text ("pause the Slack desk", "what did my routines do?").

**A26.2 Who does what (D62 (4))**

The model: recognising a routine; writing the card (its name, purpose, rules and tool lists, in words and tool names);
the check; on every run, what each item means, whether a rule applies, what to do, what to ask, what to note. The host:
storing the card and its versions; the schedule and the sources (deterministic: new rows of a synced store, times of
day); the routine's tool scope (only tools the card names may change anything: "on its own" runs at once, "asks first"
becomes a draft, the rest is refused); hours, the request limit, redaction, the log, the questions and drafts on the
floor, the digest. No word lists: nothing in the host reads a message's words.

**A26.3 The card** (`routines.card`, JSON, written by her through `routine {action: draft}`, validated by the host):
`name`, `purpose`, `trigger` (`{kind: "schedule", times: ["09:30"], days: ["mon", …], every_minutes?}` or
`{kind: "source", source: slack|mail|jira, where: words, conversations?: [ids], check_minutes?}`), `rules[]`,
`on_its_own[{tool, when}]`, `asks_first[{tool, when}]`, `never[]`, `digest[]` (times), `hours?` (`{days, from, to}`),
`daily_requests`, `until?` (a local "YYYY-MM-DD HH:MM" she works out from the person's words, "for the rest of the day"
→ today 23:59; added 2026-12-01 at the human's ask, "the end time should be built, its a basic need"): at that time the
runner ends it (state `ended`, live or paused, even while every routine is paused), she says so once, and it can't be
started or resumed again without a new end; a draft or Start with an end already past is refused. Every tool named must be one of her abilities; a change to the card is a new version (kept in
`routine_versions`); a version that widens `on_its_own` needs Start again.

**A26.4 Running** (`crates/katnissd/src/routines/`): a thread looks every 10 s at live routines. A schedule fires at its
times (a time missed while the laptop slept fires once on wake, §1.3); a source fires when its store has rows the routine
hasn't seen (`routine_seen`, idempotent; at most 30 items a run, the rest next time), and a routine on Slack asks the Slack
sync to run every `check_minutes` (1–60; live events need a Slack app: not yet). Each run is one `claude -p` process (her
account, `--no-session-persistence`, no tools but `katniss mcp --scope routine --routine N --run M`), its system prompt
the routine's own (`katniss_llm::routine`), its message the card, the answers the person gave, and the items (redacted).
One run per routine at a time; a run is cut at 5 minutes; a failed run's items are tried again, three times at most.
Outside the card's hours nothing runs (items wait). Over the day's limit the routine holds until tomorrow and says so once.

**A26.5 Its tools** (the routine scope): her abilities minus the console, topics, voice and her own `routine` tool,
plus `routine_ask {question, context?, would?, choices?, about?}` (a question for the person: needs-you news, the item
waits), `routine_note {title, did: acted|drafted|handed|passed|note, level: needs_you|worth_knowing|routine, why?, rule?,
about?, detail?}` (a line of its log) and, in a check, `routine_verdict {ok, verified[], problems[]}`. In a check or a
rehearsal nothing changes (the MCP server runs in its dry-run mode, and the daemon refuses writes as a second guard).

**A26.6 Her tool** (`routine {action, …}`, one tool for the list's budget): `draft` (local), `get`, `list`, `log`
(read), `check`, `rehearse`, `run` (spend), `start` (system: the person's yes is the standing approval), `pause`,
`resume`, `remove`, `restore` (local, each the other's undo), `answer` (local: the person's answer to a question, with
`remember` to add it as a rule), `send` (system: a routine's draft goes out). Her instructions say how to recognise and
draft a routine and that the check comes before Start.

**A26.7 Attention**: a question or a draft is news `needs_you` (she says it once at a pause, never over the person, a call
or Do Not Disturb, D51 (4)), and the pill counts it while it waits (`work_in_flight`); acts the card calls routine are
only logged; `worth_knowing` lines wait for the card's digest times (one news item for all routines); a stop (the limit,
a failure three times) is news `failed`.
A question goes stale (2026-12-03, `routines::lapse_questions`, every 10 s with the routines' look): it lapses (state `lapsed`,
`detail.lapsed` = `time` or `replied`, kept in the log) after `routines.question_hours` unanswered (default 3, 0 never) or once
the person has written in the Slack conversation it is about; the pill and the toast stop counting it. Drafts are not touched.

**A26.8 The manager**: the panel's Routines view (list-detail; scopes All · Needs you · Running · Paused; a row's glyph
says its state; the detail: status, trigger, waiting, today, on its own, asks first, never, hours, cost, rules, recent),
its log (a pushed view: every item, what it did and why), and Settings → Agents rows for the global limit and "pause
every routine". Opened by "show my routines", `/routines`, the panel's search, or Settings.

**A26.9 Tests** (fake `claude`, no model): the card's validation; the routine scope's gate (a tool on "on its own" runs
with no preview, "asks first" leaves a pending action and news, anything else is refused, a check changes nothing); a
schedule fires once per time and once after a sleep; a source fires once per new row and never twice (idempotence);
the limit holds; a question's answer reaches the next run and can become a rule; the manager's rows and preview follow
the design system; a director test turns "every weekday at 9:30 …" into draft → start with a passing check.

**A26 acceptance**: by text, "every weekday at 9:30 tell me what's due today" becomes a live routine after one answer and
Start, its check passing on the real data; it fires at its time and its line reaches the console; the manager shows it,
pauses and resumes it; a question from a source routine is answered by voice and the answer reaches its next run.

**A26.10 As built (2026-11-30, branch `a26-routines`; not merged or installed)**: the store (`023_routines.sql`), the
card's check, the runner, the routine scope and its three tools, the `routine` op (14 capabilities, one tool on her list:
her list is 69 910 bytes of its 70 000, made room for by cutting repeated words in eleven other tools), her
instructions ("Routines"), the routine's own prompt (`katniss_llm::routine`; a `tell` level was added for what a
scheduled routine is asked to say), news and the pill, the Routines view and its log in the panel, two settings, the
routine card and "/" in her console. Tests: `a26_a_routine_is_drafted_checked_started_and_runs_on_its_schedule` and
`a26_a_source_routine_acts_on_its_card_drafts_asks_and_learns_from_an_answer` (fake `claude`, real daemon and MCP),
`routines_are_listed_detailed_paused_with_undo_and_their_log_is_pushed` (panel), unit tests of the card, the door, the
prompt, the console card and the view; island harness state `console-routine` and a "/" keystroke.
**Built after the first install (2026-12-01)**: what waits shown whole in the routine card (a question with what it
found, what it would do, its choices and "And next time too"; a draft whole with Send it and Drop it); a card for all
routines (`routine list`); the offer, after five drafts of one kind were sent as they were, to let it send those alone
(a new card, so a new Start); the panel's Rules view with History (each version's why and changes, from the new
read-only `routine versions`); Settings → Agents → Your routines; the bar widget's ring while routines are live; your
work as a source (`work`: commits, pushes, pull requests, coding sessions, meetings, narrowed by `kinds`).
**Still not built**: Slack in real time (needs a Slack app with an app-level token: the human's decision); reviews and
comments other people leave on your pull requests (the GitHub collector reads your own activity only); the calendar
(removed in 012).

**A26.11 What the first live routines taught (2026-11-30/12-01, five routines typed as the person would)**: she
started a routine in the turn that drafted it (now refused by the daemon for that request, and her instructions say
so); her turn moves between conversations, so the rule keys on the director's request number; she named Slack channels
where ids were expected (the runner matches either); a check passed a card whose Slack drafts couldn't be made with
Slack writing switched off (the daemon now adds that problem itself); a scheduled routine's tell line reached her as a
title only (the run's whole answer now goes); she kept quiet about what a routine was asked to tell (the news line now
says to say it); Run now on a source with nothing new went back over the day (it now stops); a changed card without
its name made a twin (a draft with an existing name changes it). Two separate worktrees building into one cargo target
overwrite each other's crates (each session needs its own).

### A27 Her voice on Phonon (D63; built 2026-11-30)
**Why.** The Qwen voice was slower than real time on the shared Arc GPU (PROGRESS 2026-11-30 22:45): cuts, pauses
between sentences, text out of step. **Built.** `native/katniss-phonon` (+ `native/phonon-tts.sh`), the `Phonon` engine
in `voices.rs` (catalog measured by `scripts/a27-phonon-voices.py`: first audio, whisper clarity, pitch), the per-engine
cushion (`Engine::pace`), the sound path (a sentence's sound → `Meta.sound` → `Speaker::sound` plays a bank clip before
it; at most one an answer; a sentence with a sound starts its own line), styles opened to "Delia, with emotion", the
prompts (`STYLES` with three more tags, `SOUNDS`), `scripts/a27-sound-bank.py`. **Acceptance.** Delia is the default and
every catalogued Phonon voice previews; a live spoken answer of three sentences plays with no gap from running dry
(`voice line_done` `gaps` 0) and the first sound under 0.3 s after the line is sent; with "Delia, with emotion", a
tagged sound plays before its sentence and a style lands when it is ready, else the sentence is said plainly. **Mood voices (D63 (5), 12-01):** the helper loads `<mood_dir>/<mood>.safetensors` and speaks `@<mood>\t<text>` in
one; `voices::instant_style`, `take_for` picks the mood; `Real::say` sends such a style as the line's mood (no
Chatterbox); `scripts/a27-gradium-clone.sh` makes a mood voice from an approved clip. **Not
built:** a voice of her own design in Phonon (its speaker encoder isn't published, D63); moods inside Phonon itself
(research running, 2026-11-30).

### A31 Self-care: snapshots, repairs, changes with a way back (D65; 2026-12-01)

Design, tiers, protocol and the rollback paths are in [`docs/SELF-CARE.md`](SELF-CARE.md). Built: `crates/katniss-safe`
(store, snapshots, restore, guard, apply with probation), `katniss heal …`, the `heal_*` ops and capabilities. Not
installed or enabled by the build.

### A32 Her hands: the whole system (D66; approved and built 2026-12-01 on `t3/thread-organize-self-heal`, not installed)

Proposal, rails, sudo, logging and what is covered by backup: [`docs/SELF-CARE.md`](SELF-CARE.md) §10; what was built and what
isn't verified live: §11.

### A34 Tool deferral and skills (D68; built 2026-12-01 on branch `a34-defer`, not installed)

**Why.** Her tool list was 275 tools, ~45k tokens of every request (88 % of its input), and she used a few dozen
(`docs/INTELLIGENCE.md` §1 finding 6); it was at the 70 kB gate, so every new feature had to displace one. And she had no way to
learn *how the person does* a job, only facts about it (`remember`).

**Built.**
- `katniss-llm`: her process (streams and director) gets `--tools ToolSearch` and `ENABLE_TOOL_SEARCH=true`
  (`assistant::BUILT_IN_TOOLS`, `ENV`; `Brain::spawn` sets the environment). A line in both prompts says the other tools are
  listed by name and loaded with `ToolSearch` (`select:` and the names).
- `katniss mcp`: `assistant::CORE` and `Server::core`; a core tool is listed with `_meta {"anthropic/alwaysLoad": true}`.
  Gates: `her_core_tools_stay_small` (< 26 kB), `every_core_tool_exists`, the whole list < 190 kB.
- Skills: `katniss-core/src/skills.rs` (files, redaction, history, trash, caps, find by words), the ops in
  `katnissd/src/assistant/skills.rs`, four capability entries, the director's message ends with the skills block, undo through
  `undo.rs`, `katniss skills …`.

**Acceptance and evidence (2026-12-01).** `cargo test` (katniss-core 133, katniss-llm 49, katnissd 274, katniss 154 + the
assistant end-to-end incl. `d68_her_skills_are_learned_listed_loaded_changed_and_dropped`), clippy `-D warnings`, fmt. Live, her
real tool list through `claude -p` (12 small calls on the assistant's account, Sonnet 5.5 and one on Haiku 5.5, in try-out mode
so nothing changed): first request 45.6k → 15.1k tokens; "add a todo" → `add_todo` at once; "remember how I cut a release…" →
`skill_save` at once; "is my keyboard locked?" → `ToolSearch select:…keyboard_status` then the tool; "hide Firefox and check
the battery" → one `ToolSearch` for two tools, `system_now`, `apps_query`.

**Not done.** First-word latency over the golden voice set and the D49 run; installing (the daemon restarts, the person's
yes); skills in routines' cards and the streams mode; a Settings list of skills (the CLI and her voice reach them);
seeding example skills. Next: tune `CORE` by use (it is a guess from her prompt and the work she does; the trace did not record
tool names, so the director now writes a `tools` event to `~/.cache/katniss/trace/<day>.jsonl`; after a week count them).

## Appendix A. Edge cases checklist (each needs a test or a recorded manual check)

Capture
- [ ] Default output changes mid-meeting (speakers → BT → wired)
- [ ] BT headset A2DP→HFP switch when the mic opens
- [ ] Mic muted in the meeting app but the user keeps talking locally (mic track still records: documented
      behaviour; `record_mic=false` exists)
- [ ] Echo on speakers (A6.5 echo removal)
- [ ] Lid closed mid-meeting; reopened within / after 15 min
- [ ] Daemon crash mid-recording
- [ ] Two meetings back to back without stopping (auto-split on ≥ 3 min of silence on both tracks when a
      new calendar event begins)
- [ ] 3-hour meeting (memory, disk, chunked processing)
- [ ] Disk almost full
- [ ] Forgot to stop (auto-stop)
- [ ] Recording started with no network (works; summarization waits)
- [ ] On battery at 20 % (transcription waits unless forced)

Logging
- [ ] Repo with husky hooks (reflog path unaffected)
- [ ] Rebase / amend / squash merge / cherry-pick / force push
- [ ] Commits by agents with co-author trailers
- [ ] Commit in a worktree; same project as main checkout
- [ ] Repo cloned while daemon down
- [ ] Repo without remote; later gets a remote (project key migration: `local:` → URL, merge projects)
- [ ] Repo moved/renamed on disk
- [ ] Session in `~` (Unfiled) later re-filed
- [ ] Session continued across midnight / across days (counts on each day it was active)
- [ ] Huge session (5 000 turns) – bounded input
- [ ] Tool updates change file formats (schema drift → Inbox)
- [ ] Cursor/opencode DB locked
- [ ] Excluded project never collected (not even events)
- [ ] Secrets in prompts / commit messages redacted before LLM and vault

Days and scheduling
- [ ] Laptop closed all night; opened at 09:00 → yesterday closed by 09:02
- [ ] Laptop off for a week → each day closed in order
- [ ] Work after midnight before `day_starts_at`
- [ ] Offline in the morning → closes when online, Island notice
- [ ] Claude usage ≥ 60 % → bulk waits; ≥ 90 % or rate-limited → LiteLLM grok-4.7; LiteLLM down too → jobs wait, Ask says so
- [ ] Claude Code logged out / config dir missing → doctor + Inbox, fallback used
- [ ] Clock/timezone change (travel): days use the timezone at the event time

Vault
- [ ] User edits outside regions → preserved
- [ ] User edits inside a region → Inbox, not overwritten
- [ ] Sync conflict files present
- [ ] Note renamed or moved by the user → found by `katniss_id`
- [ ] Vault disabled / path missing
- [ ] Existing Maestro Daybook region preserved

Search and answers
- [ ] Question with no evidence → explicit "couldn't find"
- [ ] Hinglish question over English notes and vice versa
- [ ] Date phrases ("last tuesday", "in sept")
- [ ] Katniss not running → keyword-only, labelled

Privacy
- [ ] `katniss forget` removes DB rows, chunks, vectors, vault regions, audio
- [ ] Audio deleted after retention
- [ ] Nothing from window titles leaves the machine; clipboard entries leave only through the assistant, on request, redacted (D38)

## Appendix B. Prompts

Prompts live in `crates/katniss-llm/prompts/*.md` with a version header; changing a prompt bumps its
version, which is stored on every output so re-generation can be targeted. Each prompt file has:
purpose, inputs, the output schema, rules (cite, never invent, absolute dates, user's language mix),
and two worked examples taken from fixtures. Write them in A3/A6 with the golden tests.

### A28 The console as a deck, every request seen, minimized mode; T3, Jira and Slack without a yes (D64; 2026-12-01)

The human's asks (2026-12-01): (1) after the first voice command, later ones show no listening or working state in the
console (only the folded Working pill shows it); (2) one request and its reply take the whole console, the console sizes
to the reply, and scrolling flips back through earlier request/reply screens like an animated deck of cards; (3) a
**minimized** mode: the console stays in the Island pill (merged with the Working pill) until the pointer is on it, opens
on hover, folds when the pointer leaves, and asks and approvals don't open it (she says them); (4) no approval gate for
T3 threads, Jira and Slack (D64). Designs first, on the canvas "Katniss console: deck and minimized" (Claude Design,
a private Claude Design canvas): 1 (today), 1A listening on a fresh card, 1B working on it, 2A–2D the
deck (sizes, a long card scrolling inside first, the flip frame by frame, a playable deck), 3A the pill's states, 3B open
on hover, 3C a question while minimized, 4 the receipts of what ran.

**(4), D64, built (branch `a28-no-gate`):** `assistant::runs_when_asked` (the op list in `capabilities::runs_when_asked`,
placed jira-mcp/slack-mcp writes in `remote::runs_when_asked`) joins D58's text-mode path in `server::assistant_call`
for the person's own turns (`director::persons_turn`); her prompt, tags (`[runs]`) and tool words say it. Test
`d64_threads_jira_and_slack_run_when_asked_and_deletes_still_wait` (spoken Slack DM + Jira move run once with receipts; a
Jira delete waits and a no drops it; her reply to news waits); the a22 yes-flow tests now use Jira deletes.

**(1)–(3), built after the human's sign-off ("Designs look fine", 2026-12-01; branch `a28-console`):** (1) root cause: a
spoken turn waits in her session's own conversation until her answer names its topic, and the console leaves that
conversation out, so nothing showed; now the console shows it as a fresh card in front of the tab's last answer, and
before the turn exists, `listening` (key held) and `hearing` (key up) cards (`engine::console_listening`); each turn carries
a `key` (its `n_global`) kept while it moves into its topic; (2) the deck in `ConsoleView` (one card in front, eight
behind, slivers, "N of M", the wheel, PgUp / PgDn / Home / End, the flip); (3) `assistant.console_mini` (Settings, `console_open
{mini}`, the strip's button, "stay minimized"), `console_state {peek}` from the Island's hover, the face posted with
`voice.mini` and never the console unless pointed at, typed in or docked, a resting pill that stays, VoiceIsland's `mini`
shape. Tests: `a28_a_spoken_request_is_a_fresh_card_at_once_and_minimized_keeps_the_pill` (end-to-end: the listening card,
her running turn as the same keyed card, minimized kept as the setting, peek opens and folds); island harness 51 ok (the
deck and its keys and wheel, the listening card, four mini states, a real pointer on the pill sending `peek:1` then
`peek:0`, the minimize button); the console on the real GPU for a minute at the live post rate. Design:
`design/system/components/Console` (The deck, A request on its way, Minimized) and `VoiceIsland` (Minimized).

### A29 Her words keep pace with her voice (the human, 2026-12-01)

"Sometimes the text moves ahead and completes the sentence before voice catches up or vice versa and also sometimes the
text has words which voice does not speak up. The animation of text streaming also is not fluid." Found in the day's
trace: the reveal counted silence (a streamed line's lead-in, pauses) as speech; a line being made was assumed to run at
14 characters a second (12-17 measured, one at 9.5); the player was assumed to add 90 ms, and the Bluetooth earbuds add
172 ms more; her voice dropped every spoken sentence past the third (often her closing question) while the screen showed
them; the console typed a word every 45 ms and cut each fade short. Built (branch `a29-sync`): `levels` follows only voiced
frames, learns her pace from finished lines and adds the default sink's latency (PipeWire's `Latency` param, read every
30 s); every sentence of her spoken part is said; the console types at her pace with whole fades. Trace lines are now one
write each (two threads garbled them).

**Then (the human: "Shouldn't it adapt to things like latency, the voice model output etc?"), all on `a28-console`:** (1)
a timeline instead of a count: `reveal_plan`, when more of her words are heard, from the audio already queued (frame
moments, stable once queued), followed by the console's own clock between posts; (2) the latency she is heard with read
from PipeWire for her own `pw-play` stream (its `node.latency` plus its downstream `Latency` and a quantum; 100 + 172 +
21 ms with the earbuds), the sink's after 90 ms when nothing plays; (3) characters weighted by how long they take to say.
Still fixed, by measurement: the silence threshold, the first pace guess before any line has finished, the console's
fade. Not done: word timings from the voice itself (Phonon's `SpeechStream` yields audio only; `ptts` 0.8.0 read).

### A30 Her mark in the bar, beside the clock; touchpad scrolling; the pill's long line (the human, 2026-12-01)

"There is mic icon on the top bar which records meeting and is supposed to denote when a routine is working … it doesn't
show anything when a routine is working. I want you to design an icon for katniss, then update that mic icon with katniss
icon … put that in the center of the bar with proper spacing when it expands." Designed on the canvas (5A: three marks,
her iris recommended; 5B: its states beside the clock). Found: the widget only knew whether a routine was live (a faint 1 px ring,
read once a minute), never that one was working. (A first reading, that its bare `Color` was undefined and the ring never
showed, was wrong: that was only in an offscreen test; the ring showed live.) Built (branch `a30-bar`): the mark (a vector, clipped 21 px box, arcs turning on the render
thread), `routines {live, running, waiting}` on the meeting events (`routines::bar_state`, the running names from
`run::launch`), the meters in their own room; the widget moved to the bar's `centerBegin` beside the clock (the user's
`~/.config/omarchy/shell.json`, backed up). Also: the deck's `WheelHandler` takes a touchpad (`acceptedDevices` is Mouse
only by default, checked on Quickshell 0.3.2 / Qt 6.12), and the minimized pill's words take only the room its other parts
leave (a long question pushed "1 thread" out). Checks: an offscreen run of the real widget against a fake daemon in every
state (screenshots), island harness 54 ok, the running-name test.

---

## A33. Katniss on the phone (and the watch) (D67, proposed; planned 2026-12-01; nothing built, nothing exposed)

The human (2026-12-01): "control Katniss via my iPhone … give commands via both voice and text … its UI will also need to be built
(use Claude Design)", and "is it somehow possible to access Katniss via Apple Watch?". Not wanted: a Telegram/Slack bot or any
third-party relay (privacy), iMessage. Designed on the canvas **"Katniss on the phone and the watch"** (Claude Design,
a private Claude Design canvas; private until the human shares it): iPhone portrait 393×852, dark and light, from
the Trowel design system's tokens. Boards: 1A–1C first run (install, pair, allow); 2A–2D the console (deck, hold to talk, working,
receipts); 3A–3D confirm by tap, slide, refusal, away; 4A–4D Inbox, opened from a push, Today, the lock screen; 5A–5C Settings,
what the phone may do, the Siri shortcut; 6A–6C light theme; 7 Apple Watch. The human signs it off before anything is built.

**Recommendation, in one paragraph.** One authenticated HTTPS gateway reachable only over the human's tailnet (`tailscale serve`,
never Funnel) that exposes the *same socket ops* the console uses, with the daemon (not the gateway) deciding what a phone may do,
default-deny. Three faces on it: (1) a **Home Screen web app** (the console: text, hold-to-talk, deck, confirm cards, inbox, Today,
settings, Web Push), (2) a **Siri Shortcut** ("Ask Katniss": Action Button, Back Tap, "Hey Siri"), (3) the **Apple Watch** through
what the phone already gives it: mirrored push notifications (read-only) and the same Shortcut on the wrist *if* a 15-minute spike
shows the watch can reach a tailnet address (unverified, §A33.11). A native app is not needed and would not fix the watch's network
path. Build order: spikes → gateway + text console → push → inbox/Today/settings → voice in → Shortcut → watch.

### A33.0 What was checked on 2026-12-01 (read-only; sources recorded in `docs/API-NOTES.md`)

- **This machine.** `tailscale` 1.104.2 is installed and logged in; the tailnet has HTTPS certificates enabled and **an iPhone is
  already a member**. `tailscale serve` **already publishes T3 Code on `:443`** (`/ → http://127.0.0.1:3773`, tailnet only), so the
  gateway takes its own HTTPS port (a separate *origin*, so no cookie, storage or service-worker scope is shared with T3) and must
  never run `serve reset`. `tailscale serve --help` (the installed version) lists `unix:/path` as a target. `ffmpeg` and `qrencode`
  are installed. `Cargo.lock` already holds `hyper 1.12`, `hyper-util`, `http-body-util`, `rustls`, `ring` (reqwest's stack) and no
  WebSocket crate. `katnissd` listens only on `katnissd.sock` with a same-uid check.
- **iOS Web Push** (WebKit, "Web Push for Web Apps on iOS and iPadOS", 16 Feb 2023; "Meet Declarative Web Push", 27 Mar 2025;
  firt.dev's iOS PWA notes, updated 13 Oct 2026): works only for a web app **added to the Home Screen** (iOS 16.4+); the permission
  request must come from a **tap**; no Apple Developer membership needed; notifications show on the Lock Screen, in Notification
  Center **and on a paired Apple Watch**; obey Focus; the Badging API works. **No silent push**: a push event that shows nothing
  gets the subscription revoked, which Declarative Web Push (iOS 18.4+, payload `{"web_push": 8030, "notification": {…,
  "navigate": …}}`, no service worker needed) avoids. Action buttons on web notifications on iOS are not supported (OneSignal's
  FAQ: "No"; neither WebKit post lists them). Not found on the pages read: payload size limit, an HTTPS statement, VAPID by name
  (`applicationServerKey` is in the example). Background Sync/Fetch: not available.
- **Tailscale Serve** (tailscale.com/kb/1312/serve, the CLI reference): adds `Tailscale-User-Login`, `Tailscale-User-Name`,
  `Tailscale-User-Profile-Pic`; **strips client-supplied copies**; absent for tagged devices and for Funnel; shared-in users get
  them; "best practice to only have the service listen on localhost"; certificates by Let's Encrypt for the `*.ts.net` name, whose
  **name is published in Certificate Transparency** (the machine name is already public if T3's HTTPS is on); `--bg` persists across
  reboots. Not on the pages read: which HTTPS ports are allowed (443, 8443, 10000 is my recollection: spike P0), SSE/WebSocket
  behaviour, request size and timeout limits, the iOS app's on-demand VPN.
- **Voice in a Home Screen web app.** firt.dev's table lists Web Speech Recognition ✅ (14.5) and `getUserMedia` ✅ without an
  installed-app caveat, but an Apple Developer Forums thread reports `webkitSpeechRecognition` working in Safari and **not once
  added to the Home Screen** (Mar 2024, unanswered), and another (Aug 2025) reports `getUserMedia` recording only on the first
  launch of an installed web app. `MediaRecorder` on iOS writes MP4/AAC (WebKit, Nov 2020). Where Safari's recognition runs (the
  device or Apple's servers) is not stated anywhere I read. **Treated as unverified: spike P2 on the human's phone.**
- **Apple Watch** (Apple Support 108300, "Use your Apple Watch without your iPhone nearby", and the Shortcuts guides): a Shortcut can
  be shown on the watch ("Show on Apple Watch", "not all shortcuts are compatible") and run from the Shortcuts app, a **watch-face
  complication**, a **Smart Stack widget**, the Siri watch face, and the **Action button on Ultra**; away from the iPhone the watch
  uses Wi-Fi or its own cellular. **Not documented**: whether a watch Shortcut's web request goes through the paired iPhone,
  whether the iPhone's VPN applies to it, which actions work on watchOS (Dictate Text, Get Contents of URL, Speak Text, Show
  Result, Play Sound), run-time limits, and whether the watch can reach a tailnet address at all. Developer-forum reports of watch
  requests failing with the phone away are conflicting (2023, 2026). Apple's networking page for watchOS 404'd.

### A33.1 What the person should be able to do (the scenarios this phase is judged by)

All on the human's iPhone, with real data; a "yes" on the phone is a tap.
1. **First run (two minutes).** Open the laptop's address in Safari → Share → Add to Home Screen → open the app → it asks for the
   8-character code the laptop shows ("pair my phone", `katniss phone pair`, or Settings → Phone) → the laptop asks "A phone named
   *iPhone* is pairing, from your tailnet login. Allow?" → yes → name it, allow notifications (a tap), allow the microphone (a tap)
   → she says "Paired."
2. **Text.** "What's on my plate today?" → her `said` line and the card (Jira rows, a status glyph each), the deck behind it
   ("3 of 3"); swipe sideways to flip back through earlier requests; a topic chip switches topic.
3. **Hold to talk.** Hold the mic: her light listens (level, time); release: "Hearing", then working with one live step in words,
   then the answer. "Move AD-2340 to done and tell Robin the Tidal links are fixed" runs at once (D64) with receipts: *Move back*,
   *Edit*, *Open in T3*.
4. **A preview.** "Reply to Jazer that I'll send it tonight" (mail) → a preview card with the whole message → **Yes** / **No**; a
   tap is the person's confirm (D31); claimed once.
5. **Something that can't be undone.** "Merge PR 412" → preview → *Slide to merge* (a second gesture on the phone); a Jira delete,
   the same. What it must not do from a phone is refused in words: "That needs your laptop."
6. **She asks you something.** The phone buzzes: "Anna's bug now has a thread in acme-… say yes or no" → tap → the app opens
   on that item, content fetched now → *Yes*. The laptop's pill clears; the answer counts once.
7. **A thread finished while you were out.** "Login fix thread finished; CI is green" → tap → her read of the reply and the
   offered next step ("Open a PR?") → *Yes*.
8. **Routine questions.** The Inbox lists what routines ask (D62) and what she holds for a yes, newest first; each answers in one tap.
9. **Today.** Open the app in the morning: the brief (standup time, due todos, Jira counts, time logged, routines) as one card.
10. **Siri.** Action Button → "Ask Katniss" → say "when is my standup" → the phone says her line (or plays her voice, Delia).
11. **The laptop is asleep or the phone is off the tailnet.** The app says exactly which, keeps what you typed, queues nothing
    silently, and shows what was waiting ("While you were away") when the laptop is back.
12. **Lost phone.** "Revoke my phone" at the laptop (voice, CLI or panel): the phone is cut off within two seconds and its push
    subscription is deleted. (Also remove it from the Tailscale admin console.)
13. **Watch.** Raise the wrist: a mirrored notification (read-only); tap the complication "Ask Katniss", dictate, read her line.
    (The last needs spike W0.)

### A33.2 Architecture

```
iPhone: Home Screen web app / Siri Shortcut         Apple Watch: mirrored push; Shortcut (W0)
          │  HTTPS, tailnet only (WireGuard)
          ▼
tailscale serve --https=8443 (TLS by Tailscale; adds Tailscale-User-Login; strips forged copies)
          │  unix:$XDG_RUNTIME_DIR/katniss/gateway.sock (0600; only tailscaled, which is root, can connect besides us)
          ▼
katniss-gateway  (new crate + systemd --user unit, restartable alone)
   static PWA files · POST /v1/op · GET /v1/events (SSE) · POST /v1/voice · POST /v1/shortcut · /v1/push · /v1/item/<id>
          │  katnissd.sock: hello {scope: "phone", device: <id>}
          ▼
katnissd  phone::gate (default-deny, the daemon decides) → the same handlers the console uses
   push.rs: Web Push sender (RFC 8030 + 8291 + VAPID 8292) ──► web.push.apple.com ──► the phone ──► the paired watch
```

- **The gateway is a thin translator**, never the judge. One connection per device session; `hello {scope: "phone"}` makes the
  daemon apply `phone::gate` to every op (as `scope: "agent"` already applies `agent::gate`), so a gateway bug cannot widen what a
  phone may do. It is a separate process so HTTP parsing is not in the daemon, and `systemctl --user stop katniss-gateway` is the
  off switch (also `phone.enabled = false`, and "pause the phone for an hour").
- **A Unix socket, not a TCP port.** `tailscale serve` takes `unix:` targets (installed help, 1.104.2), so no other local process or
  user can reach the gateway or forge identity headers; the headers are still not trusted alone (below). Spike P0 confirms the
  headers arrive on a `unix:` target; if not, fall back to `127.0.0.1:<port>` and rely on the device token.
- **One origin of its own**, `https://<laptop>.<tailnet>.ts.net:8443` (spike P0 confirms the port is allowed). Never a path under
  `:443` (that is T3's origin), never Funnel.
- **Layers:** (1) the tailnet (and, optionally, a Tailscale ACL that lets only the iPhone reach `:8443`: the human's setting in the
  admin console); (2) `Tailscale-User-Login` must equal the login recorded at pairing; (3) a **device token** (below); (4) the
  daemon's gate; (5) previews and the person's tap/slide.

### A33.3 Auth, pairing, revocation, limits

- **Pairing** (`phone_pair` on the laptop, never from a phone): a one-time code of 8 base-32 characters (40 bits), valid 5 minutes,
  single use, killed after 5 wrong tries, shown on the laptop (the console, CLI, or a QR from the installed `qrencode`, optional). The
  phone posts the code to `/v1/pair`; the daemon then **asks the person on the laptop** ("A phone named iPhone is pairing from
  <login>, 100.x.y.z. Allow?", a `system` preview, D31): the code alone is not enough. On yes the phone receives `{device, token}`:
  256 random bits; the daemon stores only `SHA-256(token)` (`phone_devices`: id, name, kind `app|shortcut`, login, created, last
  seen, last IP, push subscription, scopes). The app keeps the token in IndexedDB.
- **Every request:** `Authorization: Bearer <token>`, `Tailscale-User-Login` matching, `Host` equal to the served name (DNS
  rebinding), `Origin` equal to the served origin on POSTs (Bearer, not cookies, so CSRF has no ambient credential). A token is
  rotated every 7 days on use (the old one lives 5 minutes more so a dropped response can't lock the phone out).
- **Revocation** (`phone_revoke {device|name}`, a `system` capability, undoable only by pairing again): deletes the hash and the
  push subscription, closes that device's streams; the next request is 401. A phone can revoke only itself; it cannot pair or list
  others.
- **Limits** (in the daemon): 60 ops a minute and 6 turns a minute per device; 5 failed authentications per source in 10 minutes →
  15 minutes' lockout; the uploads' size caps (voice 60 s / 2 MB; text 8 kB); a single stream per device (a new one replaces the old).
- **Trust model, stated plainly:** an *unlocked phone in the hand is the person*, as the unlocked laptop is. iOS gives a Home Screen
  web app no app lock of its own. Step 8 tries a **passkey (WebAuthn) Face ID step-up** for slide-to-confirm and for opening Settings
  (iOS support in Home Screen web apps unverified: spike P5); until then the controls are iOS's own lock, the refusals below and
  quick revocation.
- **Audit:** every phone call is logged (device, op, class, outcome, no payloads beyond the redacted op words), shown on the
  laptop (Settings → Phone → Activity) and in the phone's own Settings (last 20).

**QR pairing (the human's request, 2026-12-01).** Pairing by QR instead of typing the 8-character code; the rest of A33.3 stands
(single-use code, five-minute life, and nothing pairs until the person says yes on the laptop: the QR is only the code).
- **The QR** encodes `https://<served-name>[:port]/#p=<CODE>`. The code is in the URL fragment, so it never reaches the gateway or a
  log. `katniss phone pair` prints it in the terminal (the installed `qrencode`, no new dependency; without it, the URL) and can
  write `--svg`/`--png`; the pairing op's reply carries `url` and `qr_svg` for a console card.
- **The phone** scans it with the Camera app, which opens Safari on that address. iOS keeps a Home Screen app's storage apart from
  Safari's, so pairing in Safari would pair the wrong place: in Safari the install page says "your pairing code came with the QR" and
  links `/manifest.webmanifest?p=<CODE>`, whose `start_url` is `/#p=<CODE>` (served only for an 8-character code, never echoing
  anything else, `no-store`); after Add to Home Screen the installed app opens with the code, fills it and pairs by itself
  (showing "Waiting for your laptop…"), and clears the address. **Unverified on iOS:** that "Add to Home Screen" honours the
  manifest's `start_url` and not the page's own address (spike Q1, an Add to Home Screen from a scanned link on the human's iPhone);
  if it does not, the app opens at `/` and the manual 8-character entry is unchanged.
- **The handoff that works (found on the human's iPhone, 2026-12-01):** iOS gave the installed app neither the manifest's `start_url`
  nor the page's address, so it asked for the code. The gateway is therefore the go-between: Safari, opened from the QR, `POST`s the
  code to `/v1/pair/stage`; the gateway holds it five minutes under the phone's **tailnet address** (the last `X-Forwarded-For`
  entry, the one `tailscale serve` appends, and the `Tailscale-User-Login`) and the installed app's first launch `GET`s
  `/v1/pair/staged` once, which returns it (and forgets it) only to the same address and login. It pairs nothing: the code is still
  single-use and five minutes, and the laptop's own yes is still needed. Safari keeps `#p=` in its address and the manifest variant
  stays, in case a later iOS honours either; the typed code is the last fallback.
- A wrong or expired code shows the pairing page's words with the code left to correct. A paired app ignores `#p=`.
- Built in the front end and mock (`ui/phone`, `scripts/phone-mock-gateway.mjs`, 3 browser tests, 1 logic test); the server side
  (manifest variant, CLI QR) is part of the gateway step.

### A33.4 What a phone may do: the gate (default-deny; one verdict per op in the registry)

The capability registry (A17.2) gains a `phone` verdict per op, checked by the coverage test (V2): an op with no verdict fails the
build, and the default for anything new that is `person-only`, `hands`, `heal`, settings, sign-in or purge is `laptop`.

| Verdict | Which | On the phone |
|---|---|---|
| `allow` | all `read` and `local` ops of the console (assistant turns, memory, search, todos, time, meetings, Today, Inbox, routines' questions, T3/Jira/Slack **as D64 runs them**, timers, `spend` ops with their call count said first) | runs; `local` offers Undo 30 s |
| `tap` | `outside` and `system` previews: mail, other Slack/Jira writes, starting a recording, a routine's draft | preview card; **Yes** is the person's confirm (D31), claimed once |
| `slide` | what can't be taken back and D64 still asks about: `t3_pr_merge`, `jira_delete_*`, `jira_release_version`, `t3_project_remove`, `t3_connect`, deleting a Slack message | preview card; **slide** (a second deliberate gesture, then 3 s *Undo send* where the op allows) |
| `laptop` (refused: `forbidden`, reason `needs_laptop`, "That needs your laptop") | D66's `hands` (shell, keys, windows, files, screen, `sudo`, root), `heal` (D65: snapshots, restart, apply, restore), `settings` writes (except this phone's own notification choices), integration sign-ins and purges, `forget`, vault deletes, the voiceprint, clipboard history and anything derived from it (D38 stays on the laptop), social posts (D26: ↵ at the laptop), anything in her NEVER rows, secrets of any kind | never offered a preview; she says why in words |

- **Her tool list does not change** (A22.4: the cached prefix stays byte-stable). The refusal is at call time, and the turn's "Now"
  block says "this turn is from the phone: shell, windows, files, root, self-care, settings and the clipboard can't run here".
- **Previews are confirmed by id** (`pending_confirm {id}`), never "the visible tab holds the floor": the floor is the laptop's
  (A21.5). A bare spoken "yes" is **not** read as a confirm on the phone (D57 (2) stays for the laptop). Voice on the phone is a
  request, like typing.
- **D58 and D64 on the phone** (recommended, the human's veto): a typed or spoken phone turn is **not** text mode. T3, Jira and
  Slack run at once as D64 says; everything else that D58 would run unasked waits for a tap or slide. Reason: a thumb or a
  mis-heard clip in a pocket costs more than a keypress at the desk. `phone.text_runs = true` makes phone text follow D58.
- **Her replies never speak aloud in the room**: phone turns carry `speak: false` for the laptop's speakers.
- **What the phone is sent:** the deck and cards of the console, redacted again (§1.6); blocks of kind `clipboard`, `hands`
  receipts with paths, `screen` images are replaced by "Shown on your laptop only"; window titles never.
- **Shortcut tokens** (kind `shortcut`) get less: reads, `local` changes and a turn; anything `outside` or D64-class becomes a
  preview waiting in the app, announced by a push ("Tap to confirm"), because a Shortcut can be shared with its token inside.

### A33.5 Protocol (the gateway's HTTP, all JSON, `/v1`)

| Endpoint | Does |
|---|---|
| `GET /` and static | the PWA: `manifest.webmanifest` (`display: standalone`, `id`), a service worker (shell cache only), `tokens.css` compiled from `design/system/tokens.json` |
| `GET /v1/hello` | protocol version, the served origin, VAPID public key, the phone's verdict table (`allow|tap|slide|laptop` per op group, so the app greys what it can't do), server time |
| `POST /v1/pair {code, name}` | the pairing above → `{device, token}` |
| `POST /v1/op {op, params}` + `Idempotency-Key` | any op the gate lets through; the reply is the socket's (`ok`, `said`, data, or `error` with a code from the closed set plus words, V8); the key makes a retry after a dropped connection safe for 10 minutes (V7) |
| `GET /v1/events` (**SSE**, `Last-Event-ID`) | the console's event stream (`assistant`: listening, hearing, step, say, card, preview, receipt, attention, news; `meeting`; `routine`; `pending`), each with an id; a ping every 20 s; the gateway keeps the last 200 per device, and a client that is further behind calls `GET /v1/state` (deck, topics, waiting previews, attention, Today) |
| `POST /v1/voice` | hold-to-talk audio (below) → `{turn}`; her words arrive on the stream |
| `POST /v1/shortcut {text, speak?: "none|audio"}` | one request, one answer: `{said, state: "done|preview|needs_laptop|asleep"}` and, with `audio`, `GET /v1/audio/<turn>.wav` (Phonon, Delia) |
| `POST /v1/push` / `DELETE` | store or drop this device's push subscription |
| `GET /v1/item/<id>` | the content behind a push (a preview, a question, a thread's reply), fetched after opening, redacted |

- **SSE and POST, not WebSocket**: no WebSocket crate in the lockfile; SSE is a streaming `hyper` body; `Last-Event-ID` makes
  resume trivial; and iOS suspends a backgrounded web app, so the page reconnects on `visibilitychange` and replays by id anyway.
  (Whether `serve` buffers SSE: spike P0.)
- **The same events the console draws**: the phone's deck is the daemon's topics; a turn started on the laptop shows on the phone
  and the reverse. The phone's own front topic changes nothing on the laptop. Her words arrive with the D57 reveal plan when she
  speaks to the phone; when voice is off they simply appear.

### A33.6 What the daemon changes

- `hello {scope: "phone", device}`, `phone::gate`, the registry's `phone` verdict (default-deny), turns with `source: "phone"` and
  `"phone_voice"` (accepted next to `voice|typed|cli`), `speak: false` forced.
- Ops, each with a capability entry and `said` (V2, V8): `phone_pair`, `phone_list`, `phone_revoke`, `phone_pause`, `phone_test`
  (a test push), `phone_state` (what the phone's `GET /v1/state` assembles). **One tool**, `phone {action}`, like `heal` and `hands`;
  her tool list was at 69 989 of 70 000 bytes when last measured (PROGRESS 2026-12-01 noon; `hands` and `heal` came after), so **room is made first** (A22.5's diet; the step-2 acceptance is the budget test
  passing with it in). Until then `phone` is reachable from the CLI, the panel and the phone's settings, with its capability row
  stating the budget reason.
- `push.rs` (below), `ears` takes audio from the phone (A33.8), a `presence` signal (idle, locked, lid closed, console touched
  within 3 minutes: `state.rs` already knows idle and sleep), `phone_devices` and `phone_push` tables.
- Idempotent, restart-safe: pairing codes and revocations are rows, pushes are keyed by the item's event id (never sent twice).

### A33.7 Push: her proactive messages

- **Kinds:** `ask` (a routine's question, her yes/no, a question a thread asked), `done` (a T3 run ended, CI result), `news`
  (followed Slack/Jira), `brief` (a morning brief routine, a meeting about to start). Each is a row of Settings → Notifications.
- **When** (the A18.5 manners plus presence): items wait on the laptop first (she says them at a pause). A push goes out only for
  `ask` and `done` and only if the item is still unanswered **and** the person isn't at the laptop (idle ≥ 2 minutes, locked, lid
  closed, or no console touch for 3 minutes) **and** the quiet rules allow it (`quiet_set`, Do Not Disturb, the phone's own quiet
  hours). One push per item (event id), `Topic` set so a newer state replaces an older one, TTL 1 hour for `ask`.
- **What the push carries** (the human's rule): **a short redacted line and an id**: ≤ 90 characters, the same line her pill shows,
  run through §1.6 again plus: URLs, e-mail addresses and long digit runs removed; no clipboard, mail or Slack body text. The
  payload is encrypted to the device (RFC 8291) so Apple's relay sees only ciphertext, size and timing. `phone.push_detail =
  "generic"` replaces the line with "Katniss needs you" (recommended if the iPhone shows previews while locked: iOS Settings →
  Notifications → Show Previews: When Unlocked). The content is fetched after opening (`/v1/item/<id>`): if the phone is off the
  tailnet the notification still showed its line and the app says "Connect to Tailscale to read more".
- **Format:** Declarative Web Push on iOS 18.4+ (no service worker needed for display, no revocation penalty, `navigate` opens the
  item), `app_badge` = what needs you; the service worker is for the shell cache. For 16.4–18.3 the same events go to a
  classic `push` handler that always calls `showNotification`. *Assumption to confirm: the human's iPhone is on iOS 18.4 or later.*
- **No action buttons** on iOS web notifications: the notification is tap-to-open; Yes/No live in the app (and on the watch the
  mirrored notification is read-only).
- **The one external hop**: the push goes laptop → `web.push.apple.com` (the endpoint iOS itself gives the app) → the phone.
  Content is end-to-end encrypted; this is not a relay of *content* but it is Apple's service, and the plan says so (D67).

### A33.8 Voice in on the phone

> **Changed 2026-12-01 after the first test on the human's iPhone: tap to talk, not hold to talk.** A Home Screen app asks for the microphone
> at every `getUserMedia` (the press was spent on the question and the release lost), a long press selected a caption, and the hold,
> slide-to-cancel and release-to-send gestures were confusing. A tap starts her listening, a button sends, another cancels; the stream is
> kept muted for two minutes so iOS asks once, and let go when the page is hidden. The wire contract of `/v1/voice` is unchanged.
> `design/system/08-views-phone.md` "Voice in" has the details; the hold wording below is superseded.

- **Recommendation: record on the phone, understand on the laptop.** The audio goes (over the tailnet) to her own ears: whisper
  turbo `-l en` + the cleanup + the knowledge vocabulary (D39, D44), because the human's names, Jira keys and projects are what
  mishearing breaks (A17.4's measurements), and because the Web Speech API is unreliable in Home Screen apps (above) and would
  send audio to Apple. Same pipeline, same accuracy gate.
- **Capture:** on the mic button's press (a user gesture, as iOS requires, and the stream stopped on release because of the
  relaunch bug reported in Aug 2025) `getUserMedia` → an `AudioWorklet` that resamples to **16 kHz mono s16** and POSTs ~250 ms
  chunks to `/v1/voice` while held (≤ 60 s); the phone also sends `assistant_begin` on press, so the daemon loads whisper while
  you speak, as the talk key does (the audio feeds the same warm helper as `pw-record` does: an `ears::Source::Phone`). Fallback if
  the worklet fails on iOS: `MediaRecorder` (`audio/mp4`, AAC) and `ffmpeg` (installed) decodes on the laptop. Another fallback
  that works on day one with no code: the iOS keyboard's own dictation key in the text field (Apple's dictation, not ours).
- **The speaker check does not apply**, and I recommend skipping it: the voiceprint was enrolled from the laptop's `me` tracks, a
  different microphone and channel (it would reject the person), and the phone's gate is the authenticated device plus a
  deliberate hold. A phone voice turn is a typed-equivalent request (A33.4), so nothing depends on "voice proves who".
- **Speed:** press → text should be what the talk key gives (warm whisper 0.3–1.3 s) plus the tailnet round trip (tens to a few
  hundred ms).
- **Her voice back** (step 6, optional, off by default, D60's mode): the first tap unlocks audio in the web app; a per-turn
  `GET /v1/audio/<turn>.wav` streams Phonon's Delia; with earbuds, the D57 timeline applies to the phone's own text.

### A33.9 Away, asleep, offline

| State | What the app shows and does |
|---|---|
| Laptop awake, phone on the tailnet | normal |
| **Laptop asleep or off** (`tailscaled` and `katnissd` are down: nothing here depends on it being awake, §1.3) | "Your laptop is asleep." The composer keeps your draft; **nothing is queued silently** (a command that runs 40 minutes later is a surprise): *Send when it's back* is an explicit switch and the app says how late it ran. Pushes can't be sent while it sleeps; at wake the daemon sends one **"While you were away"** digest of what is still unanswered (A18.5's after-a-call pattern), never the old pushes again |
| **Phone off the tailnet** (Tailscale off) | the app shell opens from cache, says "Can't reach your laptop. Open Tailscale", keeps the last deck read-only; pushes still arrive (they come through Apple, not the tailnet) and show their line |
| Gateway down, daemon up | "The phone gateway is stopped" (the daemon says so on the laptop too) |
| Revoked | the next call is 401 → the pairing screen with "This phone was removed" |
| Wake the laptop from the phone | **not possible** over a tailnet without another always-on machine (Wake-on-LAN from a Pi or router): out of scope, noted |

### A33.10 Security and privacy, in short

- Reachable only by tailnet members; refused for everything not in the verdict table; a stolen phone is a revocation away (and a
  Tailscale-admin removal); nothing a model sees is sent to a new place (the phone is the person's own surface, not a model).
- Redaction (§1.6) before anything is written to the phone's stream or a push; window titles, clipboard history, screenshots and
  secrets never; a push carries ≤ 90 redacted characters and an id.
- Tokens, subscription endpoints and the VAPID private key are secrets: `0600`, never logged or traced; tokens hashed at rest.
- The web app loads no third-party script, font or image (a strict CSP: `default-src 'self'`), so there is nothing to steal a
  token with; the service worker caches only the shell.
- The `*.ts.net` name is public in Certificate Transparency (already true if T3's HTTPS is on).
- Threat notes: DNS rebinding (Host check), CSRF (Bearer + Origin), replay (TLS + idempotency keys), brute force (40-bit code,
  5 tries, 5 minutes, plus the laptop's yes), another tailnet member or shared node (device token + login check), the same laptop's
  other users (a `0600` socket).

### A33.11 The Apple Watch (the honest answer)

**Yes, partly, without a native app; the wrist can be a read-and-ask surface, and whether it can *ask* depends on one thing nobody
documents: whether the watch can reach a tailnet address.**

| Way | Needs | Verified? | What you get |
|---|---|---|---|
| **Mirrored push** | nothing beyond A33.7 | WebKit says web-app notifications show "on a paired Apple Watch"; behaviour of a web notification on the wrist (text length, tap target) not seen | Read her question or result on the wrist. **Read-only**: iOS web push has no action buttons; answering means picking up the phone |
| **A Shortcut on the watch** (Dictate → Get Contents of URL → Show Result / Speak) | W0 passes, a `shortcut` token | Apple confirms Shortcuts can run on the watch, from a complication, Smart Stack, Siri face, Ultra's Action button; **not** which actions are allowed or the network path | Ask by voice from the wrist, read her `said` line |
| A native watchOS app | Xcode, a Mac, a $99/year developer account | not possible from this Linux laptop | would still need the iPhone to relay to the tailnet; **not recommended** |
| A public Funnel endpoint for the watch only | a separate wrist-only token | **chosen by the human on 2026-12-01** (A33.11b; I had recommended against it, and the risks are written there) | reachable from the watch's own Wi-Fi or cellular |

**The network question, plainly.** The watch has no Tailscale. A request from a watch Shortcut leaves through the iPhone
(Bluetooth/Wi-Fi proxy) when it is nearby, or through the watch's own Wi-Fi or cellular. Apple's pages don't say whether the iPhone's
VPN applies to the proxied request, and a `*.ts.net` name resolves only through the tailnet's DNS. I recall reports that watch
traffic does not use the iPhone's VPN, but I could not verify that from a primary source, so **assume it can't reach the
tailnet until W0 shows it can**.

**Spike W0 (the human's hands, about 15 minutes, no code, nothing new exposed):** on the iPhone make a Shortcut with two actions,
*Get Contents of URL* of T3's existing tailnet address (it is already served) and *Show Result*; add it to the watch ("Show on
Apple Watch"). Run it (a) on the iPhone with Tailscale on (control), (b) on the watch with the iPhone nearby, (c) on the watch with
the iPhone in airplane mode and the watch on Wi-Fi, (d) on the watch on cellular if it has it. Record, per case, the result (a page
or an error) and the time. T3 asks for a login, so *any* response (a login page or a 401) means the address was reached.

**Recommendation:** ship push mirroring with A33.7 (it is free), run W0 before step 7, and build the wrist Shortcut only if (b)
passes (the phone relays through its VPN). A pass in (c) or (d) would mean the tailnet name is reachable without the phone, which
is a finding to review before anything else (it would mean the endpoint is more public than intended), not a green light. If W0
fails everywhere the wrist stays read-only, which is a fine place to stop.

### A33.11b The watch endpoint over Funnel (the human's decision, 2026-12-01)

> **Parked 2026-12-01 (the human).** Tried with the mock endpoint through Funnel: the call and the bearer header worked from the iPhone
> (the answer came back), but on the Apple Watch the Shortcut's *Dictate Text* did not show up at all, so there is no way to speak a
> request from the wrist, and a Shortcut that can't take dictation is no use. The human: "lets ignore watch". **Not built:** the
> `watch.sock` listener, the watch ops and CLI, the token commands; the device store's `watch` kind and the gate's `watch` scope are
> in the code and unused. What remains of the watch is mirrored push (read-only, A33.7), which needs no endpoint. The text below is the
> design if it is picked up again (for example if a later watchOS offers dictation to Shortcuts).

The human: there is no clean way to relay the watch's dictated text through the iPhone to the laptop, so "can we build an authed public
URL that the watch can use via Apple Shortcuts?" Yes. It reverses D67 (6) ("Funnel is not used for the watch"); I had recommended against
it because it puts an internet-facing endpoint on a machine that holds her hands, so it is built to be small, narrow and easy to
switch off, and the choices below are the safeguards. Nothing here changes the phone app's gateway, which stays tailnet-only.
- **A separate public listener with one route.** The gateway opens a second Unix socket, `$XDG_RUNTIME_DIR/katniss/watch.sock`
  (0600), that answers `POST /v1/watch` and nothing else (every other method and path: a bare 404 that says nothing about what else
  exists; no static files, no `/v1/hello`, no events, no pairing). Only this socket is ever given to Funnel. It runs on port `10000`
  (this node's Funnel allows 443, 8443 and 10000, read from `tailscale status --json`; `:443` is T3 Code's and `:8443` is the phone
  app, both tailnet-only and never funneled): `tailscale funnel --bg --https=10000 unix:$XDG_RUNTIME_DIR/katniss/watch.sock`, run by
  the human, never by an agent; `tailscale funnel reset` takes it down. Funnel is already allowed for this node's account.
- **The credential.** A `watch` bearer token (256 random bits, `Authorization: Bearer …`), stored only as a hash, shown once at the
  laptop (`katniss phone watch token`, with a QR for it) and put into the Shortcut by the human; it lives in the Shortcut, which iCloud
  syncs to the watch, so it is a secret and is treated as one. It expires after 90 days (a notice a week before), rotates by running
  the command again (the old one dies at once), and is revoked by `katniss phone revoke` or `katniss phone watch off` (the listener
  closes; the funnel command can stay). Compared in constant time. No cookies, no sessions, nothing in the URL.
- **What the watch may do: less than the phone Shortcut token** (A33.12), decided by the daemon's gate (verdict `watch`, default-deny,
  one verdict per op as for the phone): **read** only what the person turned on in Settings, off by default except the day's plate
  (todos), timers, her status and the standup-style day summary; Slack, mail, Jira and meeting content are read only if the person
  switches that class on for the watch, and always as a short `said` line (at most 240 characters, redacted), never a list or a body.
  **Change** only local, undoable things (add a todo, start or stop a timer), each with a receipt on the phone. Anything that reaches
  another person or service, deletes, spends, or uses her hands (`laptop`-class: shell, files, root, windows, self-care, settings,
  clipboard, secrets) is never done from the wrist: the reply is `state: "preview"` or `needs_laptop`, and the preview waits for a tap on
  the phone or the laptop (a push says so). The model never confirms. Text only, at most 400 characters; no audio, no attachments.
- **Limits.** A request is a normal director turn, so it costs a turn on her subscription: 30 requests an hour and 100 a day by default
  (`phone.watch.per_hour`, `per_day`), a hard cap, and one at a time. Wrong or missing tokens are refused before anything is parsed or
  sent to a model, at most 20 a minute are answered at all (then a quiet 429), and a valid token is never locked out by someone else's
  wrong guesses (a 256-bit token cannot be guessed; the limit only keeps the noise cheap). Body at most 2 KB, 10 s request timeout.
- **What leaks if the token leaks.** Someone can ask her the few things above and add a todo or start a timer on the laptop, and make
  previews that you will see and decline; nothing else. Every request is in an audit list (time, length, verdict, outcome; never the
  text of a read answer) shown in Settings and by `katniss phone watch log`; a first use, a preview and a refused burst each push to the
  phone. If you ever see a use you did not make: `katniss phone watch off`, then `katniss phone watch token` for a new one.
- **Exposure, plainly.** Funnel publishes `starshell.tail8fa8ff.ts.net` (name and port) to the internet and its certificate appears in
  public certificate-transparency logs, so expect scanners: they get a 404 for everything and a 401 for the route. Per Tailscale's
  docs the relay does not terminate TLS (the laptop does), so Tailscale cannot read the traffic; not re-verified today. A leaked
  Shortcut is the realistic risk (a shared iCloud link, a screenshot): hence the narrow scope, the expiry and the audit.
- **Until the real endpoint exists**, `scripts/phone-mock-watch.mjs` is a stand-in with the same shape (canned answers, nothing behind
  it, its own tiny server) to try the Shortcut on the watch: spike W1.
- **Spike W1 (by hand, 15 minutes, the human's watch):** build the Shortcut (Dictate Text, Get Contents of URL: POST, JSON `{"text":
  <Dictated Text>}`, header `Authorization: Bearer <token>`, Get Dictionary Value `said`, Speak Text or Show Result; in its Details
  choose Show on Apple Watch) against the mock through Funnel. Record: does Dictate Text work on the watch, does Get Contents of URL
  carry the header, does Speak Text speak on the watch or through its AirPods, and the time from speaking to the answer (target p50 under
  6 s on Wi-Fi).
- **Spike W0 stays useful** only as a way to avoid Funnel: if a watch can reach the tailnet name, the tailnet-only route is safer.

### A33.12 The Siri Shortcut (iPhone)

- **Recipe** (Settings → Shortcut in the app shows it with *Copy URL* and *Copy token* buttons; no signed `.shortcut` file can be
  made on Linux): *Dictate Text* → *Get Contents of URL* (POST, JSON `{text: <Dictated Text>}`, header `Authorization: Bearer <token>`)
  → *Get Dictionary Value* `said` → *Speak Text* (Siri's voice) or *Show Result*. Named "Ask Katniss", it is also "Hey Siri, ask
  Katniss"; assign the Action Button or Back Tap in iOS Settings.
- **Her voice** (optional): `speak: "audio"` returns an audio URL; *Get Contents of URL* then *Play Sound*. Whether Shortcuts plays a
  fetched WAV on iOS and on the watch is unverified (spike S1).
- **When the answer is a preview** the Shortcut says "I've put it in Katniss for you to confirm" and the gateway sends a push; the
  tap opens the web app (a Shortcut's *Open URL* opens Safari, not the installed web app, as far as I know: spike S2).

### A33.13 Fit with the rules

- **D40/V1–V12:** the gateway and the PWA hold no logic; every action is an existing op through `POST /v1/op`; new ops carry capability
  entries and `said`; the phone verdict is in the registry; one fake-model assistant test per new capability; errors are the closed
  code set plus words (`forbidden` with reason `needs_laptop`; add `asleep`, `revoked` as reasons, not new codes).
- **D31:** a tap or slide is the person's confirm, by id, once; the model never confirms; the spoken yes is the laptop's.
- **Tool budget:** the phone adds ops, not tools, except `phone {action}` after room is made (A33.6).
- **A28:** the phone shows the same deck: a topic-chip strip, one card in front with the edges of earlier ones, "N of M", horizontal
  swipe flips, vertical scroll is inside the card; minimized mode doesn't exist on a phone (the lock screen is the minimized form).
- **Design system:** tokens from `design/system/tokens.json` (the phone follows the iPhone's dark/light; "match the laptop's theme"
  is later), Inter + JetBrains Mono from the same families, one accent, status glyphs not words, rows one line, touch targets ≥ 44 px.
  Keyboard rules have touch equivalents: ↵ → the primary button; Esc → back/close sheet; Ctrl K action panel → a bottom sheet; Ctrl 1–9
  → chips; ConfirmSheet → a bottom sheet (slide for `slide`); Toast above the composer. New components get `design/system/` sections
  when built (`PhoneShell`, `HoldToTalk`, `SlideToConfirm`, `DeckCard`).
- **Where built:** `crates/katniss-gateway` (Rust), `crates/katnissd/src/{phone,push}.rs`, `ui/phone/` (plain ES modules, CSS from the
  tokens, a hand-written service worker: **no framework, no bundler, no npm dependencies**), tests in `crates/katniss*/tests`,
  `scripts/phone-*.mjs` (Node), and Playwright (already on this machine) for screenshots in light and dark at 393×852.

### A33.14 Dependencies (the human's yes needed, CLAUDE.md)

Smallest option, recommended: promote four crates **already in `Cargo.lock`** to direct dependencies, adding no new crate to the build:
`hyper` (server, `http1`), `hyper-util`, `http-body-util` for `katniss-gateway`, and `ring` for the Web Push sender (ECDSA P-256 VAPID
signature, ECDH P-256, HKDF-SHA256, AES-128-GCM: all of RFC 8291/8292; `base64` and `reqwest` are already direct). Rejected: a
hand-written HTTP/1.1 parser on tokio (parsing bugs in the auth edge), `axum`/`tower` (more surface), the `web-push` crate (openssl and
more), a WebSocket crate (SSE does the job). Not needed: a JavaScript framework, a QR crate (`qrencode` is installed and optional).

### A33.15 Order of work (each step ends when its acceptance is shown with command output in `PROGRESS.md`)

| # | Step | Acceptance (measurable) |
|---|---|---|
| 1 | **Spikes, no product code**: **P0** `tailscale serve` on a stub: `:8443` allowed, a `unix:` target gets `Tailscale-User-Login`, SSE flows 5 minutes unbuffered, a 2 MB POST passes, iPhone Safari loads it with no warning. **P1** Web Push from a stub: a Declarative push (and a classic one) arrives on the lock screen in < 5 s, mirrors to the watch, its tap opens the route. **P2** hold-to-talk in the Home Screen app: 20 launches (incl. after backgrounding), ≥ 19 record; audio reaches whisper intact. **W0** (above). **S1/S2** Shortcut audio and deep link | a table of results per spike in `docs/API-NOTES.md`; any failure changes the plan before step 2 |
| 2 | **Gateway, gate, pairing, text console.** `katniss-gateway`, `phone::gate`, the registry verdicts, `katniss phone pair\|list\|revoke`, SSE, the web app's console, confirm cards; make room in her tool list | (a) a real "what's on my plate today?" from the phone returns `said` + a card within 300 ms of the laptop's console time; (b) a mail preview confirmed by tap sends exactly one mail to a fake; (c) the coverage test: every op has a phone verdict and every `laptop` op is refused with `needs_laptop` through the real gateway; (d) revoke drops the stream in ≤ 2 s and the next call is 401; (e) rate-limit and bad-origin tests; (f) `her_tool_list_stays_small` passes with `phone` in; no network or model in CI |
| 3 | **Push**: `push.rs`, RFC 8291 + VAPID, presence rules, redaction, digest, badge | the RFC 8291 §5 example vector reproduces byte for byte; a table-driven test of when a push is sent (away, idle, quiet, answered, repeated); a payload never exceeds 90 chars or contains a URL/e-mail/long number (property test); live: a routine's question reaches the iPhone in < 5 s and its tap opens the item |
| 4 | **Inbox, Today, Settings** per the signed-off canvas | the harness screenshots match the canvas boards in both themes; `ds-lint` (phone CSS uses tokens only) |
| 5 | **Voice in**: `/v1/voice`, `ears::Source::Phone`, the worklet | the 11-request English set recorded on the iPhone: 11/11 key terms and names after the cleanup (A17.4's gate), names ≥ 14/15 on `--set names`, press → text p50 ≤ 2.5 s |
| 6 | **Shortcut**: `/v1/shortcut`, the `shortcut` token, the recipe page, optional audio | Action Button → dictated "when is my standup" → `said` spoken in ≤ 6 s p50 on Wi-Fi; a destructive request answers "preview waiting" and pushes |
| 7 | **Watch**, per W0 | mirrored notifications verified on the wrist; if W0 (b) passed, the wrist Shortcut works with the phone nearby (and says plainly when it can't reach) |
| 8 | **Hardening**: passkey step-up (P5), token rotation, audit views, 24 h soak | a soak with the phone on and off the tailnet and the laptop sleeping: no duplicate push, no stuck stream, no unanswered preview lost |

**Steps 4 and 5 in part, as built (2026-12-01, branch `a41-voice-gaps`; D69 amendment).** *Voice in* (`POST /v1/voice` → `phone_voice` →
`ears::transcribe` → a `phone_voice` turn; no speaker check; audio in memory only), *Today's* Next and tiles from local data (no calendar,
D23), the *read-only last deck* while away (A33.9), and *Undo* for the app's local changes and a turn's receipts (V6). Acceptance shown
here: the tests named in PROGRESS. **Not shown, needs the human's iPhone:** step 5's 11-request set, the names set and press → text p50.
Differences from the plan are listed in D69's amendment.

**Step 2 as built (2026-12-01, branch `a36b-gateway`; D69, `docs/PHONE.md`).** `crates/katniss-gateway`, `crates/katnissd/src/phone/`
(gate, pairing, event translation), `katniss phone pair|approve|list|revoke|status|pause|resume` (pair prints the code and a QR from the
installed `qrencode`, `--svg/--png`), `packaging/katniss-gateway.service` (a file, not installed), the `phone {action}` tool outside
CORE. Acceptance (a)–(f) are tests: `crates/katniss/tests/assistant.rs` `a33_*` (a real daemon, a fake model, the real gateway over its
unix socket), `scripts/phone-gateway-e2e.mjs` (the app's own modules and Chromium against the real gateway with a fake daemon). Not
built here: push (step 3), voice in (5), the Shortcut (6), routine questions in the Inbox, `phone_test`, `phone_token`. (Push and the Shortcut: below.)

**Steps 3 and 6 as built (2026-12-01, branch `a40-push-shortcut`; D70, `docs/PHONE.md`).** `crates/katnissd/src/phone/push.rs` (RFC 8291
encryption, VAPID, delivery, the stored subscription), `notify.rs` (when and what: the decision is a pure function, tested as a table),
`shortcut.rs` (the Shortcut's one request); `ring` is a direct dependency of `katnissd` (D67 (7): already in the lockfile, nothing new);
`katniss phone token|test`; the gateway's `POST|DELETE /v1/push` and `POST /v1/shortcut`; migration 025 (`phone_push`, the ledger).
Where it differs from A33.7/A33.12, and why:
- **Classic payload by default.** A33.7 says Declarative Web Push on iOS 18.4+. The shell's service worker already shows a classic
  payload on 16.4+ and its behaviour is the one that can be tested here; Declarative is `phone.push_format = "declarative"` (the payload
  carries both forms), unverified on a device. The payload is `{id, line, badge}`; the badge is set by the service worker.
- **Presence is what the daemon can see:** locked, idle (the compositor's notice, after `general.idle_after_secs`, so five minutes by
  default rather than the plan's two), or three minutes since the person's last typed or spoken request at the laptop. The lid isn't seen
  (a closed lid is sleep, which pushes nothing). `away_only` off lets a push through at the desk.
- **One push per item and phone** is a table (`phone_push`), so it survives a restart; the wake digest of A33.9 is not a separate message:
  after a wake what still waits is looked at afresh (its wait starts again), anything already pushed is not pushed again, and several due
  together are one digest like any burst.
- **A preview made from the app is not pushed** (the person is looking at it); one made by a Shortcut, at the laptop or by a routine is.
  A Shortcut's preview push, a late Shortcut answer, a Shortcut token made at the laptop or used for the first time, a new phone and the
  test are *notices*: sent wherever the person is and whatever the hour.
- **News says what it is about, not what was said** (a Slack or Jira line is content, A33.7): its line is its subject; a routine's own
  sentence (a brief) is its line; her questions and finished threads use her own line. Always through §1.6 again, then no URL, e-mail
  address, @name or six-digit run.
- **The Shortcut token** (A33.4, A33.12): one live token per phone (a new one ends the old, which is what "Copy token" again does), never
  rotated (a Shortcut can't keep a new one), good only on `POST /v1/shortcut` (the gateway asks the daemon on a `shortcut` listener; the
  app's token is refused there and the Shortcut's elsewhere with `wrong_token`), listed in Settings as "Shortcut", removed with its phone.
  Her turn for it never runs D64's run-at-once: anything that changes something and isn't a local change with an undo is a preview in the
  app. Added to `state`: **`working`** (she needed more than 25 seconds; her answer is pushed), beside `done`, `preview`, `needs_laptop`
  and `asleep`.
- **`speak: "audio"` is not built:** her voice can't hand back a WAV without taking the laptop's speaker (it would talk over a live
  conversation), so the reply is words plus `audio_note`; Siri's *Speak Text* reads `said`.
- **The Shortcut's token is a secret she never sees:** `phone_token` is the person's (the terminal, the app); her `phone {token}` says where
  to get it. A Shortcut's audit line keeps how it ended, not her words.
- `phone {action}` gained `push` (`on: false` turns notifications off; on is the phone's, iOS asks there) and `test` and `token` are real.
  The app's `phone_push` is the same action. Her tool list is unchanged in size class (`her_core_tools_stay_small` passes; `phone` is
  outside the core).
Acceptance: the RFC 8291 §5 example reproduces byte for byte **from the ECDH secret on** (ring's key agreement takes only keys it generated,
so the private keys of the RFC's example can't be loaded; the ECDH step is proved by a phone that opens what was sent with a key of its
own); the table of when a push is sent and the 90-character/no-URL/no-address/no-long-number property are unit tests; a fake push service
receives exactly one push per event through the real daemon and gateway (`a40_*` in `crates/katniss/tests/assistant.rs`). **Not done, needs
the iPhone:** the live line of step 3 (a routine's question reaches the phone in under five seconds and its tap opens the item) and step 6's
(the Action Button, dictated, spoken in six seconds).

### A33.16 Costs and what needs the human

- **Model use:** none new; phone turns are the director's turns (same calls, D5, counted in `katniss usage`). No live calls in CI.
- **The human's approvals** (D67): the four direct dependencies; a second `tailscale serve` (a persistent config change of the
  human's own Tailscale, never run by an agent) and, if wanted, a Tailscale ACL; installing the PWA, the iOS permissions and the
  Shortcut by hand; the push hop through Apple; the canvas sign-off; an agent-built `ui/phone/` and a unit for the gateway
  (`systemctl --user enable` is the human's, with a backup and a REVERT note, as CLAUDE.md says for live config).
- **Not needed:** an Apple Developer account, a Mac, Xcode, any relay, any new subscription.
