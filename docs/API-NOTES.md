# API notes (A0.5, verified 2026-11-19)

Everything here was observed on this machine with Claude Code 2.1.311, account
`~/.local/state/omarchy/agents/accounts/claude/personal` (`claude.ai` login, plan **pro**). Calls made in the
spike: 5 × `claude -p` (1 failed by design, 4 succeeded: 3 Haiku, 1 Sonnet), 1 usage-endpoint GET, 3 LiteLLM
requests. Total Claude cost reported: about $0.006 list price (subscription, so no money moves; it moved the
5-hour window from 17 % to 18 %).

## 1. `claude -p` on the subscription

### `--bare` cannot be used (plan §1.7 was wrong)

`--bare` never reads OAuth or the keychain (`claude --help`: "Anthropic auth is strictly ANTHROPIC_API_KEY or
apiKeyHelper"). With the plan's exact command the process exits 1 and prints, at zero cost:

```json
{"type":"result","subtype":"success","is_error":true,"terminal_reason":"api_error","api_error_status":null,
 "result":"Not logged in · Please run /login","total_cost_usd":0,"num_turns":1,"duration_ms":51, ...}
```

Note `subtype` is `"success"` even though `is_error` is `true`. **Key on `is_error` (and the exit code), never on
`subtype`.**

### The working command

```
CLAUDE_CONFIG_DIR=<account dir> claude -p --no-session-persistence --output-format json \
  --model <haiku|sonnet> --effort <low|medium> --system-prompt-file <prompt.md> \
  --json-schema '<schema>' --tools "" --strict-mcp-config --setting-sources "" < input.txt
```

`--setting-sources ""` replaces `--bare` for isolation. Proven with a positive control (a temp dir containing a
project `CLAUDE.md` with a codeword and a project `.claude/settings.json` whose `SessionStart` hook touches a
marker file):

| flags | model saw `CLAUDE.md` | hook fired |
|---|---|---|
| `--setting-sources ""` (Almanac) | no (`NONE`) | no |
| `--setting-sources project` (control) | yes (`PELICAN-77`) | yes |

The init event with the Almanac flags shows: `tools: ["StructuredOutput"]`, `mcp_servers: []`, plugins only the
three `builtin` ones, none of the user's skills or `enabledPlugins`, `apiKeySource: "none"`, and (no
`--bare`) `claude-haiku-5-5` for the alias `haiku`, `claude-sonnet-5-5` for `sonnet`.
Not tested: a user-level `CLAUDE.md` in the config dir (the account dir's symlink points to a file that doesn't
exist). It belongs to the `user` setting source, which is excluded.

`--no-session-persistence` works: no `projects/<slug>/` directory appeared for the run's cwd. A Haiku sub-call
shows in `modelUsage` even for a Sonnet request (Claude Code's own helper call); the cost is in the totals.

### Result envelope (`--output-format json`, also the last line of `stream-json`)

Fields observed: `type:"result"`, `subtype`, `is_error`, `api_error_status`, `terminal_reason`
(`completed` | `api_error`), `result` (string; for `--json-schema` it is the JSON as text), **`structured_output`**
(parsed object, present only with `--json-schema`), `stop_reason`, `num_turns` (2 with a schema: the model calls a
synthetic `StructuredOutput` tool), `duration_ms`, `duration_api_ms`, `ttft_ms`, `total_cost_usd`, `session_id`,
`uuid`, `usage` {`input_tokens`, `output_tokens`, `cache_creation_input_tokens`, `cache_read_input_tokens`,
`cache_creation{ephemeral_1h_input_tokens, ephemeral_5m_input_tokens}`, `service_tier`, `iterations[]`, …},
`modelUsage{<model>: {inputTokens, outputTokens, cacheReadInputTokens, cacheCreationInputTokens, costUSD,
contextWindow, maxOutputTokens}}`, `permission_denials`, `fast_mode_state`.

Haiku structured call (call 2): 2 turns, 2.2 s, `input_tokens 2 + cache_creation 1163`, `output_tokens 100`,
`structured_output {"kind":"bugfix","summary":"Fixed a race condition…"}`, cost $0.00041.

### Streaming (Ask, A5.2)

`--output-format stream-json --include-partial-messages --verbose` (`--verbose` is required with stream-json).
One JSON object per line. Event types seen: `system/init`, `rate_limit_event`, `stream_event`
(`message_start`, `content_block_start`, `content_block_delta/text_delta`, `content_block_stop`,
`message_delta`, `message_stop`), `assistant`, `result`. Forward only
`stream_event.event.delta.text` where `event.type == "content_block_delta"` and `delta.type == "text_delta"`:

```json
{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"**Av"}},"session_id":"…"}
```

Sonnet 5.5 citations call (call 5): 27 deltas, time to first token 2.6 s, total 2.6 s, $0.0047, correct `[n]`
markers on every claim. Citations are plain `[n]` text, validated by Almanac (plan §1.7), no API feature needed.

### Usage signal inside every call: `rate_limit_event`

Each `stream-json` run emits (also with `json`? **not checked**; use `stream-json` when the signal is wanted):

```json
{"type":"rate_limit_event","rate_limit_info":{"status":"allowed","resetsAt":1795079400,"rateLimitType":"five_hour",
 "overageStatus":"rejected","overageDisabledReason":"org_level_disabled","isUsingOverage":false,
 "unifiedWindows":{"five_hour":{"utilization":0.17,"resetsAt":1795079400,"status":"allowed"},
                   "seven_day":{"utilization":0.16,"resetsAt":1795564800,"status":"allowed"}}}}
```

**Units: `utilization` here is a fraction (0.17 = 17 %); `resetsAt` is epoch seconds.** `status` values seen in
the binary: `allowed`, `allowed_warning` (also carries `utilization`), `rejected`. **Not observed live:** the
envelope of a call that is actually rate-limited. Almanac must treat `is_error:true` with
`status:"rejected"` (or an error `result` mentioning limits) as rate-limited; capture the real shape the first
time it happens and add it here.

### `claude auth status`

Default output is JSON (`--json` not needed):

```json
{"loggedIn":true,"authMethod":"claude.ai","apiProvider":"firstParty","configDirectory":"…","email":"…",
 "orgId":"…","orgName":"…","subscriptionType":"pro"}
```

`loggedIn:false, authMethod:"none"` for a dir without credentials. For a dir missing `.claude.json` it prints a
"configuration file not found … backup exists" notice on stderr **and** stdout before the JSON, so parse from the
first `{`. Accounts on this machine: `…/accounts/claude/personal` (logged in, with email, **pro**), `~/.claude`
(`loggedIn:true` but no email and no `.claude.json`: looks half-configured), `~/.claude_personal` (not logged in).

## 2. Usage endpoint (works)

```
GET https://api.anthropic.com/api/oauth/usage
Authorization: Bearer <claudeAiOauth.accessToken from <config dir>/.credentials.json>
anthropic-beta: oauth-2025-04-20
```

HTTP 200 (not tested without the beta header). **`utilization` is a percent here (17.0), unlike the fraction in
`rate_limit_event`.** Fields that matter:

```json
{"five_hour":{"utilization":17.0,"resets_at":"2026-11-19T09:09:59.975965+00:00"},
 "seven_day":{"utilization":17.0,"resets_at":"2026-11-24T23:59:59.976025+00:00"},
 "limits":[{"kind":"session","percent":17,"severity":"normal","resets_at":"…","is_active":true},
           {"kind":"weekly_all","percent":17,"severity":"normal","resets_at":"…","is_active":false}],
 "seven_day_breakdown":{"rows":[{"key":"claude_code","percent_of_limit":17},{"key":"chat","percent_of_limit":0}]},
 "extra_usage":{"is_enabled":false}, "spend":{"enabled":false}}
```

Everything else in the object is `null` placeholder fields; ignore unknown fields (the shape is undocumented and
will change). The credentials file holds `accessToken`, `refreshToken`, `expiresAt` (ms), `scopes`
(`user:inference`, `user:profile`, …), `subscriptionType`; the access token had ~7 h left.

Rules for Almanac:
- Read the token at call time, never copy or log it. **Never refresh it**: the refresh token is shared with
  Claude Code, so refreshing from a second client risks invalidating the interactive session. If
  `expiresAt` has passed, skip the endpoint and use `rate_limit_event` from the next `claude -p`; any `claude`
  run refreshes the file.
- The endpoint is a pre-flight check; `rate_limit_event` is the free signal after each call. Use both, normalize
  to a fraction in Rust, and degrade to "unknown" (treat as < 60 %, rely on rate-limit errors) if neither works.

## 3. Acme LiteLLM fallback (works)

- Config: `~/.config/opencode/opencode.json` → `provider."acme-litellm"` has keys `models`, `name`, `npm`,
  `options`; `options` = `{ "apiKey": "{file:~/.config/opencode/litellm.key}", "baseURL":
  "https://litellm.example/v1" }`. `~` in the `{file:}` reference must be expanded.
- `GET /v1/models` → 200 in 0.5 s, lists `grok-4.6` and `grok-4.7` (also claude-haiku/sonnet, gpt-*, kimi, qwen, …).
- `POST /v1/chat/completions` with `response_format:{type:"json_schema",json_schema:{name,schema,strict:true}}`
  → 200 in 2.0 s and 3.3 s, `model:"grok-4.7"`, `choices[0].message.content` = schema-valid JSON text.
  The strict-schema form is accepted, so the `json_object` fallback is not needed (keep it as a code path).
- Response extras to ignore: `message.thinking_blocks` (large base64 `redacted_thinking`),
  `reasoning_content` (empty), `provider_specific_fields`.
- `usage`: `{prompt_tokens, completion_tokens, total_tokens, prompt_tokens_details{cached_tokens,…},
  cache_read_input_tokens}` (OpenAI shape plus Anthropic-style cache fields).

## 4. `opencode run` as an agent kind (spike, 2026-11-25, A12.1; opencode CLI 2.4.1, 4 real calls to `acme-litellm/grok-4.7`)

- `opencode run -m <provider>/<model> --format json "<prompt>"` prints one JSON event per line: `step_start`, `text`
  (`part.text` is the whole reply, one event, no deltas seen), `step_finish` (`part.tokens` = `{input, output, reasoning,
  cache{read,write}}`, `part.cost`), and `{"type":"error","error":{"type","message"}}` (exit code stayed 0 on an error: key on the
  event, not the exit code). There is **no json-schema option**: the JSON has to be asked for in the prompt and validated in Rust.
- **Without `--standalone` the CLI talks to opencode's background service** (`opencode serve --service`; here an *older* build,
  2.2.6, than the CLI, 2.4.1). The service has its own environment, so `OPENCODE_DB`, `OPENCODE_CONFIG_CONTENT` and the other
  `OPENCODE_*` variables set by the caller are **ignored**: the run uses the live config and **writes its session into the human's
  real `~/.local/share/opencode/opencode.db` (`session_v2`)**, where Almanac's own opencode collector would then ingest it as work.
  (`--archived` did not keep it out of the table.) Even failed runs leave an empty session row.
- **With `--standalone` the variables apply**: `OPENCODE_DB=<private file>` keeps the session out of the human's database
  (checked: 2 rows in the private file, 0 new in the real one), `OPENCODE_DISABLE_MODELS_FETCH`, `OPENCODE_DISABLE_CLAUDE_CODE`,
  `OPENCODE_DISABLE_AUTOUPDATE`, `OPENCODE_DISABLE_FILEWATCHER` accepted. `OPENCODE_CONFIG_CONTENT` with an `agent.almanac`
  entry was accepted too, and `--agent almanac` ran.
- **Cost per call (standalone, trivial prompt, same Grok model):** 7.0–7.9 s wall (the model step itself is ~0.25 s; the rest is
  starting opencode) and **~12 000 input tokens** (the default prompt and tool list; the second call shows 11 857 of them as cache
  reads). Turning the tools off in the agent entry did not shrink it noticeably. The service path took 9.6 s on a cold start.
- **Compare:** a direct `POST /chat/completions` to the same LiteLLM endpoint is 2–3 s, strict `json_schema`, ~100 input tokens (§3).
- **Decision for the agents abstraction:** an `opencode` agent whose provider is OpenAI-compatible (`options.baseURL` + `apiKey`)
  is called directly with `reqwest`, exactly like the LiteLLM fallback today (fast, schema-validated, no session). Any other provider
  runs `opencode run --standalone --format json` with a private `OPENCODE_DB` under `~/.local/share/almanac/llm-runs/`, cwd in that
  directory, a prompt that demands the JSON, validation and one retry in Rust. Never the background service.
