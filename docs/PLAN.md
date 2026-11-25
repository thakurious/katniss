# Almanac: build plan

Almanac turns this Omarchy laptop into an agentic workstation. It records every piece of technical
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
                 ┌───────────────────────── almanacd (Rust, systemd --user) ─────────────────────────┐
 Collectors      │                                                                                     │
 git reflogs ───►│  events ─► normalize ─► redact ─► store (SQLite: events, sessions, meetings, todos…)│
 gh (PRs)    ───►│                 │                                                                   │
 Claude Code ───►│                 ▼                                                                   │
 Codex       ───►│  job queue (power/network/idle aware) ──► LLM client (Haiku bulk, Sonnet synth)     │
 opencode    ───►│                 │                         ▲                                         │
 Cursor      ───►│                 ▼                         │                                         │
 calendar    ───►│  understand: session summaries, feature grouping, meeting notes, todos, day close   │
 screenshots ───►│                 │                                                                   │
 windows     ───►│                 ├──► vault writer ──► ~/Documents/Obsidian Vault/{Almanac,Daybook}  │
 terminal    ───►│                 ├──► index (FTS5 + vectors via Trowel `embed_texts`)                │
                 │                 ├──► Trowel extension (`?` Ask, Todos, Memory, Inbox, Today views)  │
 audio capture ─►│  meetings: pw-record ×2 ─► segments ─► whisper worker (spawned, exits) ─► notes     │
                 │                 ├──► Island activities (via Trowel)                                 │
                 │                 └──► MCP server (stdio, read-mostly) for Claude Code/opencode/…     │
                 └─────────────────────────────────────────────────────────────────────────────────────┘
 omarchy-shell bar widget "Almanac" (QML plugin): record button + state, talks to almanacd socket
```

Two repos, one direction of dependency:

- **Trowel** (`~/Projects/digup-linux`) stays standalone and AI-free. Its phases 11–13
  (`PHASE11-PLAN.md`) add generic extension points, then a redesign. Almanac uses them.
- **Almanac** (this repo) depends on Trowel only over Trowel's socket (protocol v4). If Trowel isn't
  running, Almanac still works (CLI, vault, MCP); the Trowel views and the Island simply aren't there,
  and search falls back to keyword-only.

### 0.1 Build order (both repos)

| # | Repo | Phase | Outcome |
|---|---|---|---|
| 1 | Trowel | 11 UX fixes + view split | Audit fixed; views are pluggable |
| 2 | Almanac | A0 bootstrap + spikes | Repo, CI, measured choices for audio and transcription |
| 3 | Almanac | A1 core | DB, job queue, scheduler, redaction, projects, CLI |
| 4 | Almanac | A2 collectors | Git, GitHub, all agent sessions, backfill |
| 5 | Trowel | 12 extensions | Protocol v4 |
| 6 | Almanac | A3 understanding | Summaries, features, index, usage guard |
| 7 | Almanac | A4 vault + Daybook | Obsidian notes, map, Daybook that survives a closed laptop |
| 8 | Almanac | A5 Trowel integration | `?` Ask, Memory, Inbox, Today |
| 9 | Trowel | 13 redesign | New look (Almanac views inherit it) |
| 10 | Almanac | A6 meetings | Bar button, capture, transcription, notes |
| 11 | Almanac | A7 todos | Todos view, reminders, Obsidian read-back |
| 12 | Almanac | **A12 Connectors + Settings (D24), moved before A8** | Jira, Slack, Gmail without an agent in the loop; a Settings page for agents and integrations |
| 12b | Almanac | A8 MCP + agent hooks | Memory inside every agent; agent inbox (now after A12) |
| 13 | Almanac | A9 proactive | Morning brief, pre-meeting brief, meeting auto-detect, time tracking, failed-command help |
| 14 | Almanac | A10 voice | Push-to-talk commands |
| 15 | Almanac | A11 hardening | 7-day soak, packaging |
| 16 | Almanac | (A12 connectors moved to row 12, D24) | |

Trowel phases 11–13 are **done and deployed** (2026-11-19): protocol v4 is real, so A5 builds against `~/Projects/digup-linux/EXTENSIONS.md`
(demo: `tests/ext-demo/demo.py`), not against a plan. Phases A0–A4 still don't need it (they use a mock for `embed_texts` and run without Trowel views).

### 0.2 Facts about this machine (verified 2026-11-18)

| Thing | Value |
|---|---|
| Hardware | Core Ultra 7 258V (4P+4E), Arc 140V (Vulkan via Mesa ANV), NPU, 30 GB RAM, laptop |
| Shell / WM | bash; Hyprland 0.56 (Lua config); omarchy-shell = Quickshell 0.3.1 |
| Audio | PipeWire 1.6.9 (Pulse compat); default sink `alsa_output.pci-0000_00_1f.3-platform-sof_sdw.HiFi__Speaker__sink`; `pw-record`, `pw-dump`, `ffmpeg` installed |
| Missing tools | `hypridle`, `ydotool`, `wlrctl` (don't depend on them) |
| Secrets | `secret-tool` (libsecret) present |
| Obsidian vault | `~/Documents/Obsidian Vault` (no community plugins; has `Daybook/2026/*.md` from Maestro and `Untitled.base`) |
| Existing Daybook | Maestro wrote `Daybook/YYYY/YYYY-MM-DD.md` with `<!-- maestro-daybook:DATE:start/end -->`; last entry 2026-09-22; `maestro-daybook.timer` is disabled and its service points at a stale AppImage mount. Almanac replaces it (D9) |
| Prior art (reference only, outdated and possibly buggy; don't port code wholesale, and both may be removed, see A4.6 / A6.11) | `~/Projects/meetnotes` (Python: ffmpeg/Pulse capture, faster-whisper, Google Calendar OAuth with its own client, Jira); `~/Projects/maestro/docs/DAYBOOK_FEATURE_PLAN.md` (Slack/Jira evidence rules; its Daybook output was **too short to understand** — see A4.3 depth rules); the installed `jankeesvw.meeting-recorder` bar widget (waveform UI reference); `io.github.thakurious.madwatch` (this user's own bar widget, structure reference) |
| Claude Code config dirs | `~/.claude` holds the sessions (`projects/<cwd-slug>/<uuid>.jsonl`); the omarchy account dir's `projects` is a **symlink to it**; `~/.claude_personal` has none. Files are pruned after 30 days (oldest 2026-10-26). T3 Code's Claude threads are the same files (`entrypoint:"t3-code"`). Details: `docs/SOURCES.md` (A0.4) |
| Codex | `~/.codex/state_5.sqlite` table `threads` has the expected columns but **0 rows** here (2026-11-19), no `sessions/` dir: nothing to collect, rollout format unverified |
| opencode | `~/.local/share/opencode/opencode.db`: use **`session_v2` + `session_message`** (JSON `data`; 93 sessions to 2026-11-18). The v1 `session`/`message`/`part` tables (63 sessions) end 2026-10-16 and are a subset |
| Cursor | `cursor-agent`: `~/.cursor/chats/<hash>/<uuid>/{meta.json,store.db}` (JSON message blobs + binary tree, last write 2026-09-28); T3's Cursor threads are in T3's DB; Cursor IDE `workspaceStorage` empty |
| T3 Code | `~/.t3/userdata/statev2.sqlite` (titles, projects, PR links, `nativeThreadRef.nativeId` = Claude session id); `state.sqlite` is the frozen v1 store |
| Code roots | `~/Projects`, `~/Work` (Trowel's `code_roots`), plus worktrees in `~/.t3/worktrees`, `~/Projects/*.worktrees` |
| Screenshots | `~/Pictures/` (`screenshot-YYYY-MM-DD_HH-MM-SS.png`) |
| GitHub | `gh` authenticated (verify `gh auth status` in A0) |
| Jira | `~/.config/jira-mcp/credentials.json` exists (used by meetnotes) |

### 0.3 Product rules (from the human)

1. Everything technical is logged, mapped in Obsidian, and answerable in detail ("when did I build X and
   what was in it").
2. Meetings on any platform are recorded from a **bar button**, transcribed **locally** (model loaded
   only while transcribing, then unloaded), and turned into notes and action items by AI.
3. Todos and memory search live in Trowel (as extension views; Trowel stays standalone).
4. It's a **laptop**: nothing may depend on running at night. Work closes when the machine is open.
5. **No work/personal split.** Projects are the only partition.
6. Power-user grade: direct, fast, keyboard-first, no bloat, every edge case handled.

---

## 1. Cross-cutting design

### 1.1 Process model

| Process | Lifetime | Job |
|---|---|---|
| `almanacd` | systemd user service, `Restart=on-failure`, `WatchdogSec=60` | collectors, store, scheduler, jobs, LLM calls, vault writer, Trowel extension connection, socket API |
| `almanac` | CLI, short-lived | status, doctor, search, ask, todo, meeting start/stop, jobs, backfill, config |
| `almanac-transcribe` | spawned per job, exits | runs whisper.cpp (and VAD/diarization) on one meeting; the only thing that loads the speech model |
| `almanac mcp` | stdio, spawned by agent tools | MCP server; talks to `almanacd` over the socket |
| bar widget | inside omarchy-shell | record button, live state |

Socket: `$XDG_RUNTIME_DIR/almanac/almanacd.sock`, newline-delimited JSON, same envelope and peer-uid
check as Trowel's PROTOCOL §1–2 (copy those rules; don't invent new ones). Socket activation via
`almanacd.socket`. Taking the activated fd needs one `from_raw_fd`, so the workspace lint is `unsafe_code = "deny"`
(not `forbid`) with a single audited `#[allow]` in `almanacd/src/systemd.rs`, as Trowel does (A1).

### 1.2 Paths

| What | Where |
|---|---|
| Config | `~/.config/almanac/config.toml` |
| Data | `~/.local/share/almanac/` → `almanac.sqlite`, `meetings/<id>/`, `models/`, `transcripts/` |
| Cache | `~/.cache/almanac/` |
| Runtime | `$XDG_RUNTIME_DIR/almanac/` |
| LLM auth | none of Almanac's own: Claude subscription via `CLAUDE_CONFIG_DIR` (§1.7); fallback key read live from `~/.config/opencode/litellm.key` |
| Google token | libsecret: `secret-tool store --label='Almanac Google' service almanac key google` |
| Vault root | `config.vault.path` (default `~/Documents/Obsidian Vault`), generated notes under `Almanac/` and `Daybook/` |

### 1.3 Days on a laptop (the "no night" rule)

- **Local day** with `day_starts_at` (default `04:00`): work at 01:30 belongs to the previous day.
- A day is `open` → `closing` → `closed` (table `days`). It may be **amended** after closing when late
  data arrives (a session that settles later, a meeting processed late): the Daybook region is rewritten
  and its header says "Updated HH:MM".
- **Closing triggers** (whichever comes first, each idempotent):
  1. **Wake / login / unlock** after the day boundary: logind `PrepareForSleep(false)`, session
     `Unlock`, or `almanacd` start. If yesterday (or any earlier open day) isn't closed, close it now.
  2. **Evening idle**: after 18:00, idle ≥ 20 min **and** on AC or battery ≥ 40 %: pre-close the
     current day (draft Daybook, marked "Draft"); the real close still happens on the next trigger after
     the boundary.
  3. **Lid close / suspend after 18:00**: logind `PrepareForSleep(true)` with an inhibitor delay lock
     (≤ 4 s, logind's `InhibitDelayMaxSec` default is 5 s): only **flush** (recordings, WAL checkpoint,
     collector watermarks). Never call the network in this window.
  4. **Manual**: `almanac day close [DATE]`, or ↵ on "Close today" in Trowel's Today view.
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
priority, attempts, next_at, needs JSON {network, ac_or_battery_pct, idle, trowel}, created_at, updated_at, error)`
(`lane` and `cancelled` added in A1: the runner claims per lane, and `almanac jobs cancel` needs a state).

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
- Display name: the repo name; editable (`almanac project rename`).
- **Unfiled**: sessions whose cwd isn't inside a repo (e.g. `~`, `~/.t3/scratch/...`). They're kept,
  summarized, searchable, shown in the Daybook under "Other", and may be **re-filed** when the
  summary names a project (A3.4).
- **Exclusions**: `config.projects.exclude = ["github.com/someorg/secret-repo", "local:/home/…"]`, or a
  file `.almanacignore` at a repo root (contents ignored; presence excludes). Excluded projects are never
  collected, not just hidden.

### 1.6 Redaction

Run on every text before it is (a) sent to an LLM, (b) written to the vault, (c) indexed.

- Same rules as Trowel's `clip/sensitive.rs` (Trowel PHASE11 §11.8): cards (Luhn), secrets (token
  prefixes, private keys, JWTs, high-entropy `key=value`). Replace with `‹redacted:card›`,
  `‹redacted:secret›`.
- Extra rules for code and sessions: `.env`-style lines (`^[A-Z0-9_]{3,}=.{8,}$` with entropy ≥ 3.5);
  connection strings (`postgres://user:pass@`, `mongodb+srv://`); `Authorization: Bearer …`.
- Never read file contents from `.env*`, `*.pem`, `*.key`, `id_*`, `credentials*.json`,
  `secrets.*` even when a session touched them; list them by name only.
- Corpus tests copied from Trowel's fixtures plus session-specific ones; gate: 100 % positives, 0 FP on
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
  plugins or skills (proved with a positive control, `docs/API-NOTES.md` §1). This matters: Almanac installs
  Claude Code hooks (A8.3), and its own calls must not trigger them.
- Success is `is_error:false`; **`subtype` is `"success"` even on errors**, so never key on it.
- `--no-session-persistence` keeps Almanac's own calls out of `projects/*.jsonl`, so the Claude Code
  collector never ingests them. Also run with cwd `~/.local/share/almanac/llm-runs/` and make the
  collector ignore that cwd as a second guard.
- `--tools ""` plus `--strict-mcp-config`: no tools and no MCP servers. Pure text in, JSON out. Voice
  commands (A10) are the one exception: they get an `--mcp-config` that exposes only Almanac's own
  action tools.
- Output: parse the JSON result envelope (`result`, `structured_output` when `--json-schema` is given,
  `usage`, `total_cost_usd`, `is_error`, `subtype`). Validate the structured output against the schema
  again in Rust. On a validation failure, retry once, then fail the job. Exact envelope fields (verified on
  a real run) are in `docs/API-NOTES.md` §1.
- Streaming (Ask): `--output-format stream-json --include-partial-messages`, forwarding text deltas to
  Trowel.
- **Account:** `config.llm.claude_config_dir`, **decided: the omarchy `personal` dir** (D17). This machine has several Claude Code config dirs
  (`~/.claude`, `~/.claude_personal`, `~/.local/state/omarchy/agents/accounts/claude/personal`).
  Almanac sets `CLAUDE_CONFIG_DIR` to the chosen one. `almanac doctor` checks that it's logged in with
  `claude auth status` (verified: prints JSON with `loggedIn`, `email`, `subscriptionType`; parse from the first
  `{`, because a dir without `.claude.json` prints a notice first).
- Startup costs about 1–3 s per process. Batch small items: up to 10 session summaries in one call,
  with an array schema.
- Model names: `config.llm.models.bulk = "haiku"`, `synth = "sonnet"` (Claude Code aliases, which
  resolve to Haiku 5.5 / Sonnet 5.5). Full IDs are also accepted.

#### Usage guard

Almanac must not eat the user's interactive budget.

- Before each job, read subscription utilization (5-hour and 7-day windows) and cache it for 60 s.
  Two verified sources (A0.5, `docs/API-NOTES.md` §1–2); normalize both to a fraction 0..1:
  1. Pre-flight: `GET https://api.anthropic.com/api/oauth/usage` with the config dir's OAuth access token
     (read at call time, never refreshed by Almanac) and `anthropic-beta: oauth-2025-04-20`; returns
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

- Every call records the provider, model, tokens and duration in `llm_usage`. `almanac costs` becomes
  `almanac usage`: calls per provider and purpose, plus Claude utilization history.

#### Fallback: Acme LiteLLM (OpenAI-compatible)

- Read from the user's opencode config at call time, never copied. The provider is `acme-litellm`
  in `~/.config/opencode/opencode.json`: `baseURL` `https://litellm.example/v1`, with the key in
  `~/.config/opencode/litellm.key` (`{file:…}` reference, mode 0600). Almanac parses opencode.json for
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
| Ask (numbered sources, `[n]` citations validated by Almanac) | sonnet / medium, streaming | text |
| Voice command planning | sonnet / low with Almanac's action MCP tools | tool calls |
| Backfill | haiku / low, throttled by the usage guard (no Batch API on a subscription) | JSON |

- **Citations** don't depend on API features. Documents are passed as `[1] <title, date>\n<text>`
  blocks, the model must cite with `[n]`, and Almanac checks every `[n]` refers to a given document
  (invalid ones are stripped and the answer marked "unverified" if none remain).
- Prompts start with a stable system prompt. Claude Code's own prompt caching applies; nothing else to
  manage.
- **Backfill reach (A0.4):** Claude Code session files exist only for the last ~30 days; older days rely on git, `history.jsonl` prompts,
  T3's DB, opencode and Cursor (`docs/SOURCES.md`). The dry run must say so.
- **Backfill pacing:** the default depth is **120 days** (D17) ≈ 400 sessions + 1 600 commits ≈ 80 batched calls. The usage guard
  spreads them over idle time while `u < 60 %`. `almanac backfill --dry-run` shows the call count and an
  estimated duration instead of dollars.

### 1.8 Search index

- `chunks(id, entity_type, entity_id, project_id, ts, title, text, hash)`; ≤ 1 200 chars per chunk with
  150-char overlap; every entity type produces chunks (session summary + key turns, commit groups, PRs,
  meetings by topic section, transcript windows, feature notes, day notes, todos).
- `chunks_fts` FTS5 (`tokenize = "unicode61 remove_diacritics 2"`), so romanized Hinglish and English
  match; Devanagari also indexes.
- Vectors: `chunk_vecs(chunk_id, vec BLOB fp16)` from Trowel's `embed_texts` (`texts` 1–64, each ≤ 8 KiB, `purpose`
  `"document"` or `"query"`; answers `{vectors:[base64 fp16 LE…], dim:768, model:"embeddinggemma-2"}`, or `not_ready` while the
  worker starts: retry after a second) (EmbeddingGemma 2,
  multilingual). Brute force in memory (same reasoning as Trowel D6: a few hundred thousand chunks × 768 ×
  2 B ≈ 300 MB at the extreme; realistic year ≈ 50 k chunks ≈ 75 MB).
- Retrieval: reciprocal rank fusion of BM25 and cosine (k = 60), then filters (project, date range,
  entity types) parsed from the question (A5.2), then recency boost (half-life 90 days) only when the
  question has no date.
- If Trowel isn't available: keyword only; the Ask answer says "(keyword search only)".
- Re-embed everything when Trowel's model changes (`embed_texts` returns `model`; store it per row).

### 1.9 Obsidian layout

```
<vault>/
  Daybook/2026/2026-11-18.md          # one per day; Almanac region + any Maestro region kept as is
  Almanac/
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

- **Frontmatter** on every note: `almanac_id`, `type` (day|project|feature|session|pr|meeting|person),
  `project`, `feature`, `date`, `tools`, `status`, `tags`, plus type-specific keys. Bases query these.
- **Links**: session → `[[Features/<p>/<f>]]`, `[[Projects/<p>]]`, `[[Daybook/…]]`; feature → its
  sessions, PRs, meetings; meeting → people, features mentioned; the graph view becomes the mind map.
- **Canvas** (`.canvas` JSON): project node in the centre, features in a ring (colour by status:
  active/merged/stale), PRs and meetings as small nodes attached; regenerated on feature change; node
  positions persisted (`canvas_layout` table) so the user's manual drags survive regeneration (only
  new nodes get placed).
- **Ownership**: Almanac writes only between `<!-- almanac:begin <section> -->` and
  `<!-- almanac:end <section> -->`. Text outside is the user's and is never touched. If a region's
  content hash differs from what Almanac last wrote (the user edited inside it), Almanac doesn't
  overwrite; it adds an Inbox item "You edited the generated part of X: Keep mine / Regenerate".
- Writes are atomic (write `.tmp` beside, `rename`). Never write while Obsidian Sync conflict files
  (`* (conflicted copy*`, `*.sync-conflict-*`) exist for that note; add an Inbox item instead.
- File names: sanitized (`/\:*?"<>|#^[]` removed), ≤ 120 chars, stable once created (renames tracked by
  `almanac_id`, found by scanning frontmatter at start).
- The vault is optional: with `vault.enabled = false` everything else works.

### 1.10 Privacy model

- Local first: raw transcripts, audio, session files and the DB stay on disk (`0700` dirs, `0600`
  files).
- What goes to Claude: redacted excerpts needed for the task (session prompts/answers, commit
  messages and stats, PR titles/bodies, meeting transcripts). Never: clipboard history, window titles
  (only per-project time totals), screenshots (only file names), file contents of secrets.
- Audio retention: `meetings.keep_audio_days = 14`, then audio is deleted and the transcript kept.
- `almanac forget <entity|project|date-range>` deletes from DB, index, vault regions (asks to confirm).

---

## A0. Bootstrap and spikes

**Goal:** a repo agents can build in, and measured answers to the risky choices.

### A0.1 Repo

- Cargo workspace (Rust stable, edition 2021), crates:
  - `almanac-core`: config, DB (rusqlite bundled, migrations), models, redaction, project resolution, day logic
  - `almanac-collect`: collectors
  - `almanac-llm`: Anthropic client, prompts, schemas, cost ledger
  - `almanac-index`: chunking, FTS, vectors, retrieval
  - `almanac-vault`: Obsidian writer, regions, Bases, Canvas
  - `almanac-audio`: capture, segments, transcription worker protocol
  - `almanac-trowel`: Trowel v4 extension client
  - `almanacd`, `almanac` (CLI + `mcp` + `transcribe` subcommands; one binary `almanac` plus `almanacd`)
- Dependencies allowed without asking: `serde`, `serde_json`, `toml`, `rusqlite`, `tokio`, `reqwest`
  (rustls), `zbus` (logind, NetworkManager, secrets), `notify`, `walkdir`, `chrono`, `chrono-tz`, `clap`,
  `thiserror`, `anyhow` (bins only), `tracing`, `regex`, `sha2`, `half`, `base64`, `hound` (WAV),
  `uuid`; approved later: `wayland-client`, `wayland-protocols` (D15). Anything else: ask the human (record in DECISIONS).
- CI: GitHub Actions `cargo fmt --check`, `clippy -D warnings`, `cargo test --workspace`; no
  network in tests (LLM client tested against a local fake server fixture).
- Systemd units in `packaging/`: `almanacd.service`, `almanacd.socket`. PKGBUILD later (A11).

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
   Trowel's `cpp/`), language `auto` and forced `hi`.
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
root = "Almanac"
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
model = "~/.local/share/almanac/models/ggml-large-v3-turbo-q5_0.bin"   # D13
vad_model = "~/.local/share/almanac/models/ggml-silero-v5.1.2.bin"
output_script = "roman"           # "roman" | "devanagari" | "as-spoken"

[backfill]
days = 120                         # D17

[worklog]
idle_stop_minutes = 15             # D22: a running timer stops at the last input after this long away (0 = never)
```

Validation errors make `almanacd` refuse to start with a clear message (and `almanac doctor`
explains).

### A1.2 Database (`almanac.sqlite`, WAL, `PRAGMA foreign_keys=ON`)

Migrations numbered in `crates/almanac-core/migrations/NNN_name.sql`, applied in a transaction, with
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
CREATE TABLE vault_files(almanac_id TEXT PRIMARY KEY, path TEXT, region_hashes TEXT, written_at INTEGER);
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

### A1.4 Socket API (`almanacd.sock`)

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

`almanac status | doctor | search <q> | ask <q> | day close [date] | daybook [date] --print |
standup [date] | todo [add|done|list] | meeting [start|stop|list|retry <id>] | jobs [list|retry|cancel] |
projects [list|rename|exclude] | backfill [--days N] [--dry-run] | usage | forget … | config check |
llm test` (one tiny call on each provider). Every command supports `--json`.

`doctor` checks: daemon reachable, DB integrity (`PRAGMA quick_check`), Claude Code logged in for the configured config dir, subscription utilization readable, LiteLLM fallback reachable (`GET /v1/models`), each collector's last success and error, vault path writable, Trowel reachable
and protocol ≥ 4, whisper model present, PipeWire reachable, disk free ≥ 2 GB.

### A1.6 Redaction module

As §1.6. Copy Trowel's fixture corpus into `crates/almanac-core/tests/fixtures/sensitive/` and add
session/code cases.

**Built 2026-11-19 (A1):** socket ops `hello`, `status`, `jobs_list`, `jobs_retry`, `jobs_cancel`; CLI `status`, `doctor`,
`config check|path`, `jobs list|retry|cancel`. The other ops and commands above arrive with the phase that owns their
data (search/ask A3–A5, todo A7, meeting A6, inbox/subscribe A5, day_close A4, ingest A8, projects/backfill A2,
usage/llm test A3). Idle detection (D15, approved) is still to build.

### A1 acceptance

Unit tests for config, migrations (0 → latest on an empty DB and on a fixture DB), project key
normalization (20 URL forms), day boundary (DST-less IST plus a DST zone test), job queue (dedupe,
backoff, conditions, crash recovery: kill -9 mid-job then restart → job requeued), redaction gate.
`almanacd` runs under systemd; `almanac status` and `doctor` work; a simulated suspend (send the
D-Bus signal on a test bus) flushes within 1 s.

---

## A2. Collectors

Every collector is incremental (watermarks), idempotent (`UNIQUE(source, source_ref)`), and survives
format changes: a parse failure on a record logs it, skips the record, increments
`collector_errors`, and if > 20 % of a run fails, posts an Inbox item "opencode collector can't read
the new format (v1.x). Almanac needs an update." Never crash the daemon.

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

- `almanac backfill --days 120 --dry-run`: counts commits, PRs, sessions, estimates tokens and cost
  calls, and expected duration under the usage guard, and prints a table.
- Without `--dry-run`: asks for confirmation in the CLI; from Trowel's Inbox: "Import 120 days of
  history: 1 600 commits, 400 sessions, ≈ 80 Claude calls over idle time. Import / Not now".
- Runs as low-priority bulk jobs under the usage guard (§1.7); applies results as they come; resumable.
- Days older than today are closed in order once their data is in; their Daybooks are written only if
  `backfill.daybooks = true` (default true for days without an existing Maestro Daybook; never
  overwrite a Maestro region).

### A2 acceptance

Against fixtures copied (and redacted) from this machine: each collector parses its fixture; incremental
runs produce no duplicates; a reflog with a rebase yields one logical change; a shrunk JSONL resets the
watermark; schema drift test (rename a column in the fixture) → Inbox item, no crash. Live: a commit,
a push, a PR, one session in each tool appear in `almanac status --json` within 1 min (5 min for PRs).


**Built 2026-11-20 (A2, branch `a2-collectors`).** What exists and where it differs from the text above (real data wins):

- **Job runner** (`almanacd/src/runner.rs`): lanes with capacities llm 3 / cpu 1 / io 1; a job starts when its `needs` hold; nothing
  starts while `sleeping` (or after a stop at shutdown); a job interrupted by sleep is released without costing an attempt; handlers
  only claim the kinds they run (`claim_where`). The first job kind is `collect`: one permanent row per collector
  (`collect:<name>`) that reschedules itself (`jobs::reschedule`), so after a suspend every overdue collector is due at once.
  Shutdown stops the runner and waits (≤ 5 s) before the final checkpoint.
- **Polling, not inotify.** Collectors run every 30 s (git, Claude Code + T3), 60 s (opencode, screenshots), 120 s (Codex), 300 s
  (Cursor, GitHub). Reflogs are read by byte offset, so a run with nothing new is a few `stat` calls; the "within 1 minute"
  acceptance holds without watching. `notify` can replace the timer later without touching the parsers.
- **First-run window.** A collector's first run imports the last 7 days (`INITIAL_DAYS`); `almanac backfill` will pass `backfill.days`.
  The exceptions are Claude Code and T3: Claude prunes sessions after 30 days, so they are imported in full the moment they exist.
- **Git:** reflogs of `HEAD` (main tree and each worktree), `refs/heads/**` (branch names and `branch_create`) and `refs/remotes/**`
  (`update by push`), plus a 15-min `git log --all` sweep. Rewrites: same `patch-id` (newest committer time wins) or `commit (amend)`
  sets `commits.superseded_by`, so a rebase counts once. `commits.committed_at` is new (migration 002). Caveat: `git log --since`
  stops at the first commit older than the cutoff, so the sweep can miss commits behind an old-dated HEAD; the reflogs don't.
- **Claude Code + T3:** per-file watermark `(inode, byte offset)`; tokens are summed per file (main + each subagent) in
  `sessions.meta.tokens_by_file`; prompts/answers go to `session_turns` (redacted, 2 000/3 000 chars); sessions in Almanac's own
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
- **CLI/socket:** `projects_list|rename|exclude` (exclusion stops collection; earlier data stays until `almanac forget`), `status`
  gains `collectors`, `events_today`; `almanac backfill [--days N] [--dry-run]` counts from the sources read-only and estimates
  `claude -p` calls (sessions ÷ 10 + (commits + PRs) ÷ 40, Haiku) plus the Sonnet Daybook calls A4 may add. The real import refuses
  until A3 provides the summary jobs.

---

## A3. Understanding

### A3.1 LLM client (`almanac-llm`)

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

After each entity write/update: chunk (§1.8), FTS insert, enqueue `embed` job (batches of 64 via Trowel).
Deleting an entity cascades chunks.

### A3 acceptance

Golden tests: 10 recorded sessions → summaries validated against schema (fake server). Feature grouping
on a fixture month of this user's real activity (redacted) — a human labels the expected grouping for
20 items; ≥ 85 % agree. `almanac search "mandate"` returns the AD-1483 work (fixture). Cost of a typical
day measured and recorded in PROGRESS (target: bulk work ≤ 5 % of the 5-hour window on a normal day).

**Built 2026-11-23 (A3, branch `a3-llm`), and where it differs from the text above:**

- **`almanac-llm`** drives `claude -p` as `docs/API-NOTES.md` §1 says, with `--output-format stream-json --verbose` for every call (the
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
- **Index** (`almanac-index`): sessions (summary fields + first five prompts + last answer), commits, PRs → ≤ 1 200-char chunks with 150 of
  overlap, redacted first, one entity hash per chunk set, so a run with nothing new writes nothing. Search: every word as an FTS5 prefix
  (AND, then OR), BM25 with the title weighted 4×, one hit per entity, filters project/date/kind. **Not done: vectors** (`embed` job, needs
  Trowel's `embed_texts`, so A5); `almanac search` says "keyword search only".
- **CLI:** `almanac usage [--days N]` (utilization, where each class of call would go, pending summary/grouping calls, what was sent),
  `almanac search`, `almanac features`, `doctor`'s `utilization` check is live.
- **Not done:** the real `almanac backfill` (it must make collectors import `backfill.days` of history, which needs a socket op; it still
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
Almanac region below. Content (Sonnet, from the day's structured data; every claim carries a link or SHA):

```markdown
<!-- almanac:begin daybook -->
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
<!-- almanac:end daybook -->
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
stored in `days.standup` for the Island's **Copy standup** button and `almanac standup`.

### A4.4 Day-close pipeline

`day_close(day)`: sweep collectors → wait/settle sessions (summarize the unsettled ones up to the day end)
→ feature updates → meetings check → Daybook generation → vault write → index → Island + Inbox. Each
step is a job keyed by day; re-running is safe.

### A4.6 Retire the Maestro Daybook

After the A4 acceptance passes and the human has read a week of Almanac Daybooks: ask, then remove
`~/.config/systemd/user/maestro-daybook.{service,timer}` (`systemctl --user disable --now` first; it's
already disabled and its `ExecStart` points at a stale AppImage mount). Existing Maestro regions in old
Daybook files stay untouched. Removing the Maestro app or repo itself is the human's call.

### A4 acceptance

On a fixture day, the generated vault matches golden files (normalized for timestamps). Manual: edit text
outside a region and regenerate → user text intact; edit inside → Inbox item, no overwrite. Laptop
scenario test (scripted): set the clock past the boundary with the daemon suspended (simulate
`PrepareForSleep`), resume → yesterday closes within 90 s with network, or when the network returns.


**Built 2026-11-23 (A4, branch `a4-vault`), and where it differs from the text above:**
`almanac-vault` has the writer (regions, atomic writes, edit detection, id-based rename tracking, sync-conflict stop, name
clashes become `name (2).md`, redaction on every write), the note renderers (Home, Project, Feature, Session, PR), Bases, Canvas
(positions kept in `canvas_layout`, read back from the file before each rewrite), the Daybook module and the sync that writes it all.
Differences: PR notes are named `PR 1398 <title>` (a `#` can't appear in a wikilink target); no template engine and no model for the
non-Daybook notes (their wording is the A3 summaries'); project folders get `(owner-repo)` appended when two projects share a name.
The Daybook model answers in JSON whose every claim carries references (`S1` session, `C3` commit, `R2` PR, `F1` feature) that the
input defined; unknown references are dropped and the Markdown is rendered in Rust, so every link points at something that exists.
A session belongs to the day it started; one picked up on a later day is a stub ("RESUMED") there, so a Daybook never retells old work.
Day close (`dayclose` job): past days oldest first, one Sonnet call each; evening draft (after 18:00, idle 20 min, AC or ≥ 40 %);
amend of a closed day when its evidence changed (≥ 30 min after close, hourly at most); only days from `dayclose.auto_from`
(3 days back at first start) close on their own, older ones with `almanac day close DATE`, so a backfill never spends Sonnet unasked.
Wake, unlock and network-up bring the sweep forward. `almanac day close|list`, `almanac standup`. Tests: golden vault files for the
fixture (`UPDATE_GOLDEN=1` rewrites them), Maestro-region preservation, user edit → Inbox, and a daemon test where the lid opens and
yesterday's Daybook is written (≈ 0.2 s with a fake `claude`; the budget is 90 s).

---

## A5. Trowel integration (Trowel Phase 12 is done: protocol v4)

Almanac connects to Trowel as extension `almanac` (managed: `~/.config/trowel/extensions/almanac.toml`
with `exec = ["almanac", "trowel-ext"]` and `autostart = true`, written by `almanac setup trowel` after asking).
Wire facts from `EXTENSIONS.md` that the rest of this section relies on: `hello` with `protocol:4,
client:"extension"`, then `ext_register`; the envelope's `id` is Trowel's request id, so **the extension's own id
field is `ext`** (`[a-z0-9][a-z0-9.-]{2,63}`); `ext_query` answers are `ext_rows` that **append** (the last carries
`done:true`, later answers add rows), whereas `ext_view_rows` **replaces** the whole list (`status` is the footer text); a
text preview is fed by `ext_text` deltas; rows carry at most 12 actions with `keys` from a fixed set; and everything Almanac
registered vanishes the moment the connection closes (that is the "killing `almanacd` removes everything" acceptance).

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
4. Stream to Trowel (`ext_text`); citations rendered as superscript numbers; the row's actions:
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
The Island shows a small "Almanac · 2" badge activity when the Inbox has items needing a decision
(not for warnings); click opens the Inbox view.

### A5 acceptance

With Trowel 12 running: all registrations visible; `?` answers a fixture question with correct citations;
killing `almanacd` removes everything from Trowel within 1 s; Trowel keystroke budgets hold with the
global `memory` source on.

**Built 2026-11-23 (A5, branch `a5-trowel`), and where it differs from the text above:**
The extension is the `almanac trowel-ext` process (managed by Trowel, written by `almanac setup trowel`), not a connection held by
`almanacd`: it asks `almanacd` for everything, so a daemon restart doesn't drop Trowel's registrations. Ask streams from `claude -p`
(`stream-json`) with `[n]` markers that Almanac validates (API-NOTES: Streaming), not API document blocks; it starts on ↵, never on a
keystroke, and the `?` row's Ctrl+K lists "Open source 1–3". "From your work" uses keyword search only (a vector would miss its 120 ms
deadline). The Inbox view answers `feature_guess` (yes / new feature / skip), `vault_edit` (keep / regenerate), dead jobs (retry) and
dismissals. The Island shows "Almanac · N" for open questions; opening the Inbox from it needs a Trowel op that doesn't exist yet.
Acceptance differs on one point: stopping `almanacd` leaves Almanac registered in Trowel with empty rows and a status line saying
Almanac isn't answering (it comes back by itself); stopping the extension process removes everything at once, as Trowel guarantees.
Request fields that would collide with the envelope's `id` are named otherwise (`entity`, `item`, `ask`). `almanac ask` is the same
answer in the terminal. Not built: "Ask about this", re-file / merge in Memory, the Daybook-ready Island notice, features and day notes as
chunks. Tests: `crates/almanac/tests/trowel_ext.rs` (real `almanacd` + the extension + a fake `troweld`), mock-based unit tests for the
client, the embed job, hybrid ranking, the question parser, Ask and the inbox ops.

---

## A6. Meetings

### A6.1 States

`idle → recording → stopping → queued → transcribing → cleaning → summarizing → done`, plus
`failed(step, error)` (retryable), `discarded`. Persisted in `meetings.state`; the daemon resumes any
non-terminal state on start.

### A6.2 Bar widget (`io.github.thakurious.almanac`, omarchy-shell plugin)

- Manifest like `jankeesvw.meeting-recorder`'s: `kinds:["bar-widget"]`, default section right.
- Idle: a small dot icon (theme `muted`). Click → start. Right-click → menu: "Start recording",
  "Start for <next calendar event>", "Open last meeting", "Settings".
- Recording: red dot + elapsed `12:41` + two 4-bar level meters (me / them) updated at 10 Hz from the
  `meeting` subscription; click → stop (single click; no confirm, because stopping is non-destructive).
  Middle-click → **discard** (asks once via the Island: "Discard this recording? Discard / Keep").
- Processing: a spinner + step name ("Transcribing 42 %"); click → opens the meeting in Trowel when done.
- Daemon unreachable: grey dot with a tooltip "Almanac isn't running"; click runs
  `systemctl --user start almanacd`.
- Global shortcut (Hyprland Lua bind, added by `almanac setup keys` after asking): `SUPER+ALT+R` toggles
  recording.
- The Island mirrors the state (compact: "● 12:41 Weekly sync", expanded: Stop / Discard / Mark moment).

### A6.3 Capture

- Two `pw-record` children (per A0.2 results): `me` (default source) and `them` (default sink monitor),
  16 kHz mono s16 to stdout; Almanac reads both and writes **30 s WAV segments** per track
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

### A6.5 Transcription worker (`almanac transcribe <meeting_id>`)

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
date given in the prompt; Almanac re-validates (`due` must be ≥ meeting date).

### A6.8 Outputs

- Vault note `Almanac/Meetings/YYYY/YYYY-MM-DD HHMM <title>.md`: frontmatter (attendees, duration,
  platform, project links), Summary, Decisions, Action items (as `- [ ] text — owner · due <!--t:ID-->`),
  Open questions, Topics with timestamps, Speakers table (editable names), Transcript (collapsed callout,
  cleaned text with timestamps), link to audio while retained.
- Todos inserted (A7). Owner `me` → status `open`; another person → `waiting`; `unknown` → `open` with
  "(owner unclear)".
- Events, chunks, Daybook amendment if the day is closed.
- Island: "Notes ready: Weekly sync · 4 action items" → Open / Todos.

### A6.9 Meeting UI in Trowel

`meetings` view (command "Meetings"): list by date with duration and state; preview = notes; actions:
open note, retry failed step, re-summarize (e.g. after fixing speaker names), delete audio now, forget
meeting.

### A6.10 Calendar (REMOVED, D23: the human doesn't want Google Calendar; the text below is history)

Port meetnotes' Google OAuth (desktop loopback flow, PKCE, its own client id from
`~/Projects/meetnotes/src/meetnotes/google/client_secret.json`, scope `calendar.readonly`) to Rust with
`reqwest`. Token stored in libsecret. Poll `events.list` for today and tomorrow every 10 min while online;
cache in `calendar_events` (add migration). `almanac calendar login` runs the flow.

### A6.11 Retire meetnotes

meetnotes is outdated and may have bugs: use it only to read how its Google OAuth client and calendar
calls were set up, never as a dependency. After A6 acceptance, ask the human whether to delete
`~/Projects/meetnotes` and `~/.local/share/meetnotes` (back up `google_token.json` first only if A6.10 still
needs its client id).

### A6 acceptance

Scripted: play a known WAV through the speakers while recording → transcript matches the reference within
the A0.3 accuracy; device switch mid-recording → one continuous meeting; `kill -9` almanacd while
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
with a note, same item = same todo), an `events` row, search chunks (summary first, then the transcript), `almanac meeting
list|show|retry|resummarize|delete-audio|forget`, the daemon ops `meeting_list|get|do`, and Trowel's Meetings view (rows by day,
progress, Stopped / In progress chips, actions per state). **Not built (step 2):** capture inside the daemon (A6.3), the bar widget
reading the daemon (A6.2), Island mirror and "Mark moment", auto-stop, calendar (A6.10), speaker names and voiceprints (P-D14), the
Daybook's Meetings section, retention (D20), retiring meetnotes (A6.11).

---

## A7. Todos

### A7.1 Model and rules

- Sources: meetings (A6), session follow-ups (only when the summary marks them as actionable for the user,
  confidence ≥ 0.8), manual adds (Trowel, CLI, voice), Obsidian checkboxes the user writes in
  `Almanac/Todos.md` "Inbox" section.
- Dedupe: new todo vs open todos of the same project/person: embedding cosine ≥ 0.88 or same
  normalized text → mark `dedupe_of`, show as one row with "also mentioned in …".
- Due dates: date only (no times) unless the source gives a time.
- Overdue and due-today reminders: at the morning brief (A9.1) and once at 16:00 via the Island (only
  for due-today items still open).

### A7.2 Trowel Todos view

- Chips: Open · Waiting on · Done · All. Groups: Overdue, Today, This week, Later, No date.
- Row: text, subtitle "project · from Weekly sync · Ronan", accessory due chip (warn when overdue).
- Keys: ↵ toggles done (with a 3 s undo toast), Ctrl+↵ opens the source (meeting note at the timestamp,
  or session note), Ctrl+E edit (form preview: text, owner, due, project), Ctrl+N new (form),
  Ctrl+Delete drop, Ctrl+K: snooze to tomorrow / next week, change owner, move project, copy.
- Typing filters; typing `+ text` and ↵ adds a todo directly (`+ send invoice to ronan fri` → due
  parsed from the trailing date word, shown live in the preview before ↵).

### A7.3 Obsidian two-way (checkbox state only)

`Todos.md` is generated with `- [ ] text <!--t:ID-->`. A watcher on the vault file: when the user ticks a
box in Obsidian (or in a meeting note), Almanac reads the state by ID and updates the DB, then
regenerates. Text edits in Obsidian are ignored (and reverted at the next regeneration) except in the
"Inbox" section, where new lines become new todos.

### A7 acceptance

Unit tests for dedupe and date parsing; trace tests with the Trowel demo harness for the view; tick in
Obsidian → DB updated within 3 s.

**Built 2026-11-23 (A7, branch `a7-todos`), and where it differs from the text above:**
The list is Almanac's own (D19 amendment): every todo has its own id and words; a Jira key is the `jira` alias (found in the text, or given),
searchable and shown, never the name. Todos are chunks in the search index (kind `todo`), so Trowel's Ask and "From your work" find them by
ticket number. Sources built: manual (Trowel `+ text`, the form, `almanac todo add`), Obsidian lines, and **suggestions from session
follow-ups**: instead of making todos on the summary's say-so (the summary has no "actionable" mark or confidence, and 107 sessions of the
last week have follow-ups), each follow-up of the last 10 days becomes a `suggested` todo that waits under the Suggested chip for a yes
(↵ adds, Ctrl+Delete dismisses; a dismissed one is never offered again; summariser caveats like "not captured here" are skipped).
Meeting todos arrive with A6; Jira/Slack/Gmail with A12. Dedupe is by normalized text or ≥ 85 % shared words (cosine over todo vectors is
not used yet): a manual repeat returns the open todo, an automatic one is stored under it and the row says "also mentioned in …".
Due dates are date-only and parsed from words (`fri`, `tomorrow`, `+3d`, `next week`, `12 dec`, ISO), including a trailing one in `+ text`.
Trowel: command and view **Todos** (chips Open · Waiting on · Done · Suggested · All; groups Overdue / Today / This week / Later / No date;
rows say project · where it came from · owner · Jira alias · "also mentioned in"; ↵ done, Ctrl+↵ opens the session, Ctrl+E edits in the form,
Ctrl+Delete drops, Ctrl+K snoozes to tomorrow / next week, marks waiting, copies; the first row is a New todo form; `+ text` shows the date it
understood before ↵). Differences: the 3-second undo toast is not possible (toasts have no button), so a done todo is undone with ↵ in the Done
chip; Ctrl+N works only on the New row. `Almanac/Todos.md` is written in due groups with `<!--t:ID-->` markers; `almanacd` looks once a
second at the file and at the todos table, so a tick in Obsidian reaches the database and a change from Trowel reaches the file within
seconds (shown: the tick arrives in under 4 s in the end-to-end test); text edits inside the generated part are replaced, and lines written
below it become todos once each. The Island posts "N todos due today" once after 16:00. `almanac todo add|list|done|reopen|waiting|drop|snooze|edit`.

---

## A7b. Time and the work log (D22)

Built 2026-11-25 (branch `a6b-worklog`), after the human asked for daily work logging and time tracking on todos.
- **Data:** `time_entries` (migration 11): `todo_id`, `day`, `started_at`/`ended_at` (a running timer has no end), `seconds`, `note`,
  `source` (`timer`, `manual`, later `jira` with `external_id`), `auto_stopped` (`idle` or `sleep`). One running timer at a time
  (a unique index). `almanac-core::worklog` has the rules and `parse_duration` (`1h 30m`, `90m`, `1.5h`, `1:30`, `45`).
- **Daemon:** ops `time_start`, `time_stop`, `time_running`, `time_add`, `time_update`, `time_delete`, `time_day`; `todo_*` answers carry
  `time {total, today, running_since}`. `almanacd/src/worklog.rs` stops a timer when the person has been idle for
  `worklog.idle_stop_minutes` (not while a call is being recorded) and when the laptop sleeps, and hands the notice out once.
- **CLI:** `almanac time start|stop|status|add|log|edit|rm`.
- **Trowel:** on a todo, `Ctrl+T` starts the timer (or, while it runs, asks "what did you do?" and stops it) and `Ctrl+L` logs time
  by hand; the row shows "● Timing" or the total, the preview a Time line. New command and view **Work log** (Today · Yesterday · This
  week; rows by day with the day's total; ↵ edits an entry, Ctrl+Delete deletes it with an Undo). The Island counts the timer up with
  a Stop button, and after a stop says what was logged with "Add a note".
- **Later:** suggested entries from sessions/commits/meetings need A9.4; Jira worklog sync is A12; a Daybook "Time" line comes with A9.4.

## A8. MCP server and agent hooks

**Rebuilt 2026-11-25 (human): a full, provider- and model-agnostic MCP with everything Almanac has access to; see `docs/MCP.md`.**
The first draft below this note (7 tools) is superseded.

### A8.1 `almanac mcp` (stdio), as built
- `almanac mcp` serves MCP over stdio for any client. It holds no data: each tool asks `almanacd` through a connection whose `hello`
  says `scope: "agent"`. The daemon (`almanacd/src/agent.rs`) allow-lists ops per class (read; write when `mcp.allow_writes`;
  record when `mcp.allow_recording`), refuses everything else with `forbidden` (confirming or discarding a pending action,
  settings, sign-ins, purging, resolving Inbox items, jobs, Ask), and stamps `created_by = agent:<client name>`.
- 48 tools (`almanac mcp tools`): work history (search, entities, session turns, commits, PRs, features, project context, days,
  activity), todos, time, meetings and transcripts, Inbox, Slack/Gmail/Jira local stores, pending actions (read only), status;
  writes to Almanac's own data; `compose_mail` and `comment_on_jira` make previews only (A12). New daemon read ops:
  `features_list`, `day_get`, `project_context`, `activity`, `slack_followed|search|thread`, `mail_search|thread`,
  `jira_issues|issue`, `session_turns`, `commits_list`, `prs_list`; `search` also takes day words for `since`/`until`.
- Output: every string redacted again, capped at `mcp.max_result_bytes` (default 20 KB) by dropping list tails or cutting text,
  with `_truncated`. Tools carry MCP `annotations`; arguments are validated against strict schemas first.
- Settings (Almanac settings → Agents): `mcp.allow_writes` (default on), `mcp.allow_recording` (default off).
- Not built: an `ask` tool (it would spend the person's model subscription on a question the calling agent can answer itself
  from `search_memory`), an HTTP transport (stdio is local-only and needs no listener), live Slack/Gmail/Jira calls (tools read
  Almanac's stores), resources and prompts.

### A8.2 Registration (`almanac setup mcp`, asks first), as built
Shows the change for Claude Code, Codex, Cursor and opencode; `--agent X --apply` makes it after asking, with a
`.bak.almanac-<ts>` backup. Nothing is registered by default (D24 amendment 2: nothing is attached to opencode unasked).

### A8.3 Agent inbox via hooks (not built)
Claude Code `Notification`/`Stop` hooks, the Island "needs you" activity with Focus, and the Codex/opencode equivalents are
unchanged below and still to do; they are hooks, not MCP, and edit the agents' settings.

- Claude Code `Notification` and `Stop` hooks (user settings, both config dirs; asks first) run
  `almanac ingest agent_notify --tool claude --cwd "$PWD"` with the hook JSON on stdin.
- Almanac posts an Island activity: "Claude needs you · digup-linux" with **Focus** (finds the window
  by PID ancestry or title via `hyprctl clients -j` and `hyprctl dispatch focuswindow pid:<pid>`) and
  **Dismiss**. `Stop` events with an error status become Inbox rows.
- Same for Codex (`notify` config hook) and opencode (plugin event hook) if they support it (verify in A0.4).

### A8 acceptance
Shown by the end-to-end test `any_agent_can_read_everything_through_the_mcp_and_can_only_ask_for_what_needs_the_person`
(a real `almanacd`, a real `almanac mcp` process speaking JSON-RPC, seeded Slack, mail and Jira): a search finds a session,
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

- Bash hook installed by `almanac setup shell` (asks first): appends to `~/.bashrc` a
  `PROMPT_COMMAND` function that, when the last command's exit code ≠ 0 and it ran ≥ 1 s and isn't in an
  ignore list (`grep`, `test`, `[`, `false`, `diff`, `git diff`, `ls`), sends
  `{cmd, exit, cwd, duration}` to `almanac ingest terminal_fail` in the background (no output, no delay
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

- Hold `SUPER+ALT+Space` (Hyprland `bind` + `bindr` for release) → Island shows "Listening…" with a level
  meter; release → stop.
- Transcribe with a small model (`base`/`small` multilingual via the same worker, kept warm for 5 min
  after use, then the process exits).
- Sonnet with tools (low effort, `tool_choice: auto`, `strict: true`):
  `timer_start{text}`, `launch_app{query}`, `system_toggle{id}` (Trowel's D31 allow-list ids only),
  `todo_add{text,due?}`, `search_memory{q}` (answer spoken back as Island text, not audio),
  `meeting_start/stop`, `open_note{query}`, `run_claude{prompt, cwd?}` (opens a terminal with Claude Code;
  always confirm).
- Execution goes through Trowel ops (Trowel exposes these already: timers, apps, system commands) or
  Almanac's own ops.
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
- **Soak:** 7 days of normal use with `almanac doctor` clean every day, no job stuck > 1 h, DB < 500 MB,
  memory of `almanacd` < 250 MB RSS steady, zero crashes in `coredumpctl`.
- **Packaging:** PKGBUILD (`almanac-git`), systemd units, `almanac setup` (interactive; each step asks:
  service, Trowel extension, bar widget plugin copy, Hyprland binds, MCP registration, Claude hooks, bash
  hook, calendar login), `almanac uninstall [--purge]` reverting each.
- Maestro and meetnotes retirement happen earlier (A4.6, A6.11).

---

## A12. Connectors and Settings (D19, D24)

**Order (human, 2026-11-25): built next, before A8.** Goal: Jira, Slack and Gmail keep the Todos list (A7) and the work log (A7b)
current, **without a coding agent in the loop**, and one Settings page in Trowel manages the agents and the integrations.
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
  shown in Trowel with exactly what will be sent; it is sent only on ↵, and only if write-back is switched on for that integration.
  The client code allow-lists the read calls it makes, so a bug cannot post.
- Redaction before every model call and index write; tokens are read at call time and never printed or logged; a revoked token is an
  Inbox warning, not a crash; each integration can be purged (todos kept, source text removed) with one command.

### A12.1 Settings (Trowel view "Almanac settings") and the agents
- **Where:** a new Almanac extension view (Trowel stays free of Almanac code), command **Almanac settings**, sections *Agents*,
  *Integrations*, *Meetings and time* (auto-detect mode, idle stop minutes) and *Usage*. Forms use the existing field kinds.
- **Storage:** the human's `config.toml` is hand-edited and has comments, so Settings never rewrites it. It writes
  `~/.config/almanac/settings.toml` (a plain serde overlay, no new dependency) that wins over `config.toml` key by key; Settings shows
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
- **Acceptance:** change primary and backup in Trowel, and the next job goes to the new primary (shown in `llm_usage.provider`);
  a bad value is refused; with the primary failing, the backup answers; with both failing, jobs wait and the Inbox says why.

**Built 2026-11-25 (branch `a12-settings`), what differs from the text above:** (1) `llm.primary` (`claude-code` | `opencode`) and `llm.backup`
(`opencode` | `claude-code` | `none`) are new keys; the opencode agent's provider and model are the existing `llm.fallback.opencode_provider` /
`llm.fallback.model` (no key was renamed, so `config.toml` stays valid; `fallback.enabled = false` also makes opencode unusable). Defaults are
Claude primary and opencode backup (D24 amendment 2). (2) A failing primary now hands the call to the backup; before, only a rate limit or high
usage did. The Claude usage guard applies whenever Claude is the one asked, as primary or as backup. (3) opencode is called directly when its
provider has `baseURL` and `apiKey` (as before), otherwise through `opencode run --standalone --format json` with a private `OPENCODE_DB` in
`llm-runs/` (API-NOTES §4); never through opencode's background service. `llm_usage.provider` is `claude`, `litellm` (opencode through its
endpoint, the old name kept so history lines up) or `opencode` (through `opencode run`). (4) Settings keys are an allow-list in
`almanac-core/src/settings.rs`; the daemon applies the `[llm]` section live (`Daemon::llm()`), the others are marked "after a restart". Setting
the primary to the backup's agent swaps the two in Trowel. (5) The Settings view has the chips Agents, Meetings and time, Usage; *Integrations*
joins with A12.2. (6) The Test button is `agent_test`, one real call to that agent only, recorded as `settings-test`; `almanac settings
list|set|reset|test` does the same from the shell; `almanac doctor` has an `agents` line.

### A12.2 Jira (first; the credentials exist)
- **Client:** Jira Cloud REST v3 over HTTPS, using `~/.config/jira-mcp/credentials.json` (host, email, API token, read at call time and
  not copied). `daily_worklog_limit_hours` is honoured for write-back. No MCP, no agent.
- **Selection:** projects and/or a JQL, set in Settings; default JQL is `assignee = currentUser() AND statusCategory != Done`.
- **In:** issues assigned to me create or link a todo (`source = jira`, the key as the `jira` alias, URL, status, due date, estimate);
  an issue that leaves my queue proposes closing the todo (never silently). My comments and worklogs (and their issue keys) are
  Daybook evidence, and a todo's time entries and Jira worklogs are the same rows (`time_entries.source = 'jira'`, `external_id`).
- **Out (confirm first):** *Log my time to Jira* (the entries of a day not yet sent, as one preview), *Transition the issue* when a todo is
  done, *Comment*. Each is a pending action in the Inbox until ↵.
- **Acceptance:** with a fake Jira, an assigned issue becomes one todo (run twice: still one); a worklog written in Almanac appears once
  in Jira and a worklog made in Jira appears once as an entry; nothing is sent before ↵; a 401 gives an Inbox warning.

### A12.3 Slack
- **Transport (the human asked to reuse the Slack MCP the agents use; Almanac becomes an MCP *client* itself, so still no agent):** the
  small MCP stdio client Almanac needs for A8 anyway (initialize, tools/list, tools/call) is built here and used to run the human's
  existing local server `~/.local/share/slack-mcp` (`uv run --directory … slack-mcp-server`). **Read tools only are called:**
  `slack_status`, `slack_find_user`, `slack_list_channels`, `slack_history`; `slack_post_message`, `slack_dm` and `slack_upload` are
  never called except by a confirmed write-back.
- **Known cost of this transport (human to confirm, D24):** that server uses the signed-in Slack *desktop* session (the `xoxc` token and
  `d` cookie), not a Slack app. It works today with no admin approval, but it needs Slack Desktop signed in, can break when Slack changes
  its storage, and reverses the earlier rule "never Slack Desktop cookies" (the human's own tool on the human's own session, read-only).
  It has no search or mentions call, so Almanac reads the history of the channels and DMs the human selects and finds mentions itself.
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
  messages arrive. Tracked conversations are also searchable in Trowel's Ask, with the same redaction as everything else.
- **Transport limits to fix first:** the existing `slack-mcp` has `slack_history(channel, limit)` only: no "since" parameter, no thread
  replies, no search. Tracking needs `conversations.history` with `oldest` and `conversations.replies`. Either `slack-mcp` gets those tools
  (it is the human's own tool: **ask before changing it**) or Almanac calls the Slack Web API itself, which with the desktop session means
  Almanac would read that session on its own (more fragile, and the privacy rule change of D24 then applies to Almanac's own code), or
  the Slack-app route is used. Decide at the start of A12.3.
- **A Slack MCP for any agent:** possible, in two parts. (1) The existing `slack-mcp` (stdio) is already usable by any agent that can
  register an MCP server (opencode has it). (2) A8's Almanac MCP gets Slack tools that read *Almanac's own local store* ("what did X say
  yesterday", "my DMs with X this week"): offline, fast, redacted, and with no Slack session needed at query time. Posting stays out of
  any general MCP by default: a tool that posts as the human is only offered when the human switches it on in Settings, and from Almanac
  it still goes through the confirm-first preview.
- **Claude's own Slack connector cannot be used by Almanac:** its sign-in belongs to Claude and works only inside Claude, and Slack's official
  MCP server accepts only registered apps. Not available to Almanac; it stays useful inside Claude sessions.
- **Acceptance:** with a fake Slack, a tracked DM and a tracked channel sync incrementally (twice: no duplicates); an untracked conversation is
  never read; after a simulated closed laptop the missed messages are read once; the Daybook section lists the day's items with links and
  is unchanged on a second close; the Almanac MCP's Slack tools answer from the store with Slack unreachable.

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
  by Almanac's instance and recommended for agents' instances.

**Done 2026-11-25 (human said go ahead): `slack-mcp` extended.** New read tools `slack_conversations` (public, private, group DMs and DMs; joined by
default; people's names resolved), `slack_messages` (since/until as epoch or ISO date, paging cursor, user names, thread info, reactions, files,
bot text from attachments, permalinks; `oldest` always sent with 6 decimals), `slack_replies`, `slack_search`, `slack_user`; matching CLI commands;
`SLACK_MCP_READONLY=1` removes the three write tools and makes the client refuse every non-read Slack method. Existing tools unchanged. Offline
tests: `uv run python tests/test_client.py` (5 checks). Live, through the MCP protocol with the read-only switch: no write tool listed, 127
conversations (59 of 61 DM names resolved), search, messages since 2026-11-23 with names and permalinks all work. Not tried live: `slack_replies`
(the DM had no thread; the replies call itself worked in the audit), paging past 200 messages. Backup of the old tool:
`~/.local/share/slack-mcp.bak.almanac-20261125-133348.tgz` (restore with `tar xzf … -C ~/.local/share`). Registrations of the server in the agents'
configs are untouched: Almanac will start its own instance with `SLACK_MCP_READONLY=1`; the human may add that variable to the `slack` entry in
`~/.config/opencode/opencode.json` for agents (asked, not done).

### A12.4 Gmail
- **Client:** Gmail REST with the narrowest scope that works: `gmail.readonly` (write-back later asks for `gmail.modify` separately).
  Google sign-in: loopback redirect with PKCE and the refresh token in the keyring (`secret-tool`), using the OAuth client that already
  exists on this machine (`~/.gmail-mcp/gcp-oauth.keys.json`, project `acme`, desktop type): **ask before copying it** to
  `~/.config/almanac/google_client.json` (mode 600). The OAuth/PKCE/keyring code written for the removed calendar (git history, commit
  `07b019b`, `crates/almanac-collect/src/calendar.rs`) is the starting point. Not the `gmail` npx MCP server: third-party code would read mail.
- **Selection:** Gmail labels chosen in Settings (default none). Mail bodies are only fetched and indexed for those labels.
- **In:** mails that ask me something become suggested todos by the same model rules as Slack, with the thread link; my sent mails are
  Daybook evidence (subject and recipient, not the body).
- **Out (confirm first):** archive or label a mail when its todo is done. Off until `gmail.modify` is granted.
- **Acceptance:** with a fake Gmail API and token endpoint, a mail with a request becomes one suggested todo (twice: one); only the selected
  labels are fetched; a revoked token is an Inbox warning.

**Built 2026-11-25 (branch `a12-settings`), A12.2 to A12.4 and what differs from the text above** (human's additions: system notifications on
important mail, the Daybook keeping only the day's important mail and threads, composing mail from Trowel and, later, by any agent through A8):
(1) New crate `almanac-connect` (Jira REST, MCP stdio client, Slack, Google sign-in, Gmail, triage, digests; tests use a fake HTTP server and a fake
`slack-mcp`, never a real service or model). Schema 13 (`013_integrations.sql`): `selections`, `sync_marks`, `pending_actions`, `jira_issues`,
`slack_messages`, `gmail_messages`, `digests`. (2) **Every write is a pending action** (`almanac_core::integrations`): the exact text, who made it
(`trowel`, `almanac`, `cli` or `agent:<name>`), claimed once by `confirm` (which returns a `Confirmed` value that the Jira and Gmail write methods
require, so the compiler stops any other path) and mirrored into the Inbox with Send and Discard. An agent can create one and nothing else; the CLI's
`pending confirm` needs a terminal and a typed yes. (3) **Jira:** issues of the JQL become todos by rule (`source=jira`, alias, due, estimate); an issue
that leaves the queue proposes closing its todo; my Jira worklogs become `time_entries.source='jira'` (the same worklog is never two rows, whoever wrote it
first); finished entries become one worklog preview per day, trimmed to `daily_worklog_limit_hours`; a done todo proposes the move to Done (Jira's own
transition); comments through `almanac jira comment`. Write-back is off until `jira.write_back`. (4) **Slack:** Almanac starts its own `slack-mcp`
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
(7) **Compose:** `gmail.compose` (a Settings switch, plus a second Google permission asked for by `almanac gmail connect --compose`) lets Trowel's
**Compose mail** view (write, or answer a recent mail) and `almanac mail compose` (for any agent) make a preview; sending is ↵ on the preview, threaded
under the original for a reply, or only saved as a Gmail draft. The same op is what A8's MCP tool will call. (8) Settings: chips Integrations (cards
with on/off, last read, problems; the switches), Follow (pick Slack conversations and Gmail labels), and the `integrations_status`, `integration_*`,
`pending_*`, `mail_*`, `gmail_connect` ops. `almanac integrations|pending|mail|gmail|jira …` is the CLI.

**A12.2b, built 2026-11-25 (human): Jira tasks as full, two-way Almanac todos.** (1) Only issues assigned to you **in an active sprint** are synced
(`jira.active_sprint_only`, default on: `(<jql>) AND sprint in openSprints()`; the JQL itself now defaults to `assignee = currentUser()`). Done issues
of the sprint are kept (as done todos) so the sprint reads whole. An issue that leaves the sprint settles its todo by itself (done if Jira says done,
else dropped, never deleted) and the todo reopens if the issue returns; a todo you dropped yourself stays dropped. (2) Everything Jira holds is kept in
`jira_issues` (schema 14): status and its category, sprint (name, dates), story points, original/remaining estimate, time spent, priority, labels,
due, description, assignee, reporter, parent, components, fix versions. A Jira todo's text, due date and badge follow Jira. (3) Trowel: command and view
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
- [ ] Note renamed or moved by the user → found by `almanac_id`
- [ ] Vault disabled / path missing
- [ ] Existing Maestro Daybook region preserved

Search and answers
- [ ] Question with no evidence → explicit "couldn't find"
- [ ] Hinglish question over English notes and vice versa
- [ ] Date phrases ("last tuesday", "in sept")
- [ ] Trowel not running → keyword-only, labelled

Privacy
- [ ] `almanac forget` removes DB rows, chunks, vectors, vault regions, audio
- [ ] Audio deleted after retention
- [ ] Nothing from clipboard or window titles leaves the machine

## Appendix B. Prompts

Prompts live in `crates/almanac-llm/prompts/*.md` with a version header; changing a prompt bumps its
version, which is stored on every output so re-generation can be targeted. Each prompt file has:
purpose, inputs, the output schema, rules (cite, never invent, absolute dates, user's language mix),
and two worked examples taken from fixtures. Write them in A3/A6 with the golden tests.
