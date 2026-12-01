# `katniss-paneld` socket protocol (v4)

The contract between the daemon and every UI surface (Omarchy panel plugin, `katniss-panel-app`, bar widget,
`katniss-panel` CLI, test clients). **Freeze it at the end of Phase 1** so UI work can proceed against a mock
daemon while the engine is built (see `EXECUTION-PLAN.md`). Any later change must bump `protocol`.

**v2** (D22, Phase 8 L1) adds the applications, clipboard and calculator ops in §4 "Launcher". Every
v1 op is unchanged. Plugin, app and daemon ship in one package, so there is no cross-version
negotiation: a v1 client gets the restart message (§3).

Upstream reference: the app talks to its engine in-process (`Engine.swift`, `AppModel.swift`); this
protocol is the Linux replacement for that boundary. The *worker* protocol (`ARCHITECTURE.md` §A.7) and
the *index-service* protocol (`IndexService.swift`) are separate, internal, and stay byte-compatible
with upstream.

---

## 1. Transport

- Unix stream socket at `$XDG_RUNTIME_DIR/katniss-panel/katniss-paneld.sock`. The directory is created `0700` and the
  socket `0600`. Reject peers whose `SO_PEERCRED` uid differs from the daemon's.
- Framing: one UTF-8 JSON object per line (`\n`). Max line **4 MiB**; a longer line closes the
  connection with `{"error":"too_large"}`.
- Many concurrent clients. Each connection is independent; the daemon never blocks on a slow reader.
  Each connection has a bounded outbound queue (256 messages). On overflow the daemon drops queued
  `status` events (only the newest one is kept) and never drops responses.
- Socket activation: `katniss-paneld.socket` (systemd) so the first client starts the daemon. A UI that
  can't connect within 2 s shows the "Katniss isn't running" state with a **Start** action
  (`systemctl --user start katniss-paneld`), never a spinner forever.

## 2. Envelope

```jsonc
// request (client → daemon)
{"id": 17, "op": "search", ...params}
// response (exactly one per request, same id)
{"id": 17, "ok": true, ...result}
{"id": 17, "ok": false, "error": {"code": "not_ready", "message": "Model is downloading", "retry_ms": 1000}}
// event (daemon → subscribed clients, no id)
{"event": "status", ...}
```

- `id` is a client-chosen positive integer, unique per connection.
- Error `code`s are a closed set: `bad_request`, `unknown_op`, `not_ready`, `cancelled`, `superseded`,
  `not_found`, `io`, `busy`, `internal`, plus `not_allowed` (v3) and `bad_key` (`ext-ui-4`: an extension view's
  action claims a key outside the key pool). UIs map codes to copy and never show raw `message`s except
  in a "Details" disclosure.
- Unknown fields are ignored (forward compatibility). Missing optional fields take the documented
  defaults.

## 3. Handshake

The first request on every connection:

```json
{"id":1,"op":"hello","protocol":2,"client":"panel","pid":1234}
→ {"id":1,"ok":true,"protocol":2,"daemon":"0.1.0","capabilities":["code","audio","video","ocr"],
   "state":"ready|onboarding|model_missing|model_downloading"}
```

The daemon speaks v2 and v3 (D34: v3 only adds ops). It answers `hello` with the client's own
version, so a v2 panel keeps working beside a v3 one. Any other version gets `ok:false,
code:"bad_request"` and the UI shows "Katniss was updated, restart it".

`capabilities` gains `apps`, `clipboard` and `calc` (D22) as the daemon serves them: `calc` since
L2c, `apps` since L2, `clipboard` since L3. `katniss-paneld --mock` advertises and serves all three from
canned fixtures.

## 4. Operations

### Query path (hot, per keystroke)

| op | params | result | notes |
|---|---|---|---|
| `panel_opened` | `{}` | `{}` | Same as upstream `prewarm`: starts the text worker if it's down and loads the vector matrix. Idempotent. |
| `typing` | `{text, code}` | `{}` | Embed-ahead. The daemon embeds the latest text in the background and caches it (`QueryVectorCache(256)`). It is fire-and-forget: if a newer `typing` arrives first, the older one is dropped. |
| `search` | `{text, mode:"keyword"\|"hybrid", code, kinds?, limit=60, prefix_last, gen}` | `{gen, groups, weaker, took_ms, meaning:"used"\|"skipped"\|"unavailable", counts?}` | `gen` is a client counter. `kinds` filters after scoring, so a filtered list ranks as the unfiltered one does; `counts` (`{screenshots, images, documents, video, audio, code}`, absent when empty) is the number of strong results per kind for the query **without** `kinds` — the UI's kind-tab counts (`SearchWindow.swift:311`). Added 2026-10-14; older clients ignore it. A new `search` **supersedes** all older in-flight searches from the same connection, which are answered `superseded`. The UI renders a response only if `gen` is its latest. `keyword` mode must never wait for the model. |
| `cancel` | `{target_id}` | `{}` | Best effort. |

Vectors never cross this socket. The UI sends text, and the daemon owns embedding, caching and
fusion. This replaces the earlier `embed_query`/`search{vector}` draft: shipping 768 floats to QML
would only add latency.

**Result row** (one shape for all surfaces; it mirrors `ResultRow` in `Results.swift`):

```jsonc
{
  "id": "/home/u/Documents/tax.pdf",       // path (see §6 for non-UTF-8)
  "name": "tax.pdf", "folder": "~/Documents",
  "kind": "pdf", "segment": "page", "segment_id": 812,
  "loc": 3, "loc_end": null, "focus": null,
  "place": "p. 3",                          // computed by the daemon: "0:06", "♪ 0:25", "L12–40"
  "excerpt": "… the «refund» was …",        // « » marks matched words
  "matched_meaning": true, "matched_words": false,
  "reason": "Similar meaning",              // computed by the daemon from upstream `reason`
  "modified": 1760000000, "size": 182233,
  "duration": null, "info": {},
  "thumb": "thumb://812@132"                // resolve with `thumbnail` (§4 Previews)
}
```

Groups: `{"kind":"screenshots","title":"Screenshots","rows":[...],"total":N}` in upstream order.
`weaker` is the rows folded by `strongCount`.

### Previews & thumbnails (all generated off the UI thread by the daemon)

| op | params | result |
|---|---|---|
| `thumbnail` | `{segment_id or path, size, code?}` | `{file}` is a PNG/JPEG path in `$XDG_CACHE_HOME/katniss-panel/thumbs/` (sizes 64/132/264/528). For whole files, check the freedesktop thumbnail cache (`~/.cache/thumbnails/{normal,large,x-large}`) first. `code:true` looks up the segment in `code.sqlite` (ids are per-store). |
| `preview` | `{segment_id, width, code?}` | `{type:"image"\|"pdf_page"\|"code"\|"text"\|"audio"\|"video", file?, band?:[y0,y1], lines?:[{n,text}], focus_line?, text?, peaks?:[...], frame?, start?, end?, duration?}` For a PDF page, `band` is the matched band in page coordinates 0–1. For audio, `peaks` holds about 400 normalized values for the waveform. `code:true` uses the code index; segment ids do not cross `index.sqlite` / `code.sqlite`. |
| `text_of_segment` | `{segment_id, code?}` | `{text, original?}` |

The daemon caches previews (LRU, 256 MB on disk under `$XDG_CACHE_HOME/katniss-panel/previews`) and serves
repeat requests in under 5 ms.

### Actions

| op | params | effect |
|---|---|---|
| `open` | `{segment_id\|path, code?, loc?}` | Opens at the matched place: `evince -p` / `zathura -P` for PDF pages, `mpv --start=` for media, the editor at the line for code, otherwise `xdg-open`. Neovim (and Helix) run in `xdg-terminal-exec`. If the chosen editor is missing, the next installed one, then `xdg-open`. See `PORT-MAP.md` §D `CodeEditors`. |
| `reveal` | `{path}` | `org.freedesktop.FileManager1.ShowItems`, falling back to opening the parent folder. |
| `copy_path` | `{path}` | Returns `{text}`. The daemon also copies the file to the clipboard with `wl-copy` (D21): `image/*` for pictures, `text/uri-list` for everything else. |
| `quick_look` | `{segment_id}` | Asks `katniss-panel-app` to open the large preview at the place, starting the app if needed. |

### Indexing control & settings

| op | params | result |
|---|---|---|
| `subscribe` | `{topics:["status","folders","model"]}` | Sends a snapshot event immediately, then a stream of changes. |
| `status` | `{}` | One `status` snapshot (same shape as the event). |
| `pause` / `resume` | `{}` | |
| `sync` | `{code?:bool}` | Forces a reconcile. |
| `config_get` | `{}` | The full config (§5). |
| `config_set` | `{patch}` | Validates, writes `config.toml` atomically, applies, and returns the new config. Folder changes restart the helper the way upstream `setFolders` does. |
| `estimate` | `{paths:[...], code?:bool}` | `{per_path:[{path, files, by_kind, est_seconds, est_bytes, skips:[...]}]}`, streamed per path as `estimate` events. |
| `model_status` | `{}` | `{present, verified, bytes, total, downloading, error?}` |
| `model_download` | `{action:"start"\|"cancel"}` | Sends progress as `model` events. |
| `doctor` | `{}` | The same report as `katniss-panel doctor --json` (see `ROBUSTNESS.md`). |
| `set_hotkey` | `{chord}` | Writes the Hyprland bind (see `UI-DESIGN.md` §8). Returns `{conflict?: "Toggle top bar"}`. |

### Launcher (v2)

`LAUNCHER-PLAN.md` §3 is the design; this is the contract. Request params that name an app or a
clipboard entry are `app_id` / `clip_id`, because a bare `id` would collide with the envelope's
request `id` (the op's params are flattened into the envelope).

| op | params | result |
|---|---|---|
| `apps_query` | `{text="", limit=8, gen, commands?:[id]}` | `{gen, rows:[AppRow], took_us?, commands?:[{id, frecency, term?}]}`. An empty `text` returns frecency order. Rows are ranked with what was learned (D19 as amended): an app opened before with this query (`term` `exact`/`prefix`) comes first. `commands` echoes the requested built-in command ids that have been run, with the same signal for `text`, so the UI can rank its command section. Supersedes the connection's older `apps_query`. |
| `app_launch` | `{app_id, action?, query?}` | `{}`. Runs `uwsm-app -- gtk-launch <id>.desktop` (actions: their `Exec`, split like Quickshell), records a launch, and learns `query` (what was typed when the app was picked) as a search term. `not_found` for an unknown app or action, `io` when the launcher can't start. |
| `command_run` | `{command_id, query?}` | `{}`. A built-in command ran from the search: learned like an app launch (`cmd:<id>`). Any id is accepted. |
| `app_hide` | `{app_id, hidden}` | `{}`. Writes `~/.config/katniss-panel/launcher.hides`. |
| `home_get` | `{}` | `{pins:[{item_id, app?:AppRow}]}`: Home's pinned items in order (D37). `item_id` is `app:<desktop id>` or `cmd:<command id>`; an app item carries its row, and a pinned app that isn't installed (or is hidden) is left out until it's back. Added 2026-11-18 (additive, D34 rule). |
| `home_pin` | `{item_id, pinned, position?}` | `{}`. Pins at `position` (clamped, default last) or unpins; pinning a pinned item moves it. `bad_request` for other id shapes. Stored in `state.sqlite` `home_pins` (schema v6). |
| `clip_query` | `{text="", kinds?:[ClipKind], limit=50, offset=0, gen}` | `{gen, rows:[ClipRow], total}`, pinned first, then most recently copied or pasted. `text`: every word must match, as a case-insensitive substring of the preview or the first 2 KiB of the content (`creation` finds `AccountCreation`, `#F2A`, `://`), or as a word prefix anywhere (FTS, the index's tokenizer). An unknown kind is `bad_request`. `limit` ≤ 500. |
| *(ClipRow)* | — | Gains `expires_at` (Unix seconds) on one-time codes (D38); absent otherwise. `config.clipboard.protect_sensitive` (default true) turns the filter on. |
| `clip_get` | `{clip_id}` | `{row, text?, html?, files?:[path], image?:{file,w,h}, truncated?}`. Text and HTML are capped at 256 KiB. `not_found` for an unknown id. |
| `clip_paste` | `{clip_id, mode="paste"\|"copy"\|"plain"}` | `{}`. The UI hides the panel first (D21). Restores the stored type: text as `text/plain`, HTML as `text/html` (`plain`: its text), an image with its MIME, files as one `text/uri-list` (`plain`: the paths as text). `paste`/`plain` then send Shift+Insert after 150 ms. Moves the entry to the top. `not_found` for an unknown id or when the image or every file is gone, `io` when `wl-copy` fails. The daemon ignores captures for 1 s after it, so its own copy is not stored again. |
| `clip_pin` | `{clip_id, pinned}` | `{}`, or `not_found`. |
| `clip_delete` | `{clip_id}` | `{}`, or `not_found`. |
| `clip_clear` | `{keep_pinned=true}` | `{removed}` |
| `clip_pause` | `{minutes?}` | `{paused_until}`: a Unix time, `0` = capturing, `-1` = until resumed. `minutes:0` resumes, absent pauses until resumed. |
| `clip_ingest` | `{types:[mime], offers:[{mime, file}], source_app?}` | Internal: only `katniss-panel clip-capture` run by the daemon's own `wl-paste --watch` (checked by peer pid ancestry) may send it, and only with files in `$XDG_RUNTIME_DIR/katniss-panel/clip-spool/`; anything else is `bad_request`. Returns `{clip_id, new}`, or `{skipped:true}` (paused, excluded app, sensitive, empty). The daemon deletes the spool files. |
| `clip_import` | `{source="omarchy"}` | `{imported, skipped}`. Copies `~/.local/state/omarchy/clipboard-history.json` and its images in (newest first, 1 s apart); entries already stored are skipped, Omarchy's files are left alone. Another `source` is `bad_request`. |
| `calc` | `{text, force=false, gen}` | `{gen, result?: CalcResult, error?, took_us?}`. No `result` means "not a calculation" (no card). `error` only with `force`. Supersedes the connection's older `calc`. |
| `calc_history` | `{limit=20}` | `{rows:[{expr, result, at}]}`, newest first. |
| `calc_copy` | `{text, expr?, mode="paste"\|"copy"}` | `{}`, or `io` when the clipboard can't be written (no compositor). Same clipboard path as `clip_paste`; `expr` is added to `calc_history` only after a successful copy. |
| *event* `clipboard` | — | Topic `"clipboard"` on `subscribe`: `{added?:ClipRow, removed?:[clip_id]}`, coalesced ≤ 4/s. |

Optional fields are **absent** when empty, never `null`. `ClipKind` is the closed set `text`,
`link`, `color`, `code`, `image`, `files`, `html`. `CalcResult.kind` is `number`, `unit`, `base`,
`date` or `duration`.

```jsonc
// AppRow
{"id":"firefox","name":"Firefox","generic":"Web Browser","comment":"…",
 "icon":"/usr/share/icons/hicolor/scalable/apps/firefox.svg", "icon_name":"firefox",
 "terminal":false, "actions":[{"id":"new-private-window","name":"New Private Window"}],
 "source":"/usr/share/applications/firefox.desktop",
 "launches":14, "last_launched":1791869000, "matched":[[0,4]],   // char ranges in name, [start,end)
 "learned":{"frecency":101.0, "term":"exact"}}  // absent if never opened; frecency ≥ 1 (a first
   // open scores 101, halving every 10 days, +100 per open); term: exact | prefix | overbounds

// ClipRow
{"id":812, "kind":"text", "preview":"firewall rules for…", "mimes":["text/html","text/plain"],
 "bytes":1824, "thumb":"/home/u/.cache/katniss-panel/clip/812@132.png", "files":2, "color":"#F2A22A",
 "domain":"github.com", "source_app":"firefox",
 "created":1791869354, "last_used":1791869354, "uses":3, "pinned":false}

// CalcResult
{"expr":"1920*1.25 + 15%", "pretty_expr":"1920 × 1.25 + 15%", "display":"2,760", "copy":"2760",
 "kind":"number", "unit":"cm", "approx":false, "alts":[{"label":"Hex","copy":"0xac8"}]}
```

### Desk (v3, Phase 9, `PHASE9-PLAN.md`, D29–D34)

Island, process monitor, system commands, timers and snippets. Types are `katniss_panel_proto::desk`.
Fields named after their object (`activity_id`, `timer_id`, `snippet_id`, `command_id`): a bare `id`
would collide with the envelope, and for the same reason a reply that carries a timer or a snippet
wraps it (`{"timer": …}`, `{"snippet": …}`). `capabilities` gains `island`, `procs`, `system`,
`timers`, `snippets`. Error code `not_allowed` (v3) is the kill policy's refusal (D30).

| Op | Params | Reply / events |
|---|---|---|
| `island_post` | `{activity}` (id ≤ 64, title ≤ 120, ≤ 3 buttons, progress 0…1) | `{}`; `island` event `{activities}` to subscribers |
| `island_dismiss` | `{activity_id}` | `{dismissed}` (a finished timer's row goes too) |
| `island_post` activity `needs_you` | `bool` (todo 730; additive) | it waits for the person: the Island keeps it in its own pressable row beside her face (which shrinks to a line to make room), and katniss-paneld never expires it on its `ttl`: it stays until a button is pressed or it is `island_dismiss`ed. A re-post of an identical activity is not broadcast again. An older panel lists it by priority as before |
| `island_post` button `opens` | `{ext, view_id, params?}` (Phase 15, P-D43; additive) | pressing the button also opens that extension view in the panel, `params` reaching the extension in `ext_view_open`; the `island_action` event is sent as before |
| `island_action` | `{activity_id, action}` | `{}`; built-in producers act (keylock `unlock`; timer `pause`/`resume`/`add60`/`add300`/`cancel`/`dismiss`); every subscriber gets `{"event":"island_action", activity_id, action}` |
| `island_list` | — | `{activities}` |
| `island_post` activity `voice` | `{state, text, heard?, fixes?, steps?, tools?, choices?, buttons?, tone?, quiet?, folded?, conversation?, proposal?}` (A17.12, capability `island-voice`; additive). `state` is one of summoned, listening, heard, working, speaking, asking, confirm, done, error; ≤ 3 choices, 3 buttons, 6 steps, 6 tools; ≤ 16 KiB | the panel draws the activity as her face (VoiceIsland) instead of the plain pill; a panel without `island-voice` ignores it |
| `island_post` activity `console` | `{shape, width, tabs[], visible, turns[{heard, lede, step, blocks[], buttons[]}], overview[], focus, pinned}` (A21, capability `island-console`; additive; ≤ 256 KiB; `shape` one of pill, face, card, console, overview). Blocks are the renderer's plus `results`, `suggestions`, `preview`; a `{type: "markdown", text}` block is turned into blocks by the panel | the panel draws her console (ConsoleView) instead of her face; its gestures come back as `island_action` (`tab:N`, `row:N`, `say:<text>`, `suggest:<text>`, `focus:1`, `close`, `send`, `cancel`); `voice.state` gains `news` (A18.5) |
| `voice_level` | `{source: mic\|speech, level: 0…1, t?}` (A17.12, `island-voice`) | `{sent}` (false when coalesced: ≤ 30 a second per source); `{"event":"voice_level", source, level, t?}` to subscribers of the `voice_level` topic only (`subscribe {topics: ["voice_level"]}`) |
| `proc_subscribe` | `{interval_ms=1000 (250…10000), sort: cpu\|gpu\|ram\|disk, group: app\|pid, all_users}` | `{}`; `proc` events `{sort, group, totals, rows (≤ 200), cost_ms, cpu_ms, profile}` on this connection until `proc_unsubscribe` or close |
| `proc_unsubscribe` | — | `{}` |
| `proc_detail` | `{pid}` | `{pid, ppid, name, cmdline, exe, threads, state, pss, started, user, engines:[{engine, busy}], history, app_key, app_history, protected}` |
| `proc_kill` | `{pids, signal: term\|kill, confirm?}` | `{sent, alive}` (`alive`: still there after 500 ms) / `not_allowed` |
| `system_commands` | — | `{commands:[SystemCommand], omarchy:[{id, name, script, subtitle, group, terminal}], themes, current_theme, menu:[MenuRow], menu_ready}`. `menu` (D35) is Omarchy's menu tree, visible rows only, in menu order: `{id, parent, kind:"menu"\|"action"\|"link", label, icon, path, depth, order, checked?, title?, description?, aliases?, target?, dup_of?}`. `label` is raw; `checked: true` where Omarchy would append ` ✓`; `dup_of` names the curated command with the same argv; no action strings. Guards and providers come from a background pass the request starts; `menu_ready` is false until the first one has landed (every row shows meanwhile, as in Omarchy). |
| `system_run` | `{command_id}`: a curated id, `omarchy:<script>`, `theme:<name>`, `menu:<item id>` | `{}`; a toggle waits (≤ 4 s) and answers `{state}` / `not_found`. `menu:` runs a visible action row's action as `uwsm-app -- bash -lc <action>`; a submenu, a hidden row or an unknown id is `not_found` |
| `timer_start` | `{text}` (a bare number is minutes) or `{seconds, label}` | `{timer}` |
| `timer_parse` | `{text}` (a bare number needs the word "timer") | `{spec: {seconds, label, at?} \| null}` |
| `timer_list` | — | `{timers}` (finished ones kept 10 min) |
| `timer_pause` / `timer_resume` | `{timer_id}` | `{timer}` |
| `timer_add` | `{timer_id, seconds}` (on a finished one: starts it again, snooze) | `{timer}` |
| `timer_cancel` | `{timer_id}` | `{cancelled}` |
| `snippet_query` | `{text, limit=50}` | `{rows:[Snippet]}`: exact keyword, then name prefix, then FTS (bm25); empty text = recently used |
| `snippet_get` | `{snippet_id}` | `{snippet}` / `not_found` |
| `snippet_save` | `{snippet}` (`id` 0 creates; a keyword in use is refused) | `{snippet}` |
| `snippet_delete` | `{snippet_id}` | `{deleted}` |
| `snippet_paste` | `{snippet_id, mode: paste\|copy, args}` | `{text}` (D21 path; a missing `{argument}` → `bad_request` "needs <name>") |
| `snippet_import` / `snippet_export` | `{path}` (Raycast JSON `[{name, text, keyword}]`) | `{imported, skipped}` / `{exported}` |

Topic for `subscribe`: `island` (snapshot on subscribe, then the whole list on every change).
Golden transcript: `tests/proto/v3-desk.jsonl`.

### Scriptable (2026-11-27, `CLAUDE.md` "Scriptable by design"; additive, no protocol bump)

What the panel used to do itself (shell IPC, `Quickshell.execDetached`, the `katniss-panel` CLI), as ops any client can send. The hello
capability `scriptable` says a daemon has them; a client checks it before sending one. Golden transcript:
`tests/proto/v4-scriptable.jsonl`.

| Op | Params | Reply / effect | Confirmation |
|---|---|---|---|
| `panel_show` | `{view?, ext?, view_id?, params?, query?}` | `{panels}`; event `panel_show {view? \| ext, view_id, params; query?}` to every panel (connections that sent `ext_list`). `view` is a built-in view's short name (`clipboard`, `timers`, `procs`, `snippets`, `settings`, `omarchy`, `themes`, `menu`, …; a name the panel doesn't know opens the search); `ext` + `view_id` must be a declared view of a connected extension (`not_found`); neither: the search. `query` (≤ 500 chars) is typed in. `not_ready` when no panel is connected. The same as `omarchy-shell katniss-panel desk <view>` / `… ext <ext> <view>`. | none: it only shows |
| `open_url` | `{url}` | `{}`; `xdg-open <url>`. Only `http://`, `https://`, `mailto:` and `obsidian://` with something after the scheme, no spaces or control characters; anything else is `bad_request`. The clipboard's "Open in browser" and a link in a clip's detail use it. | none |
| `proc_list` | `{text="", sort=cpu, group=app, limit=20 (≤ 200)}` | `{rows:[ProcRow], count, totals}`: one look, without a subscription (a second sample 0.4 s later when the sampler has no rates yet). `text` matches a row's name or app id, case-insensitive. Own processes only, as the view. For `proc_detail` / `proc_kill` by name. | — |
| `keyboard_lock` | `{seconds}` (≥ 1; the CLI caps it at 30 min) | `{lock}`: runs `katniss-panel keyboard lock <seconds>` (the unlock timer is scheduled first, D27), then re-posts the Island's countdown. The Lock Keyboard view sends it. `io` with the CLI's message when it can't lock. | none: the Island's Unlock and the timer undo it |
| `keyboard_unlock` / `keyboard_status` | `{}` | `{unlocked}` / `{lock}`: `katniss-panel keyboard unlock` / `status`. | — |
| `autostart_get` / `autostart_set` | `{}` / `{on}` | `{on, state}` (`state`: `katniss-panel autostart status`'s word: `enabled`, `disabled`, `unavailable`, …). `set` runs `katniss-panel autostart on\|off` (`systemctl --user enable\|disable --now katniss-paneld.socket`). Settings → Start at login uses them. | — |

### Extensions (v4, Phase 12, D39; the contract for authors is `EXTENSIONS.md`)

An extension is a connection that says `hello` with `client:"extension"` and registers. `capabilities`
gains `extensions`; a v2 or v3 `hello` is still accepted. The extension's own id is `ext` (a bare `id`
would collide with the envelope). The daemon routes and never interprets rows.

| Op | From | Notes |
|---|---|---|
| `ext_register` `{ext, name, version?, icon?, commands?, sources?, views?}` | extension | `ext` matches `[a-z0-9][a-z0-9.-]{2,63}`; a prefix has one owner (`busy`); a switched-off extension gets `not_allowed` |
| `ext_update` `{commands?, sources?, views?}` | extension | partial replace |
| `ext_rows` `{request_id, rows, done}` | extension | answer to `ext_query`; dropped after the source's `deadline_ms` or when superseded (`{dropped:true}`) |
| `ext_view_rows` `{view_session, rows, status?}` | extension | replaces a view's list |
| `ext_preview` `{request_id, preview}` | extension | `markdown`, `text` (streamed), `form`, `image`; relayed with `preview.blocks` for markdown (17.D) |
| `ext_text` `{stream_id, delta?, replace?, done?, error?, status?, sources?, suggestions?, finish?}` | extension | broadcast to panels with `blocks` of the text so far (17.D; omitted for a part alone on a finished stream); v5 parts relayed cleaned, `finish` implies `done` |
| `ext_toast` `{text, ttl_ms?, style?, action?, toast_id?}` | extension | shown if the panel is open; v5: the same `toast_id` replaces the visible toast in place |
| `ext_push` `{view_session?, view_id, params?}` | extension | v5: event `ext_push {view_session, ext, view_id, params}` to that session's panel (to every panel when `view_session` is absent); `not_found` for an unknown session or view |
| `ext_view_detail` `{view_session, preview, actions?, status?, clear_query?}` | extension | v5: a `detail` view's surface; event `ext_view_detail` with the cleaned preview (blocks added only when absent), cleaned actions, `status`, `clear_query`; `{dropped:true}` for a session that isn't the caller's |
| `ext_view_state` `{view_session, loading?, status?, search_accessory?, empty?, scope?}` | extension | `ext-ui-4`: event `ext_view_state {view_session, ext, …}` to that session's panel carrying only the fields sent: `loading` (bool: the loading bar, and a list skeleton while the list is empty), `status` (string replaces the action bar's text; `null` restores the view's own), `search_accessory` (an Accessory replaces it; `null` removes it), (round 2) `empty` (`{title, subtitle?, icon?}` replaces the declared empty text; `null` restores it; other keys dropped) and `scope` (a scope id the view declares selects that tab; `null` selects none until the user picks one). All persist across push/pop like the rest. `not_found` for an unknown session or one that isn't the caller's (no `unknown_view` code exists; this matches `ext_push`); `bad_request` for a malformed accessory, an `empty` without a `title`, or a `scope` the view doesn't declare |
| `embed_texts` `{texts, purpose}` | any | ≤ 64 texts of ≤ 8 KiB; `{vectors:[base64 fp16 LE], dim, model}`; `not_ready` while the worker is down |
| `ext_list` | panel | registered and known extensions with `state` (`connected`, `not_running`, `starting`, `restarting`, `failed`, `disabled`), `managed`, `reason`; subscribes the connection to ext events |
| `ext_query_main` `{text, gen}` | panel | fans out to the matching sources; reply `{gen, matched:[{ext,source}]}`; answers arrive as `ext_rows` events |
| `ext_view_open` `{ext, view_id, params?}` | panel | `{view_session, view}` |
| `ext_view_query` `{view_session, text, filter?}` · `ext_view_close` `{view_session}` | panel | |
| `ext_select` `{ext, row_id, view_session?}` | panel | asks for a preview; `{request_id}` |
| `ext_run` `{ext, row_id, action_id, view_session?, form?, query?, value?}` | panel | forwarded as `ext_action` (`query` only when sent: ↵ with text in a detail view; `ext-ui-4`: `value` always with `row_id:"accessory"`, `null` when absent, else only when non-null) |
| `ext_restart` `{ext}` | panel | managed extensions only |

Events to an extension: `ext_query`, `ext_cancel`, `ext_view_open`, `ext_view_query`, `ext_view_close`,
`ext_preview_request`, `ext_action`. Events to a panel: `ext_changed`, `ext_rows` (with `gen`, `ext`,
`source`), `ext_view_rows`, `ext_view_closed`, `ext_preview`, `ext_text`, `ext_toast`, and (v5) `ext_push`,
`ext_view_detail`, and (`ext-ui-4`) `ext_view_state`. Config adds
`[extensions.<id>] enabled`.

### `status` event

```jsonc
{"event":"status",
 "phase":"idle|syncing|indexing|finishing_long_files|waiting_for_model|paused|error",
 "paused_reason": null,            // "user" | "battery" | "thermal" | "power_saver"
 "main": {"done":120,"total":900,"current":"~/Pictures/x.png"},
 "code": {"done":0,"total":0},   // the running code pass, cumulative (a file saved mid-pass adds to `total`;
                                 // `done` never goes back); 0/0 between passes and for the first 2 s of one
 "missing_roots": [], "unreadable_roots": [],
 "counts": {"screenshots":120,"images":800,"documents":44,"video":3,"audio":9,"code":0},
 "worker": "down|starting|ready", "vectors_loaded": true,
 "last_error": null,
 "clip_paused_until": -1}         // Phase 8 L4; absent while the clipboard is captured. -1 = paused until resumed,
                                  // else a Unix time (in the past = capturing again)
```

The daemon coalesces status events to at most **4 per second**, enough for a smooth progress ring
without flooding QML.

## 5. Config (`~/.config/katniss-panel/config.toml`)

It mirrors `AppSettings.swift` field-for-field, and the daemon is the only writer:

```toml
roots = ["~/Desktop", "~/Documents", "~/Downloads", "~/Pictures"]
excluded_folders = []
excluded_types = []
index_dir = "~/.local/share/katniss-panel/index"
models_dir = "~/.local/share/katniss-panel/models"
hotkey = "SUPER + D"
index_on_battery = false
encoder_idle_seconds = 600
onboarded = false
code_roots = []
code_excluded = []
code_editor = ""          # "" = auto/xdg-open
code_quiet_seconds = 2    # "Re-read code after": the code watcher's quiet while a helper runs; with none it
                          # waits for 60 s of quiet (upstream's codeQuietSeconds) and 5 min after the last
                          # helper ended. At most 10 min from the first change either way
index_speed = "gentle"    # D28: "gentle" | "balanced" | "full"; absent = gentle. Paces the GPU,
                          # caps CPU and keeps indexing on efficiency cores; a change restarts the helper
[ui]
reduce_motion = false     # also follows the system preference
pop_to_root_seconds = 90  # the panel reopens where it was left this long after closing; 0 = blank
[clipboard]               # Phase 8 L3; absent in older files = these defaults
capture = true            # run the wl-paste --watch capture
max_entries = 1000        # pinned entries are never evicted
max_age_days = 30
max_blob_mb = 512
max_entry_mb = 64         # larger copies are not stored
excluded_apps = ["1password", "bitwarden", "com.bitwarden.desktop", "keepassxc", "org.keepassxc.keepassxc"]
                          # Hyprland window classes, case-insensitive
```

The daemon watches `config.toml`. A hand edit is validated: an invalid file is logged, the previous
valid config is kept, and `status.last_error` explains the problem.

## 6. Paths that aren't UTF-8

Linux paths are bytes; JSON strings are not. Any path that isn't valid UTF-8 is sent as
`{"b64": "<base64 of raw bytes>", "display": "<lossy UTF-8>"}` wherever a path appears. The UI shows
`display` and echoes the object back unchanged. The same rule applies in SQLite: see `PORT-MAP.md`
§Linux deltas.

## 7. Conformance

- `crates/katniss-panel-proto` holds the serde types, and `ui/qml/Katniss/Client.qml` is the only QML code
  that speaks this protocol.
- `tests/proto/*.jsonl` holds golden request/response transcripts (v1 ops and `v2-*.jsonl`),
  replayed against `katniss-paneld --mock` (canned results and synthetic latency) in CI. The real daemon's
  handshake and op behavior is covered by `crates/katniss-paneld/tests/daemon.rs`, because its results
  depend on a real index rather than fixtures.
- `katniss-paneld --mock` is a Phase-1 deliverable. It is what lets UI work start in week 2.

### Extension UI additions (Phase 14, P-D42)

Additive fields inside protocol v4 (`hello` capabilities gains `ext-ui-2`): row `accessories` and `group_tone`; view
`default_chip`; `ext_view_rows.counts` (`{chip id: n}`); markdown preview `title` and `properties`; `ext_toast.action`
(`{id, label, keys?}`, answered by `ext_action` with `row_id:"toast"`); keys `ctrl+1`…`ctrl+9`. The daemon cleans each
(unknown tones, keys and half-filled entries are dropped, never drawn half). Details: `EXTENSIONS.md`.

### Blocks (Phase 17.D, P-D45)

Additive, daemon-written fields inside protocol v4: an `ext_preview` event whose preview has `type:"markdown"` carries
`preview.blocks` (the markdown parsed by `crates/katniss-paneld/src/blocks.rs`; `markdown` is kept), and every `ext_text` event
carries `blocks` of the stream's whole text so far (`initial`, then deltas, `replace` restarting it; ≤ 64 KiB per stream,
per extension and `stream_id`, dropped on `done`, `error` or disconnect). Older panels ignore the field. Block shapes and
the allowed inline HTML: `EXTENSIONS.md` §Blocks.

### Protocol v5 (Phase 17.G, capability `ext-ui-3`)

Additive inside protocol v4; the author's contract is `EXTENSIONS.md` §Protocol v5. `hello` capabilities gain `ext-ui-3`.
New extension ops `ext_push` and `ext_view_detail` (table above); `ext_text` gains the parts `status`, `sources`
(`[{n, title, meta?, kind?, target?}]`, title required, `n` defaulting to the position, ≤ 64), `suggestions` (strings,
≤ 3) and `finish` (`{elapsed_ms, model?}`, ending the stream); `ext_toast` gains `toast_id`; `ext_run` / `ext_action` gain
`query`. View declarations are normalised at `ext_register` / `ext_update`: `layout` is `list-detail` (default; v4
`list-preview` is rewritten to it), `detail` or `list` (`ext-ui-4` adds `grid`), anything else is `bad_request`; `scopes` / `default_scope` are
copied to `chips` / `default_chip` when those are absent; a non-string `icon` is dropped. A row's or a detail's action
may carry `push: {view_id, params}` (kept only with a `view_id`; `params` default `{}`). Previews keep extension-sent
`blocks` and a text preview's `blocks_before`, cleaned by `crates/katniss-paneld/src/ext_blocks.rs` (kinds of 17.D plus
callout, sources, transcript, diff, mail with `collapsed`, turn, properties; inline HTML cut to the 17.D tag set; ≤ 6
deep; ≤ 256 KiB JSON else `bad_request`); katniss-paneld adds `blocks` from `markdown` only when there are none. `island_post`
`icon` is passed through untouched (a Lucide name).

### Blocks of `ext-ui-4` (Phase 17.Q)

Extension blocks gain `timeline` (`items[{time, title (inline Markdown → H) | html (H), meta?, icon?, tone?}]`, ≤ 500,
the rest counted in `more`), `metrics` (`items[{label, value, tone?, hint?, sparkline?: [number]}]`, ≤ 16 tiles, ≤ 120
finite samples each) and `image` (`{path, alt, max_height?}`: kept only when `path` (or `file`, or a `file://` URL with
no percent-escapes) is an absolute path without `..` to a png/jpg/jpeg/gif/webp/bmp that katniss-paneld can `stat` as a file,
else `path: ""` (the panel's error state); `max_height` clamped to 48–1200). Tones are `accent`, `success`, `warning`,
`danger`, `info`, `neutral` (v4 `ok`/`warn`/`blue`/`muted` mapped; anything else dropped); an icon is kept when it looks
like a Lucide name. Cleaning is idempotent. Shapes: `EXTENSIONS.md` §Protocol v5, "Blocks of ext-ui-4". An extension sends
them only when `hello` lists `ext-ui-4`.
### `ext-ui-4` (Phase 17 completion contract)

Additive inside protocol v4; the author's contract is `EXTENSIONS.md` §ext-ui-4. `hello` capabilities gain `ext-ui-4`;
an extension sends these shapes only when it is listed.

- New extension op `ext_view_state` (table above). Round 2 (Phase 17.Q, still `ext-ui-4`): it also carries `empty` and
  `scope` (table above); a Katniss that predates them ignores the two fields.
- View declarations may carry `search_accessory`, one of `{kind:"dropdown", id, label?, options:[{id,label}], value}`,
  `{kind:"date", id, label?, value:"YYYY-MM-DD"|null, placeholder?}`, `{kind:"status", text, icon?}`. katniss-paneld cleans it
  (unknown fields dropped; a dropdown's options without both `id` and `label` dropped, at most 64, `value` outside them
  becomes the first option's id; a date `value` must be a real `YYYY-MM-DD` or null); a missing `id`/`text`/`options`,
  an unknown `kind` or a bad date is `bad_request` naming the view. The same cleaning applies to `ext_view_state`.
  A change in the panel is `ext_run {row_id:"accessory", action_id:<accessory id>, value, query, view_session}` →
  `ext_action` with the same fields.
- Keys: an action's `keys` is one of `enter`, `ctrl+enter`, `shift+enter`, `ctrl+1`…`ctrl+9`, `ctrl+shift+n`, `ctrl+d`,
  `ctrl+t`, `ctrl+l`, `ctrl+r`, `ctrl+s`, `ctrl+shift+p`, `ctrl+g`, `ctrl+up`, `ctrl+down`, `ctrl+e`, `ctrl+c`,
  `ctrl+shift+c`, `ctrl+delete`, `ctrl+z`. View declarations may carry view-level `actions` (`[{id, label, keys?, icon?,
  style?, confirm?, push?}]`, run by the panel with `row_id:""`); one whose `keys` is anything else (v4's `ctrl+n` and
  `space` included, or a non-string) fails `ext_register` / `ext_update` with `bad_key` and a message naming the view,
  the action and the key. A row's (or `ext_view_detail`'s, or a main-search row's) action with such a key keeps the
  action without `keys`; katniss-paneld logs the drop to its stderr (the journal) once per (extension, view, key), the view
  being the view id, or `source:<id>` for a main-search source.
- `layout:"grid"` is accepted. A row may carry `image`: a local absolute path (no URL, no `file://`, no `..`); anything
  else is dropped from the row.
- A main-search row's action with `push` (already kept since v5) is run by the panel as a push of that view on top of
  the search (no `ext_action`).

