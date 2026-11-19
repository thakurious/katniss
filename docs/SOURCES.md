# Session sources (A0.4, verified 2026-11-19 on this machine)

Method: read-only. Only key names, types, counts and date ranges were printed; no prompt, answer or secret text was
read into notes. SQLite files were opened `file:…?mode=ro` (WAL works read-only). Not read on purpose: `~/.t3/userdata/{secrets,clerk}`,
Cursor `meta.blobEncryptionKey`, `.credentials.json` (except in A0.5).

## Summary

| Source | Where | Rows today | Reaches back to | Verdict |
|---|---|---|---|---|
| Claude Code (also T3 Code's Claude threads) | `~/.claude/projects/<cwd-slug>/<session-uuid>.jsonl` | 40 sessions, 10 subagent files, 64 629 lines, 422 MB | **2026-10-26** (pruned at 30 days) | works; richest source |
| Claude Code prompt log | `~/.claude/history.jsonl` | 669 prompts | 2026-08-13 | prompts only; use for pre-pruning history |
| T3 Code | `~/.t3/userdata/statev2.sqlite` (live), `state.sqlite` (v1, frozen 2026-10-23) | 151 threads (123 deleted), 1 044 runs | 2026-10-05 | titles, projects, PR links, and the only copy of some Cursor/opencode threads |
| opencode | `~/.local/share/opencode/opencode.db`, tables `session_v2` + `session_message` | 93 sessions, 7 039 messages | 2026-08-21 | works; **v2 schema, not the v1 the plan named** |
| Cursor agent | `~/.cursor/chats/<hash>/<uuid>/{meta.json,store.db}`, `~/.cursor/acp-sessions/<uuid>/` | 179 chats + 29 ACP | 2026-08-02, **last write 2026-09-28** | historical only; partly binary |
| Codex | `~/.codex/state_5.sqlite` `threads` | **0 rows**, no `sessions/` dir | n/a | nothing to collect here; parser unverifiable |
| Cursor IDE | `~/.config/Cursor/User/workspaceStorage` | 0 | n/a | absent |

**Retention is the main finding for backfill.** Claude Code deletes session files after 30 days (`cleanupPeriodDays` is unset,
so the default applies; the oldest file here is 2026-10-26). A 120-day backfill therefore gets full Claude sessions for about
24 days only; earlier days come from git, `history.jsonl` (prompts), T3's DB, opencode and Cursor. Every day Almanac isn't
collecting loses another day of Claude sessions. On 2026-11-19 the human approved raising `cleanupPeriodDays` to 365 (`~/.claude/settings.json`); it stops further loss from that day on.

## Claude Code JSONL

- **Files**: one file = one session (every file had exactly one `sessionId`). Subagents: `<session-uuid>/subagents/agent-<id>.jsonl`
  (10 files). `~/.claude/projects` is also reached through the omarchy `personal` dir (symlink), so scanning both dirs
  double-counts; resolve symlinks and dedupe by real path. Sessions in this dir come from **two accounts** (`session-owner`
  records carry different `organizationUuid`s), so the dir does not identify the account; use `session-owner.accountUuid`.
- **Records** (`type`, with counts): `assistant` 16 820, `user` 8 746, `api-request` 7 942 and `api-request-blob` 4 322 (bulky
  request mirrors: skip), `attachment` 5 886, `last-prompt`, `custom-title`, `ai-title`, `pr-link` 1 041 (42 distinct PRs), `mode`,
  `permission-mode`, `queue-operation`, `system`, `agent-name`, `cost-state`, `tools-used`, `file-history-*`, `session-owner`, and a
  few internal ones (`atis-latch`, `isolation-latch`, `frame-link`, …). Ignore unknown types; they change between versions (5 versions seen).
- **First line is not a message** (it was `custom-title`, `mode` or `last-prompt`): never infer the session start from line 1.
  Start = first message `timestamp`.
- **Message records** carry `cwd`, `gitBranch`, `sessionId`, `version`, `entrypoint` (`cli` or `t3-code`: 12 347 vs 13 227 messages, so this
  is how T3 Code sessions are told apart), `isSidechain`, `uuid`, `parentUuid`, `timestamp` (ISO-8601, 24 chars, UTC `Z`).
- **User prompt** = `type:"user"` and no `toolUseResult` and content is not a `tool_result` block and not `isMeta` and not
  `isCompactSummary`. Content is a string (531) or blocks `text` (68) / `image`+`text` (32). Tool results are 8 118 of the user records.
  `last-prompt` records hold the last prompt text (cheap title fallback).
- **Assistant final text**: assistant records have `stop_reason` `tool_use` (16 216), `end_turn` (587), `stop_sequence` (22), null (7).
  The final answer of a turn = text blocks of the last assistant record before the next prompt (usually `end_turn`).
  Blocks: `tool_use` 8 117, `thinking` 6 374 (ignore), `text` 2 329.
- **Titles**: `custom-title.customTitle` (user-set) beats `ai-title.aiTitle`; both repeat (1 846 / 1 845), last one wins.
- **PRs**: `pr-link {prNumber, prUrl, prRepository}` gives the repo (a project key) and PR directly.
- **Files edited**: tool_use `Edit` (162; input `file_path`, `old_string`, `new_string`, `replace_all`), `Write` (428; `file_path`, `content`),
  also `MultiEdit`, `NotebookEdit` (none seen). `Read` (734) = files read. **Commands**: `Bash` (8 627; `command`, `description`, `timeout`,
  `run_in_background`). MCP tools are `mcp__<server>__<tool>`.
- **Cost / size**: `cost-state` has `totalCostUSD`, `totalLinesAdded/Removed`, `totalDuration`, `modelUsage`.
  `system` subtypes: `turn_duration`, `compact_boundary`, `away_summary`, `api_error`, `stop_hook_summary`, …
- **Compaction**: `isCompactSummary` user records (18) and `compact_boundary` mark where the context was summarized.
- **Watermark**: files are append-only in practice (not proven); keep `(real path, inode, byte offset after the last complete line)`;
  if size < offset or the inode changed, re-read from 0 and dedupe by record `uuid`. Largest file is 60 MB, median 3 MB, so
  stream line by line and never load a file whole.
- **Gaps**: no per-session `model` field at top level (it is in `assistant.message.model`); not yet checked whether
  `--no-session-persistence` runs ever appear (A0.5 showed none for the cwd used).

## T3 Code (`~/.t3/userdata/statev2.sqlite`, ~950 MB, WAL)

- Tables worth reading: `orchestration_v2_projection_threads` (151; `thread_id, project_id, title, default_provider, created_at, updated_at,
  archived_at, deleted_at, payload_json` with `branch`, `linkedPullRequest`, …), `projection_projects` (5; `title, workspace_root`),
  `orchestration_v2_projection_provider_threads` (95; `provider`, `payload_json.nativeThreadRef.nativeId`),
  `projection_thread_pull_requests` (8), `orchestration_v2_projection_runs` (1 044; `requested_at, completed_at, status`),
  `orchestration_v2_projection_messages` (`role, payload_json, search_text`), `…_turn_items`.
- **Join to Claude sessions**: `provider_threads.payload_json → $.nativeThreadRef.nativeId` equals the Claude session uuid for 19 of 20
  Claude threads (direct `provider_thread_id`/`provider_session_id` do not match). That gives T3 titles, project and PR for those sessions.
- **Providers**: `cursor` (54 threads), `opencode` (21), `claudeAgent` (19), `claudeAgent_personal` (3); no Codex. 123 of 151 threads are
  `deleted_at`: respect that (deleted in T3 does not mean deleted on disk; the JSONL still exists. Policy: keep collecting, mark `t3_deleted`).
- Live (non-deleted) messages: Claude 1 182, opencode 105, Cursor 7 (4 threads). For T3's Cursor threads the T3 DB is the only
  record besides Cursor's own files.
- **Watermark**: `threads.updated_at`, `runs.requested_at`; read-only open is safe while T3 runs.
- `~/.t3/scratch/<date>-<slug>` are throwaway cwds (project `scratch`): Unfiled per PLAN §1.5.

## opencode (`opencode.db`, 680 MB)

- **Use v2**: `session_v2` (93) + `session_message` (7 039) cover all 63 v1 sessions plus 30 more (to 2026-11-18). v1 `session`/`message`/`part`
  stop at 2026-10-16. `session_part` is empty; `session_inbox`, `event`, `job` empty.
- `session_v2`: `id, project_id, parent_id` (14 subagent sessions), `directory, title, summary_additions/deletions/files, cost, tokens_*, agent,
  model, time_created, time_updated` (epoch **ms**), `time_archived`.
- `session_message.type` (with `data` JSON): `assistant` 6 124 (`content[]` of `text` / `reasoning` / `tool {id,name,state,time}`, `tokens`, `cost`,
  `model`, `finish`), `user` 532 (`text`), `system`, `synthetic`, `compaction {summary}`, `idle`, `model-switched`, `location-switched {directory}`.
  Tools: `bash` 3 184, `read` 2 649, `grep`, `edit` 831, `shell`, `glob`, `execute`, `write` 239, `websearch`, `webfetch`.
- **Watermark**: `session_v2.time_updated`, `session_message.seq`/`time_created` per session.
- The LiteLLM fallback config lives in `~/.config/opencode/` (A0.5): that is separate from this DB.

## Cursor agent (`~/.cursor`)

- `chats/<hash>/<uuid>/meta.json` (179: `schemaVersion, createdAtMs, updatedAtMs, hasConversation, cwd`) and `store.db` (162) with
  tables `blobs(id, data)` and `meta(key, value)`; `meta.value` is **hex-encoded JSON** (`agentId, latestRootBlobId, name, mode, lastUsedModel,
  createdAt, approvalMode, blobEncryptionKey`). Never read or log `blobEncryptionKey`.
- `blobs`: JSON message blobs `{role: system|user|assistant|tool, content, id, providerOptions}` (one sample chat: 101 JSON of 324) plus
  **binary blobs** (the conversation tree rooted at `latestRootBlobId`, possibly encrypted). The JSON blobs are enough for prompts and
  answers but ordering needs the tree: parse JSON blobs sorted by their position where possible, else by `id` order, and mark the
  session `partial`. **Not solved**: the binary format.
- `acp-sessions/<uuid>/` (29; same `meta.json`, 22 `store.db`), last write 2026-09-13. `prompt_history.json` in 63 chats.
- Nothing written since 2026-09-28; T3's Cursor threads moved elsewhere (T3 DB). Low priority for A2.6: implement JSON-blob reading, mark partial.

## Codex (`~/.codex`)

- `state_5.sqlite` `threads` has the columns the plan listed (plus `name`, `project_id`, `thread_source`, `recency_at_ms`, …) but **0 rows**;
  `sessions/` does not exist; `projects`, `thread_attachments` are empty; `logs_2.sqlite` has 1 514 log rows (app logs, not sessions).
  The DB was last written 2026-11-17, so Codex was probably reset or never used here.
- The rollout JSONL format could **not** be checked against real data. A2.4 must be built from the schema and tested with a synthetic
  fixture, marked unverified until a real session exists. `doctor` reports "Codex: no sessions".

## History file

`~/.claude/history.jsonl` (669 lines, 2026-08-13 → now): `{display, pastedContents, project, sessionId, timestamp}`. Prompt text plus the
project cwd; it outlives the 30-day session pruning, so backfill can use it for "what was I asking about in September", but not for what Claude did.
