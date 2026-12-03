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
| `--setting-sources ""` (Katniss) | no (`NONE`) | no |
| `--setting-sources project` (control) | yes (`PELICAN-77`) | yes |

The init event with the Katniss flags shows: `tools: ["StructuredOutput"]`, `mcp_servers: []`, plugins only the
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
markers on every claim. Citations are plain `[n]` text, validated by Katniss (plan §1.7), no API feature needed.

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
envelope of a call that is actually rate-limited. Katniss must treat `is_error:true` with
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

Rules for Katniss:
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
  real `~/.local/share/opencode/opencode.db` (`session_v2`)**, where Katniss's own opencode collector would then ingest it as work.
  (`--archived` did not keep it out of the table.) Even failed runs leave an empty session row.
- **With `--standalone` the variables apply**: `OPENCODE_DB=<private file>` keeps the session out of the human's database
  (checked: 2 rows in the private file, 0 new in the real one), `OPENCODE_DISABLE_MODELS_FETCH`, `OPENCODE_DISABLE_CLAUDE_CODE`,
  `OPENCODE_DISABLE_AUTOUPDATE`, `OPENCODE_DISABLE_FILEWATCHER` accepted. `OPENCODE_CONFIG_CONTENT` with an `agent.katniss`
  entry was accepted too, and `--agent katniss` ran.
- **Cost per call (standalone, trivial prompt, same Grok model):** 7.0–7.9 s wall (the model step itself is ~0.25 s; the rest is
  starting opencode) and **~12 000 input tokens** (the default prompt and tool list; the second call shows 11 857 of them as cache
  reads). Turning the tools off in the agent entry did not shrink it noticeably. The service path took 9.6 s on a cold start.
- **Compare:** a direct `POST /chat/completions` to the same LiteLLM endpoint is 2–3 s, strict `json_schema`, ~100 input tokens (§3).
- **Decision for the agents abstraction:** an `opencode` agent whose provider is OpenAI-compatible (`options.baseURL` + `apiKey`)
  is called directly with `reqwest`, exactly like the LiteLLM fallback today (fast, schema-validated, no session). Any other provider
  runs `opencode run --standalone --format json` with a private `OPENCODE_DB` under `~/.local/share/katniss/llm-runs/`, cwd in that
  directory, a prompt that demands the JSON, validation and one retry in Rust. Never the background service.

## 5. LinkedIn, posting to a member's own profile (official docs read 2026-11-26 for A15; spike calls below)

Source pages are Microsoft Learn `linkedin/...` at `view=li-lms-2026-11` unless noted. "Unverified" = not stated in the official docs;
the A15.0 spike settles it.

**Spike, 2026-11-26 (`scripts/a15-spike.py`, the human's own app and account, nothing posted):**
- `http://127.0.0.1:47823/callback` **works** as the redirect in the standard code flow (with client secret), once it is saved on the
  app's Auth tab exactly; before that the authorize page says "The redirect_uri does not match the registered value".
- Asking for `openid profile w_member_social` before both products are added → the callback gets `error=invalid_scope_error` ("The
  requested permission scope is not valid"). After "Request access" on both, the sign-in went through at once (no review wait).
- Token answer: `expires_in` ≈ 60 days (printed 59 by floor), `scope` comes back **comma-separated** (`openid,profile,w_member_social`),
  **no refresh token**. `/v2/userinfo` → `name` and `sub` as documented.
- Video with `w_member_social` and `Linkedin-Version: 202611`: `initializeUpload` (528 KB file) → 1 part; the PUT returned 200 with an
  `ETag`; `finalizeUpload` → 200, empty body. **`GET /rest/videos/{urn}` is allowed with `w_member_social`**: `WAITING_UPLOAD` right after
  finalize, `AVAILABLE` 5 s later for a 4 s clip, with `duration` (ms), `aspectRatioWidth/Height`, `thumbnail`, `downloadUrl` and
  `downloadUrlExpiresAt`. The unposted test video `urn:li:video:D5610AQGV107YQpYLwA` stays in the account's storage, unseen.

- **App:** creating one needs a LinkedIn **Page** (the app is tied to it for good) ([help a548360](https://www.linkedin.com/help/linkedin/answer/a548360)).
  Self-serve products: "Share on LinkedIn" → `w_member_social`; "Sign In with LinkedIn using OpenID Connect" → `openid profile email`
  ([getting-access](https://learn.microsoft.com/en-us/linkedin/shared/authentication/getting-access)). Whether these need the Page *verified*: unverified.
- **OAuth:** authorization code flow **with client secret**; PKCE (`/oauth/native-pkce/authorization`, loopback) only if LinkedIn enables it
  for the app ([authorization-code-flow](https://learn.microsoft.com/en-us/linkedin/shared/authentication/authorization-code-flow),
  [native](https://learn.microsoft.com/en-us/linkedin/shared/authentication/authorization-code-flow-native)). Redirect URLs: absolute, exact
  match, documented "via HTTPS"; `http://127.0.0.1:<port>` in the standard flow: works (spike). Access token 60 days, code 30 min; a different
  scope set invalidates earlier tokens. **Refresh tokens only for approved partners**
  ([programmatic-refresh-tokens](https://learn.microsoft.com/en-us/linkedin/shared/authentication/programmatic-refresh-tokens)).
- **Person URN:** `GET https://api.linkedin.com/v2/userinfo` → `sub` → `urn:li:person:{sub}` (unique per app). Scopes needed:
  `openid profile w_member_social`.
- **Posts API:** `POST https://api.linkedin.com/rest/posts`, headers `Linkedin-Version: YYYYMM`, `X-Restli-Protocol-Version: 2.0.0`.
  Body `{author, commentary, visibility: PUBLIC|CONNECTIONS|…, distribution:{feedDistribution:"MAIN_FEED", targetEntities:[],
  thirdPartyDistributionChannels:[]}, lifecycleState:"PUBLISHED", isReshareDisabledByAuthor:false}`. 201 with the URN in `x-restli-id`
  (`urn:li:share:…` or `urn:li:ugcPost:…`); URL `https://www.linkedin.com/feed/update/{urn}/`
  ([posts-api](https://learn.microsoft.com/en-us/linkedin/marketing/community-management/shares/posts-api?view=li-lms-2026-11)).
  Versions 202601–202611 active; each supported ≥ 1 year (202611 sunsets 2027-11-16); no or retired version → error
  ([versioning](https://learn.microsoft.com/en-us/linkedin/marketing/versioning)). Delete: `DELETE /rest/posts/{urn}` → 204 (scope
  unverified).
- **`commentary` is little-text format:** escape `| { } @ [ ] ( ) < > # \ * _ ~` with a backslash, always
  ([little-text-format](https://learn.microsoft.com/en-us/linkedin/marketing/community-management/shares/little-text-format?view=li-lms-2026-11)).
  Unescaped: a community report says the text is cut silently at the first `(`. Max length: none published for `/rest/posts` (3 000 in
  the legacy UGC API).
- **Images:** `POST /rest/images?action=initializeUpload {initializeUploadRequest:{owner}}` → `uploadUrl`, `image` URN; PUT the bytes.
  JPG/GIF/PNG, < 36 152 320 px, GIF ≤ 250 frames; alt text `content.media.altText` ≤ 4 086. A `w_member_social` token can't GET
  `/rest/images`. Multi-image: `content.multiImage.images[{id, altText}]`, 2–20, images only. A post holds images **or** one video.
- **Videos:** `initializeUpload {owner, fileSizeBytes, uploadCaptions, uploadThumbnail}` → `video` URN, `uploadToken`,
  `uploadInstructions[{firstByte,lastByte,uploadUrl}]` (4 MiB parts; use these ranges); PUT each part (octet-stream, no auth), keep each
  `ETag`; `finalizeUpload {video, uploadToken, uploadedPartIds}` **in part order**. Status `GET /rest/videos/{urn}`: `WAITING_UPLOAD`,
  `PROCESSING`, `AVAILABLE`, `PROCESSING_FAILED` (allowed with `w_member_social`: verified in the spike). Limits conflict: API page MP4 3 s–30 min,
  75 KB–500 MB (and `fileSizeBytes` ≤ 5 GB); member help 3 s–15 min, ≤ 5 GB ([help a548372](https://www.linkedin.com/help/linkedin/answer/a548372)).
  Safe range: MP4, 3 s–15 min, ≤ 500 MB ([videos-api](https://learn.microsoft.com/en-us/linkedin/marketing/community-management/shares/videos-api?view=li-lms-2026-11)).
- **Reading back:** listing a member's posts needs `r_member_social`, **restricted**. No idempotency key. The legacy UGC API answered a
  repeat within ~10 min with 422 "duplicate of {urn}"; for `/rest/posts`: unverified.
- **Limits and terms:** older page: 150 requests per member per day, 100 000 per app; the current page says standard limits aren't
  published (429 when over). [API Terms](https://www.linkedin.com/legal/l/api-terms-of-use) §3.1: no "automate posting on the LinkedIn
  Services"; pre-filled content must be editable by the user; no impersonation. The User Agreement bans bots that create posts. Reading
  for A15: AI drafts are fine when the member edits and explicitly sends each post; scheduled or unattended posting is not.

## 6. X API v2, posting to the user's own account (official docs read 2026-11-26 for A15; no call made yet)

Sources: docs.x.com pages and X staff answers on devcommunity.x.com; help.x.com was not readable (Cloudflare).

- **Access and billing:** console.x.com; pay-per-use credits bought up front, no subscription, no free posting
  ([pricing](https://docs.x.com/x-api/getting-started/pricing)). A verified phone is needed to buy credits; credits don't expire or refund
  ([ppu-agreement](https://docs.x.com/developer-terms/ppu-agreement)). Minimum auto-recharge $5; one-time $20 after the first purchase,
  expiring after 3 months ([free-credits](https://docs.x.com/x-api/getting-started/free-credits)). Out of credits: 402
  `credits-depleted`. A console spending limit exists (per cycle or per day: conflicting; reported as not always enforced).
- **Prices:** create post $0.015; **create post with a URL $0.200** (any URL in the text, staff
  [#264451](https://devcommunity.x.com/t/264451/8); media don't trigger it); summoned reply $0.010; media metadata (alt text) $0.005;
  owned reads (`GET /2/users/{me}/tweets`) $0.001 per post returned; delete: $0.010 or $0.005 (unclear). **Each uploaded media item is
  billed as one Post: Create** on top of the post (staff [#274646](https://devcommunity.x.com/t/274646/2), 2026-08-31; not on the
  pricing page; [#279445](https://devcommunity.x.com/t/279445) open). The same resource is charged once per UTC day ("soft guarantee").
- **OAuth 2.0 + PKCE:** app type Native App = public client, no secret, `client_id` in the token request body
  ([developer-apps](https://docs.x.com/fundamentals/developer-apps)). Callback: exact match incl. port, ≤ 10 per app; docs say use
  `http://127.0.0.1` not `localhost`. Authorize `https://x.com/i/oauth2/authorize`, token `POST https://api.x.com/2/oauth2/token`; the code
  must be exchanged within 30 s. Scopes: `tweet.read tweet.write users.read media.write offline.access`. Access token 2 h; refresh token
  ~6 months, **single-use, rotates**. OAuth 1.0a user auth retires 2027-01-31.
- **Media upload v2:** `POST /2/media/upload/initialize` (JSON) → `POST /2/media/upload/{id}/append` (`segment_index` 0–9999, ≤ 5 MB
  per segment, ≤ 4 MB when base64 in JSON) → `POST /2/media/upload/{id}/finalize`; then `GET /2/media/upload?media_id=` while
  `processing_info.state` is `pending|in_progress` (wait `check_after_secs`) until `succeeded|failed`; session expires after 24 h. The old
  `command=INIT/APPEND/FINALIZE` form is not to be used. Images/GIFs can use the one-request `POST /2/media/upload`. `media_category`:
  `tweet_image`, `tweet_gif`, `tweet_video`. Alt text `POST /2/media/metadata {id, metadata:{alt_text:{text}}}` ≤ 1 000 chars
  ([chunked](https://docs.x.com/x-api/media/quickstart/media-upload-chunked)).
- **Media limits** ([media intro](https://docs.x.com/x-api/media/introduction)): up to 4 photos, or 1 GIF, or 1 video. Images JPG, PNG,
  GIF, WEBP ≤ 5 MB; GIF ≤ 15 MB, ≤ 1280×1080, ≤ 350 frames. Video for an account **without Premium: 0.5 s–20 min, ≤ 8 GB** (Premium:
  125 min, 16 GB; the old 140 s limit now applies to DMs only, changelog 2026-09-01); H.264 High, AAC-LC, yuv420p, ≤ 60 fps, aspect
  1:3–3:1, no open GOP. Resolution and bitrate guidance in the docs contradict each other.
- **Text:** 280 weighted characters without Premium (Latin ranges 1, others and emoji 2, URL 23, NFC)
  ([counting-characters](https://docs.x.com/fundamentals/counting-characters)); Premium allows long posts.
- **Create:** `POST /2/tweets {text, media:{media_ids}}` → 201 `data.id`; URL `https://x.com/<username>/status/<id>`. Since 2026-02-23,
  programmatic replies only where the author summoned you **or you are the author** (self-threads are fine; staff
  [#278237](https://devcommunity.x.com/t/278237/4)); @mentions only of people already in the conversation; ≤ 1 cashtag; quote posts
  removed 2026-04-20. No idempotency key; exact duplicates may get 403 (inconsistent). Do not auto-retry a 403.
- **Rate limits** ([rate-limits](https://docs.x.com/x-api/fundamentals/rate-limits)): `POST /2/tweets` 100 / 15 min per user;
  `DELETE` 50 / 15 min; upload initialize/append/finalize 1 875 / 15 min; `GET /2/users/:id/tweets` 900 / 15 min.
- **Automation:** a human-reviewed draft sent only on an explicit click is ordinary posting, not automation (staff
  [#274315](https://devcommunity.x.com/t/274315/2), [#277741](https://devcommunity.x.com/t/277741/2)); unattended posting needs the
  Automated label ([developer-guidelines](https://docs.x.com/developer-guidelines)). `made_with_ai` on create is for AI-generated media.

## 7. T3 Code's outside-agents MCP endpoint (A19; source `pingdotgg/t3code` at `d1a1ede5`, live 0.1.14-nightly.20261127.5332, read 2026-11-29)

No agent turns were spent; the shapes below come from T3's source, its discovery documents (unauthenticated GETs) and
the live server's own tool schemas and replies (read-only calls: `t3_thread_list`, `t3_project_list`,
`orchestrator_capabilities`). Katniss is not signed in yet (spike T1 needs the human's approval in the browser).

- **Endpoint:** `origin` of `~/.t3/userdata/server-runtime.json` (`http://127.0.0.1:3773`; the server binds `0.0.0.0`)
  + `/mcp`. JSON-RPC 2.0 POSTs, `Accept: application/json, text/event-stream`; `initialize` returns `Mcp-Session-Id`,
  sent on every later request. 401/403 without a valid bearer token.
- **Discovery:** `GET /.well-known/oauth-authorization-server` → `authorization_endpoint` `/oauth/mcp/authorize`,
  `token_endpoint` `/oauth/mcp/token`, `registration_endpoint` `/oauth/mcp/register`, `revocation_endpoint`
  `/oauth/mcp/revoke`; `grant_types_supported: [authorization_code]` (no refresh), `code_challenge_methods_supported:
  [S256]`, `token_endpoint_auth_methods_supported: [none]`, scopes `orchestration:read orchestration:operate`,
  `authorization_response_iss_parameter_supported: true`. `GET /.well-known/oauth-protected-resource/mcp` → `resource`
  `{origin}/mcp`.
- **Register** (JSON): `{client_name, redirect_uris[], token_endpoint_auth_method: "none"}` → 201 `{client_id, …}`.
  The client id is signed by T3 (stateless). Redirects: `https:`, or `http:` on `localhost`/`127.0.0.1`/`[::1]`;
  loopback redirects match on any port (RFC 8252 §7.3), path and query must match.
- **Authorize** (GET, in the browser): `response_type=code&client_id&redirect_uri&state&code_challenge&
  code_challenge_method=S256&resource&scope`. The person approves (an authorized T3 window, T3 Connect, or a pairing code
  from `t3 auth pairing create`) and picks Read only / Supervised / Edits / Auto / Full access. The redirect carries
  `code`, `state` and `iss`; errors `error` and `error_description`.
- **Token** (form-encoded): `grant_type=authorization_code&code&redirect_uri&client_id&code_verifier&resource` →
  `{access_token, token_type: "Bearer", expires_in (≈ 30 days), scope}`. A code is spent even when a later check fails.
- **Revoke** (form-encoded): `token`, `token_type_hint`.
- **Reply shapes used:** `t3_thread_list` → `{threads[{threadId, projectId, title, status, pendingRequestCount,
  openPullRequestCount, providerInstanceId, model, runtimeMode, interactionMode, latestRunId, settled, snoozed, pinned,
  parentThreadId, createdAt, updatedAt, …}], nextCursor, total}`; statuses `idle preparing queued starting running
  waiting completed interrupted failed cancelled rolled_back`. `t3_thread_read` → `{thread{… as above, worktreePath,
  activeRunId, runCount}, items[{type, text, title, status, …}], nextPosition}`; views `messages`, `activity`.
  `t3_project_list` → `{projects[{id, title, workspaceRoot, repositoryIdentity{displayName, owner, name}, archivedAt,
  deletedAt, defaultModelSelection}], nextCursor}`. `orchestrator_capabilities` → `{providers[{providerInstanceId,
  driverKind, displayName, models[{id, label, options[{id, values, default}]}], constraints[]}]}`; a non-empty
  `constraints` means the provider can't run (signed out, disabled, unpaid).
- **Events (checked against the source at the running tag `v0.1.14-nightly.20261127.5332` and at `main` af4208eb,
  and live, 2026-11-30):** milestones are MCP events (SEP-3415, `apps/server/src/milestones/MilestoneEvents.ts`,
  registered in `McpHttpServer.layerMilestoneEvents` for outside clients). They are served **only on the stateless
  protocol `2026-07-28`**: every request carries the headers `MCP-Protocol-Version: 2026-07-28`, `Mcp-Method: <method>`,
  `Mcp-Name: <event name>` and `params._meta` with `io.modelcontextprotocol/protocolVersion`,
  `io.modelcontextprotocol/clientCapabilities {extensions: {"io.modelcontextprotocol/events": {}}}` and
  `io.modelcontextprotocol/clientInfo` (no `initialize`, no session). On a `2025-06-18` session every `events/*` is
  `-32601 Method not found` (what Katniss saw until 2026-11-30); without `_meta` it is 400 "Required request metadata
  is missing". `events/list` → the thread events `thread.run_settled`, `thread.needs_input`, `thread.input_resolved`,
  `thread.guest_request`, `thread.guest_request_resolved`, `pr.watch_wake`, each with delivery `poll`, `push`,
  `webhook` (workflow events only with Labs → Workflows). **One event name per call:** `events/poll {name, cursor,
  maxAgeMs?, maxEvents?, arguments?: {projectIds, threadIds, workflowRunIds, includeSubagentChildren}}` →
  `{events[{eventId, timestamp, data}], cursor, truncated, hasMore, nextPollMs: 30000}`; `events/stream {name, cursor,
  heartbeatMs?}` → SSE: `notifications/events/active {truncated, heartbeatMs}`, then `notifications/events/event
  {eventId, name, timestamp, data, cursor}` as each happens, `notifications/events/heartbeat {cursor}`, and
  `notifications/events/terminated {error}` when the sign-in is revoked. Cursors are `<boot epoch>.<seq>`: `null`
  starts from now; a cursor from another boot replays the oldest kept (the hub keeps the last 1 000, in memory only).
  `data` is the milestone: `{id, type, occurredAt, projectId, threadId, parentThreadId, actor, isSubagentChild, …}` plus
  `runId, outcome (completed|failed|interrupted|cancelled)` for a run's end, `requestId, kind (user_input|approval)` for
  a question (no question text), `pullRequests[{host, repository, number}], outcome
  (completed|failed|cancelled|updated|unknown), summary, watchEnded` for a PR wake (no head SHA). Live: a run that
  settled at 17:40:57 was told by Katniss at 17:41:48 (its old poll, never answered, made it wait for a reconnect);
  Katniss's own stream replayed 90 kept milestones and stayed open with heartbeats.
- **A run's result (read 2026-11-30, source `packages/contracts/src/orchestratorMcp.ts` and live; Katniss sends no
  `outputSchema` since D61, and reads the reply):** a launch or send
  with `outputSchema` makes T3 append "A program reads the result of this turn, not a person … call `t3_submit_output`"
  to the prompt; the submitted value is read back **only** as `output` from `t3_thread_wait {threadId, runId?,
  timeoutMs}` (a run that has ended answers at once; the thread read and the milestone carry no output). The run still
  writes its answer as messages, often followed by a closing "I've submitted the output.": its reply is every
  `assistant_message` whose `runId` is the thread's `latestRunId`, not the newest message alone (live: the analytics
  thread's table was the run's first message, "I've submitted the output" its last).
- **Writes used:** `t3_thread_launch {projectId, title, message, modelSelection{instanceId, provider, model, options[{id,
  value}]}, runtimeMode, interactionMode, workspaceStrategy{type: root|worktree, baseRef, branch, startFromOrigin},
  outputSchema, clientRequestId}` (retry with the same `clientRequestId`); `t3_pending_request respond {threadId,
  requestId, answers{<question id>: value}}`; `t3_thread_organize {threadId, action, snoozedUntil}`; `t3_thread_update
  {threadId, action: rename|regenerate_title, title}`; `t3_thread_configure {threadId, modelSelection}` (no
  `modelSelection` reads it); `t3_queue {threadId, action, queuedRunId, text, beforeRunId, targetRunId}`;
  `pull_request_merge` requires `expectedHeadSha`; `pull_request_create`/`update` work only inside a thread.

## Hyprland 0.56 Lua dispatch (probed live 2026-12-01 for the hands, D66)

`hyprctl dispatch '<lua expr>'` returns `ok` or `error: …` (errors name the expected fields); `hyprctl eval` returns only `ok`.
Verified accepted shapes: `hl.dsp.focus({ window = "address:0x…" })` (also `direction`, `monitor`, `urgent_or_last`, `last`, and
`workspace` as in the shipped binds), `hl.dsp.window.float({ action = "toggle|enable|disable", window = "address:0x…" })`,
`hl.dsp.window.move({ workspace = "N", follow = false, window = "address:0x…" })` (**corrected 2026-12-03 (D83), probed on 0.56.2 with a throwaway window: it does take `window`, and `follow = false` leaves your focus alone; the same holds for `float`, `resize({x,y})` (exact size), `move({x,y})`, `pin`, `center` and `fullscreen({mode = "fullscreen"|"maximized", action = "toggle"|"set"|"unset"})`**; also `direction`,
`x`+`y`, `into_group`, `out_of_group`), `hl.dsp.window.close()` (the user's own bind), `hl.dsp.cursor.move({ x, y })`,
`hl.dsp.send_shortcut({ mods, key, window })`, `hl.dsp.send_key_state({ mods, key, state = "down|up|repeat", window })`,
`hl.dsp.pass({ window })`. **Careful:** an unknown field is ignored, not rejected, by `window.close` and `window.fullscreen`
(`close({bogus=1})` returned `ok`): never probe a dispatcher that acts on the active window. `fullscreen`'s fields are not
known (not offered). Whether `send_shortcut` takes `key = "mouse:272"` for a click is **not verified live** (it would click).

## Phone and watch (read 2026-12-01 for A33 / D67; only what the pages say, `?` = not found)

- **Web Push on iOS**: WebKit blog "Web Push for Web Apps on iOS and iPadOS" (16 Feb 2023, iOS/iPadOS 16.4): Home Screen web apps
  only; permission request must be "in response to direct user interaction"; no Apple Developer Program needed; shows on the Lock
  Screen, Notification Center and "a paired Apple Watch"; Focus integration; Badging API (`setAppBadge`) works. WebKit blog "Meet
  Declarative Web Push" (27 Mar 2025, iOS 18.4): payload `{"web_push": 8030, "notification": {title, navigate (both required),
  body, lang, dir, silent, app_badge, …}}`; no service worker needed to display; "no silent push messages are allowed"; the old model
  revokes a subscription whose push event shows no notification. `?` payload size limit, HTTPS, VAPID wording, action buttons.
  OneSignal's FAQ lists action buttons as "No" for iOS Safari web push. Apple's "Sending web push notifications in web apps and
  browsers" page returned only its title. The WebKit post says to allow `*.push.apple.com` for servers (the sender posts there).
- **iOS web app features** (firt.dev/notes/pwa-ios, updated 13 Oct 2026): Web Push 16.4 installed-only; Declarative Web Push 18.4;
  App Badging 16.4; Background Sync/Fetch ❌; Wake Lock 16.4 (installed 18.4); WebSockets ✅; Web Speech Recognition ✅ 14.5 (no
  caveat in the table); `getUserMedia` ✅ 13.0; MediaRecorder ✅. Apple Developer Forums thread 748048 (Mar 2024, no replies):
  `webkitSpeechRecognition` works in Safari, not after Add to Home Screen. Thread 797987 (Aug 2025): recording works on the first
  launch of the installed web app and not on relaunch until the phone restarts. WebKit "MediaRecorder API" (23 Nov 2020): MP4,
  H.264 and AAC, feature-detect with `isTypeSupported`. `?` where recognition runs, the permission prompt per launch, the 7-day
  storage rule for Home Screen apps, SSE/WebSocket behaviour when suspended, AudioWorklet at 16 kHz. **All of these are spike P2.**
- **Tailscale Serve** (kb/1312/serve, CLI reference `tailscale serve`): `--https=<port>` (default); `--bg` persists across reboot;
  "only `http://127.0.0.1` is supported for proxies" on the doc page, **but the installed 1.104.2 `tailscale serve --help` lists
  `unix:/var/run/myservice.sock` as a target** (installed help wins); identity headers `Tailscale-User-Login`,
  `Tailscale-User-Name`, `Tailscale-User-Profile-Pic` (stripped if client-supplied; absent for tagged devices and Funnel; shared-in
  users get them); the same port can't be Serve and Funnel at once; certificates by Let's Encrypt for the `*.ts.net` name,
  published in Certificate Transparency; `tailscale serve reset` resets everything (this laptop's `:443 → 127.0.0.1:3773` is T3's).
  `?` the allowed HTTPS ports (my recollection 443/8443/10000), SSE/WebSocket buffering, size and timeout limits, iOS on-demand VPN,
  whether a `unix:` target still receives identity headers. **Spike P0.**
- **Apple Watch** (Apple Support 108300, published 17 Sep 2026; "Use shortcuts on Apple Watch", "Run shortcuts from Apple Watch", "Use
  the Action button on Apple Watch Ultra"): the watch uses Wi-Fi, or cellular on a cellular model, when the iPhone is away; a
  shortcut shows on the watch via "Show on Apple Watch" ("not all shortcuts are compatible"); runs from the Shortcuts app, a
  complication, a Smart Stack widget, the Siri face, the Action button (Ultra). `?` the iPhone proxy and VPN behaviour, action
  compatibility (the page "About actions in complicated shortcuts" was not fetched), limits, tailnet reachability. Developer forum
  threads 107964 / 2023 / 843751 (2026) disagree about phoneless networking. **Spike W0.**
- **Web Push crypto** (RFC 8030 delivery, RFC 8291 `aes128gcm` encryption, RFC 8292 VAPID): all of it is ECDH P-256, HKDF-SHA256,
  AES-128-GCM and an ES256 JWT; `ring` provides each; RFC 8291 §5 has a full worked example to test against. Not fetched here; read
  the RFCs before step 3.
