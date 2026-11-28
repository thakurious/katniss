# Phases 11–13: UX fixes, the extension API, and the redesign

Status: **implemented 2026-11-18/19 (see PROGRESS.md "Handoff"); the human's live checks and gallery sign-off remain.** Written after a live UX audit of the deployed build
(`fix-sd-listen-env-leak` at `ca074fc`). Read `CLAUDE.md`, then `PROGRESS.md`, then this file. The
rules in `CLAUDE.md` apply unchanged: one phase per branch, tests with each task, gates with pasted
output, ask before changing a decision in `DECISIONS.md`.

Katniss stays a **standalone, AI-free app** that anyone on Omarchy can install. Nothing in these
phases names Katniss (the separate agent layer in `~/Projects/katniss`, see its `docs/PLAN.md`) or
calls any LLM. Phase 12 adds *generic* extension points; Katniss is only their first user.

| Phase | Branch | What | Depends on |
|---|---|---|---|
| 11 | `phase-11-ux` | Audit fixes, panel split into views, empty-query Home, sensitive clipboard filter, resume robustness | — |
| 12 | `phase-12-extensions` | Protocol v4: extensions add commands, result sources, views, forms, streamed text; `embed_texts` | 11 (view split) |
| 13 | `phase-13-design` | Visual redesign: chosen direction, tokens, components, motion, theme matrix | 11; can overlap 12 |

Proposed decisions (P-D36…P-D42) are at the end. **P-D36 and P-D37 change approved behaviour and
need the human's yes before their tasks start.** The others are new scope and need approval at the
phase kickoff.

---

## 0. Audit findings this plan fixes

Found live on 2026-11-18 (screenshots taken with `grim` while driving the panel with `wtype`):

| # | Finding | Evidence | Fixed in |
|---|---|---|---|
| F1 | Super+D reopens a view that was opened **directly** (`omarchy-shell katniss-panel clipboard`), so muscle-memory typing goes to the wrong place | Opened Clipboard directly, closed, Super+D, typed `night` → searched clipboard. `open()` in `Panel.qml:469` restores any view within `popToRootSeconds` | 11.2 |
| F2 | Empty query shows nothing | Open question 6(b); `onQueryEdited` returns early on empty text (`Panel.qml:963`) | 11.3 |
| F3 | Placeholder advertises only file search | `Panel.qml:1872` | 11.5 |
| F4 | Panel background 75 % opaque; windows behind bleed through list and preview | `Theme.qml` `panelFill` alpha 0.75; visible in every screenshot | 11.7, 13 |
| F5 | ↵ acts on whatever is selected even while the launcher reply for the current text is in flight | `Panel.qml:1932` calls `openSelected()` directly; no pending guard | 11.4 |
| F6 | Short queries are flooded by weak file hits (`fire` → 8 documents, `test.html` first) | screenshot 02 | 11.5 |
| F7 | Footer says "Matching words…" while rows are already on screen | `statusText` `phase === "words"` branch | 11.6 |
| F8 | Clipboard history kept a Luhn-valid 16-digit card number copied from Slack | live `clip_query` | 11.8 |
| F9 | `Panel.qml` is 2 787 lines; ~20 functions branch on `root.view` string compares; every new view touches all of them | `grep -c 'root.view ===' Panel.qml` | 11.1 |
| F10 | Open from `PROGRESS.md`: watchdog kill after resume (OQ1), sampler p95 (OQ4), Island clicks untested (OQ5) | `PROGRESS.md` §Open questions | 11.9–11.11 |

Not audited yet (task 11.12 does it): Settings, Timer, Snippets/Create Snippet, Omarchy Menu, Pick
Theme, Process Monitor, Lock Keyboard, Onboarding, the Island, Quick Look in `katniss-panel-app`.

---

## Phase 11: UX fixes and the panel split (`phase-11-ux`)

### 11.1 Split `Panel.qml` into views (behaviour-preserving) — DONE in source 2026-11-18 (files are flat `Katniss/*View.qml`, see PROGRESS.md)

**Goal:** each view is one QML file implementing one interface; `Panel.qml` becomes the shell (layer
surface, field, footer, action panel, toast, routing). No user-visible change.

**Interface** (`ui/qml/Katniss/views/View.qml`, an `Item` every view extends):

| Member | Type | Today's equivalent |
|---|---|---|
| `viewId` | string | `root.view` values |
| `placeholder` | string | the ternary at `Panel.qml:1872` |
| `statusText` | string | `statusText` branches |
| `model` | ListModel | `listModel` switch at `Panel.qml:1169` |
| `previewComponent` | Component | right-pane switch |
| `footerKeys` | `[{keys,label}]` | footer keycaps |
| `enter(params, fromSearch)` | fn | `openClipboard/openSettings/openKeyLock/openDesk/openMenu` |
| `queryEdited(text)` | fn | branches of `onQueryEdited` |
| `rowFor(rowId)` | fn → row | `pickSelected` branches |
| `actionsFor(row)` / `runAction(id,row)` | fn | `actionsFor` / `runAction` |
| `primary(row, mods)` | fn | `openSelected` branches |
| `key(event)` → bool | fn | per-view key handling (Settings ←/→, procs Tab, etc.) |
| `back()` → bool | fn | `leaveMenu`, snippet-edit return paths |
| `refresh()` | fn | `refreshDesk`, `clipRefresh`, `settingsStore.refresh` |
| `leave()` | fn | `procUnsubscribe` and friends |

**Files:** `views/SearchView.qml`, `ClipboardView.qml`, `SettingsView.qml`, `KeyLockView.qml`,
`TimersView.qml`, `ProcsView.qml`, `SnippetsView.qml`, `SnippetEditView.qml`, `OmarchyView.qml`,
`ThemesView.qml`, `MenuView.qml`. A `ViewStack` keeps the stack of `{viewId, savedQuery,
selection, fromSearch}` entries, replacing `clipFromSearch`, `settingsFromSearch`,
`lockFromSearch`, `deskFromSearch`, `savedQuery` and `snippetBack`.

**Steps:**
1. Before touching code, record golden traces: run the existing `ui-trace` harness against
   `katniss-paneld --mock` and add one scripted trace per view (open, type, move, ↵, Ctrl+K, Esc, Back).
   Save under `tests/ui-traces/phase11/`.
2. Move one view at a time, starting with the smallest (`KeyLockView`), then Settings, Clipboard,
   the desk views, Menu, and Search last. After each move, rerun all traces.
3. `Panel.qml` keeps the global keys (Esc, Ctrl+K, Ctrl+,, Tab when the view doesn't take it) and
   delegates the rest to `currentView.key(event)`.
4. `debugState` IPC keeps its exact JSON shape (tests depend on it).

**Acceptance:** all traces are byte-identical before and after; `cargo test --workspace` and the
harness (currently 66/66) are green; `qmllint` is clean; `Panel.qml` is ≤ 900 lines; no file
under `views/` has a `root.view ===` comparison.

### 11.2 Super+D always lands on the main search (P-D36, needs approval)

**Rule:** pop to root keeps the view, query and selection **only for the entry point that opened
it**. Each entry point (`toggle`, `clipboard`, `settings`, `desk <view>`) keeps its own
`{closedAt, stack}`. Super+D (`toggle`/`open "{}"`) restores only a stack whose bottom is Search.
So:
- Super+D → Clipboard (from search) → close → Super+D within 90 s: back in Clipboard, with Esc
  returning to the search (as today).
- `katniss-panel clipboard` → close → Super+D: **main search, empty**.
- `katniss-panel clipboard` → close → `katniss-panel clipboard` within 90 s: Clipboard as left.

**Code:** `ViewStack` stores `entry` on each stack. `open(payload)` picks the remembered stack for
that entry, if fresh.

**Tests:** three traces covering the three cases above, plus "remembered Search with a kind tab"
(D19's Code-tab case from UI-DESIGN §3.4) still working.

### 11.3 Home: what an empty Super+D shows (P-D37, needs approval)

**Layout** (empty field, All tab):

```
┌──────────────────────────────────────────────────────────────┐
│ ⌕  Search apps, commands, files…                             │
├──────────────────────────────┬───────────────────────────────┤
│ PINNED                       │                               │
│  ▣ Ghostty                   │   (preview of the selection,  │
│  ▣ Clipboard History   ⌘     │    same as for a typed query) │
│ RUNNING                      │                               │
│  ◔ tea · 12:40 left          │                               │
│ RECENT                       │                               │
│  ▣ Chromium                  │                               │
│  ▣ Slack                     │                               │
│  ▣ Timer               ⌘     │                               │
│  … up to 8                   │                               │
└──────────────────────────────┴───────────────────────────────┘
```

- **Pinned:** apps and commands the user pinned (Ctrl+K → "Pin to Home" / "Unpin"; Ctrl+Shift+↑/↓
  reorders while a pinned row is selected). At most 9 rows. `Ctrl+1…9` would clash with kind tabs, so no
  number shortcuts.
- **Running:** active timers (↵ pauses/resumes, as in the Timer view) and the keyboard lock. Only
  shown when something is running.
- **Recent:** the top 8 by frecency from `apps_query {text:""}` (already returns frecency order,
  PROTOCOL §4 Launcher), apps and commands mixed, minus pinned ones.
- Files never show on Home (the index has no "recent files" notion worth showing; avoid noise).
- Default selection: first Pinned row, else first Recent row. ↵ on an empty field launches it,
  which makes "Super+D ↵" a "reopen my last app" chord.

**Daemon:** `state.sqlite` migration v6 adds `home_pins(item_id TEXT PRIMARY KEY, position
INTEGER, pinned_at INTEGER)` where `item_id` is `app:<desktop id>` or `cmd:<command id>`. New ops
(protocol v3 additive, as D34 allows): `home_get {}` → `{pins:[AppRow|CommandRow], recent:[…]}`,
`home_pin {item_id, pinned, position?}` → `{}`. A pinned app that has been uninstalled is dropped from
`home_get` but kept in the table (it comes back if reinstalled).

**UI:** `SearchView` with empty text calls `home_get` and renders three `GroupHeader` sections.
Settings gains "Home: show Recent (on)" and "Home: show Running (on)".

**Tests:** daemon unit tests for pin ordering and uninstall; mock fixture `home`; traces: empty
open shows sections; pin/unpin; ↵ on empty launches the first row.

### 11.4 ↵ never acts on stale results

**Rule:** if ↵ arrives while the **launcher** reply (apps and calc) for the current text hasn't
landed, wait for it, up to **150 ms** after the keystroke, then act on the settled default
selection. File search never blocks ↵ (keyword replies land in < 20 ms; hybrid may take longer and
must not hold the user).

**Code:** `Client.qml` exposes `launcherPendingFor(text)` (true when `appsGen`/`calcGen` replies
for the current `launcherQuery` are outstanding). `SearchView.primary()`: if pending and the user hasn't
navigated, set `deferredEnter = {mods, at}` and return; `settleSelection()` checks
`deferredEnter` after each reply and fires it; a 150 ms `Timer` fires it anyway.
If the user moved the selection before ↵, act immediately (they chose a row on screen).

**Tests:** mock option `--delay apps=120ms`; trace: type `chro`↵ within 10 ms → Chromium launches
(mock records `app_launch`), not the first file row. A second trace with `--delay apps=400ms`: after
150 ms it acts on what's there. Gate: UI-DESIGN §5 `fire⏎ < 150 ms` still holds.

### 11.5 Ranking and copy for short queries

- **Placeholder:** Search tab: "Search apps, commands, files…". Code tab: unchanged. Kind tabs:
  "Search screenshots…", etc.
- **Short query rule:** when the trimmed text is ≤ 4 characters and the launcher has ≥ 1 row that
  `ListMerge` calls strong (prefix match on the name or a learned term), files in the All tab are
  capped at **3 rows** under one "Files" header, followed by a row "Show all N files ⇥" (↵ or Tab
  switches to the best kind tab, or to an "All files" list mode). Files always sit below Applications and
  Commands for short queries.
- Longer queries: unchanged (D18 merge rules).
- **ListMerge.js:** add `capFiles(rows, n)` and the "show all" row type `more-files`; port the tests
  in `ui/tests/ListMerge.test.js` (or the existing JS test location), plus new cases: `fire`, `sl`,
  `chro`, `inv` (no app → files uncapped), `invoice from march`.
- **Daemon:** none.

### 11.6 Footer status that doesn't lie

- `Matching words…` only when **no rows** are on screen yet.
- While hybrid is pending with rows shown: a 6 px pulsing dot at the right end of the field (the
  same place as the indexing badge), with reduce-motion → static dot. No footer text.
- "N results · M weaker" appears once hybrid lands; before that, the footer is empty.

### 11.7 Legibility now (full redesign in Phase 13)

- `Theme.panelFill` alpha 0.75 → **0.94**, with the Hyprland blur already applied (UI-DESIGN §3.2).
- Preview pane background: solid `Color.background` lightened by 4 % (no transparency).
- Setting "Panel background: Solid · Frosted · Clear" (0.98 / 0.94 / 0.80), default Frosted.

### 11.8 Sensitive clipboard filter (P-D38)

**Detector** `crates/katniss-paneld/src/clip/sensitive.rs`, pure functions with a test corpus
`crates/katniss-paneld/tests/fixtures/sensitive/*.txt`:

| Class | Rule | Action |
|---|---|---|
| `card` | 13–19 digits (spaces/dashes allowed), Luhn-valid, IIN prefix in {2,3,4,5,6} | **skip** (never stored) |
| `secret` | `ghp_`/`gho_`/`github_pat_`, `sk-ant-`, `sk-live_`/`sk_live_`, `AKIA[0-9A-Z]{16}`, `xox[abprs]-`, `-----BEGIN [A-Z ]*PRIVATE KEY-----`, JWT `eyJ…\.eyJ…\.…`, `glpat-`, `AIza[0-9A-Za-z_-]{35}`, generic `(api|secret|token|passw(or)?d)[_-]?(key)?\s*[:=]\s*\S{12,}` with Shannon entropy ≥ 3.5 | **skip** |
| `otp` | whole text is 4–8 digits, or "code is 123456"-style text ≤ 80 chars | store with **expires_at = now + 120 s**; row shows "One-time code · expires in 1:52" |
| `password_hint` | existing `x-kde-passwordManagerHint` handling (L0.5) | unchanged |

- Applied in `clip/ingest.rs` before dedup. Skips are counted (`clip_stats.sensitive_skipped`) but
  never logged with content.
- Expiry: the existing GC (`clip/store.rs`) deletes rows past `expires_at` (migration adds the column).
- Settings: "Protect sensitive copies" (on). Off = old behaviour.
- **One-time cleanup:** on first start after the upgrade, scan existing history; if any rows match
  `card`/`secret`, post an Island activity "Found 3 sensitive items in clipboard history" with
  buttons **Remove** / **Keep**. Remove deletes them and their blobs.
- Also exported for other programs: `katniss-panel sensitive-check` reads stdin and prints
  `{"class":"card"|"secret"|"otp"|null}`. (Katniss uses the same rules from its own copy; keep the
  fixture corpus identical. See Katniss `docs/PLAN.md` §A1.6.)

**Tests:** corpus of ≥ 60 positives and ≥ 200 negatives (UUIDs, SHAs, phone numbers, catalog numbers, order
ids like `MB2C/2627/005762`, timestamps, prices). Gate: 100 % of positives, 0 false positives on the
negative corpus.

### 11.9 Resume robustness (OQ1)

1. Reproduce: `systemctl suspend` with `katniss-paneld` busy (an indexing pass running) and idle; 10 cycles
   each; after each, `coredumpctl list katniss-paneld --since -5min` must be empty and `katniss-panel doctor`
   green.
2. Review `logind.rs`/`power.rs`: the watchdog ping thread must not share a lock with work that can block
   past `WatchdogSec/2` (15 s). After `PrepareForSleep(false)`, send `WATCHDOG=1` immediately and
   re-arm timers from `CLOCK_BOOTTIME`, not `CLOCK_MONOTONIC` (which doesn't advance during sleep,
   so timers computed across sleep misbehave).
3. Timers (D32) already use wall-clock ends; add a test that suspends a mock clock across a timer end and
   checks the alert fires once on resume.

### 11.10 Sampler budget (OQ4)

Ask the human at kickoff with the existing three options; recommendation **(a)**: keep 1 s and
record the p95 as accepted, because the intent ("doesn't burden the machine") holds at ~1 % of one
E-core. If they pick (b), change `interval_ms` default to 1500 and update BENCHMARKS.md.

### 11.11 Live checks that need clicks (OQ5)

Install `ydotool` (ask first, it needs a root daemon; alternatively `wlrctl`, which works through
wlr-virtual-pointer without root). Script `scripts/live-island-clicks.sh`: post an activity with
buttons, find its geometry via `omarchy-shell katniss-panel debugIsland` (add this IPC: returns the
Island's on-screen rects), move and click, and assert the `island_action` arrives. Run Unlock, Pause,
+1 min.

### 11.12 Finish the audit

For each view not yet audited, run this checklist live and file findings into `PROGRESS.md`; fix the
ones that are bugs in this phase, and add design notes to Phase 13:

- First open, empty state copy, loading state, error state (daemon down: stop `katniss-paneld` and open).
- Keyboard: every key in UI-DESIGN §3.4 does what the footer says; Esc ladder; Backspace on empty;
  Ctrl+K lists everything the footer shows plus more; Tab focus never gets lost (field always
  regains focus after an action).
- Mouse: hover selects? click runs? scroll wheel in list and preview; a click outside closes.
- Long content: 200-char titles, RTL text, emoji, CJK (fcitx5 preedit), huge clipboard text.
- Scale 1.25 crispness; 1080p external monitor at 1.0; monitor hot-plug while open.
- Theme switch while open (Omarchy theme change) re-colours live.
- Concurrency: two quick Super+D presses; Super+D while the Island is expanded; panel open during
  `omarchy restart shell`.
- Specific: Settings ←/→ on choice rows with a non-empty field (should move the cursor, not change the
  value); Timer `at 15:30` when it's 15:31 (tomorrow? say so); Snippets with `{argument}` and Esc
  mid-form (draft kept?); Menu deep nesting + Esc ladder; Process Monitor Ctrl+G toggle keeps the
  selection's app; Lock Keyboard with an external keyboard plugged in mid-lock; Onboarding with no
  network (model download fails → retry copy).

### Phase 11 acceptance

- 11.1–11.8 traces and tests green; harness count goes up, nothing skipped.
- Live (human-run checklist in PROGRESS): F1–F8 no longer reproduce; Super+D↵ relaunches the last
  app; `chro`↵ typed in one burst launches Chromium.
- 10 suspend cycles with no watchdog kill (11.9).
- `PROGRESS.md` updated with the 11.12 findings.

---

## Phase 12: Extensions (`phase-12-extensions`, protocol v4)

**Goal:** another local program can add things to Katniss without Katniss knowing what it is: commands
in the main list, a prefix-routed result source, full views (list + preview), simple forms,
streamed text answers, and Island activities (already possible). Also `embed_texts` so extensions can
reuse the on-device embedder instead of loading a second model.

### 12.1 Model

- An **extension** is any process running as the same uid that connects to `katniss-paneld.sock`, sends
  `hello` with `client:"extension"`, then `ext_register`. It stays connected; when the connection
  closes, everything it registered disappears from the UI (no stale rows).
- Optional **managed** extensions: `~/.config/katniss-panel/extensions/<id>.toml` with
  `exec = ["katniss", "panel-ext"]`, `autostart = true`. `katniss-paneld` starts them (no socket
  activation leak: reuse the D-`fix-sd-listen-env-leak` spawn path), restarts with backoff (1 s, 5 s,
  30 s, then gives up and shows the extension as failed in Settings).
- Enabled/disabled per extension in Settings → Extensions (persisted in `config.toml`
  `[extensions.<id>] enabled = true`). A disabled extension's `ext_register` is answered
  `ok:false, code:"not_allowed"`.

### 12.2 Protocol v4 ops (extension → daemon)

| Op | Params | Result / notes |
|---|---|---|
| `ext_register` | `{id, name, version, icon?, commands:[Command], sources:[Source], views:[ViewDecl]}` | `{}`. `id` matches `[a-z0-9][a-z0-9.-]{2,63}`. Re-register replaces. |
| `ext_update` | `{commands?, sources?, views?}` | partial replace |
| `ext_rows` | `{request_id, rows:[ExtRow], done:bool}` | answer to a daemon `ext_query`; may be sent several times (streaming), last one `done:true` |
| `ext_view_rows` | `{view_session, rows, status?, done}` | rows for an open view; can be pushed anytime (live views) |
| `ext_preview` | `{request_id, preview:Preview}` | answer to `ext_preview_request` |
| `ext_text` | `{stream_id, delta?, replace?, done?, error?}` | streamed text for a `text` preview (answers) |
| `ext_toast` | `{text, ttl_ms?}` | toast in the panel if open |
| `embed_texts` | `{texts:[≤64 strings ≤ 8 KiB], purpose:"document"\|"query"}` | `{vectors:[base64 fp16 LE], dim, model:"embeddinggemma-2"}`; `not_ready` if the worker is down (caller retries). Purpose selects EmbeddingGemma's task prefix (same prefixes Katniss uses, PORT-MAP fidelity). Budget: 64 texts ≤ 400 ms on Vulkan |

Daemon → extension events (on the extension's connection):

| Event | Payload | When |
|---|---|---|
| `ext_query` | `{request_id, source_id, text, deadline_ms}` | user typed in the main field and the source matches (prefix or `global`) |
| `ext_cancel` | `{request_id}` | superseded by a newer keystroke |
| `ext_view_open` | `{view_session, view_id, params}` | user opened a view |
| `ext_view_query` | `{view_session, text, filter?}` | typing inside the view |
| `ext_view_close` | `{view_session}` | left the view |
| `ext_preview_request` | `{request_id, view_session?, row_id}` | selection changed (debounced 60 ms) |
| `ext_action` | `{row_id, action_id, view_session?, form?:{field:value}}` | ↵, Ctrl+K action, or form submit |

UI → daemon ops (panel): `ext_list` (for Settings and the main list's command rows),
`ext_query_main {text, gen}` (fan-out handled by the daemon), `ext_view_open/query/close`,
`ext_select {row_id}`, `ext_run {row_id, action_id, form?}`. The daemon routes, enforces deadlines
and drops late answers (gen rule as for search).

### 12.3 Shapes

```jsonc
// Command: appears in the main list like built-in commands; ranked by the same matcher + frecency
{"id":"todos","name":"Todos","subtitle":"Open action items","keywords":["tasks","action items"],
 "icon":"checklist","opens_view":"todos"}            // or "action":"some-id" to just run something
// Source: a result provider for the main field
{"id":"ask","prefix":"?","name":"Ask","placeholder":"Ask your work history…",
 "global":false, "deadline_ms":150, "max_rows":5}
// global:true sources get every query ≥ 3 chars with deadline_ms ≤ 150 and show ≤ max_rows under
// their own header, below Applications/Commands and above Files. Default false.
// ViewDecl
{"id":"todos","title":"Todos","placeholder":"Filter todos","chips":[{"id":"open","label":"Open"},
 {"id":"waiting","label":"Waiting on"},{"id":"done","label":"Done"}],"layout":"list-preview",
 "empty":{"title":"Nothing to do","subtitle":"Action items from meetings land here"}}
// ExtRow
{"id":"t:812","title":"Send revised Metrix mapping to Ronan","subtitle":"from Weekly sync · due Fri",
 "icon":"checkbox-blank"|"file://…png"|"app:slack","accessory":{"text":"Fri","tone":"warn"|"muted"|"ok"},
 "group":"Today","actions":[{"id":"done","label":"Mark done","keys":"enter"},
 {"id":"open-source","label":"Open meeting note","keys":"ctrl+enter"},
 {"id":"snooze","label":"Snooze to tomorrow"}]}
// Preview
{"type":"markdown","markdown":"## …","footer":"Weekly sync · 14 Nov · 00:12:41"}
{"type":"text","stream_id":"s-91","initial":"Thinking…"}   // filled by ext_text
{"type":"form","fields":[{"id":"text","label":"Todo","kind":"text","value":""},
 {"id":"due","label":"Due","kind":"date"},{"id":"project","label":"Project","kind":"choice",
 "options":[…]}],"submit":{"id":"save","label":"Save","keys":"ctrl+enter"}}
{"type":"image","file":"/abs/path.png"}
```

Rules: rows ≤ 200 per answer; markdown ≤ 64 KiB; actions ≤ 12; `keys` from a closed set (`enter`,
`ctrl+enter`, `shift+enter`, `ctrl+delete`, `ctrl+e`, `ctrl+n`, `ctrl+d`, `space`); conflicts with built-ins
are refused at register time.

### 12.4 UI

- `views/ExtensionView.qml`: generic list + preview implementing the 11.1 interface; chips map to
  `FilterBar`; groups map to `GroupHeader`; `accessory.tone` maps to theme tokens.
- `MarkdownPreview.qml`: `Text { textFormat: Text.MarkdownText }` inside a `Flickable`, theme-aware
  link colour, links open with `xdg-open`; code blocks in the mono font. Selectable text (Ctrl+C copies the
  selection).
- `StreamPreview.qml`: appends `ext_text` deltas, auto-scrolls unless the user scrolled up, shows a
  blinking caret until `done`, and an error line with "Retry" (`ext_run` with `action_id:"retry"`).
- `FormPreview.qml`: text, multiline, date (typed `fri`, `tomorrow`, `2026-11-21` parsed in JS, with
  the resolved date shown under the field), choice; Tab moves between fields; Ctrl+↵ submits;
  Esc returns focus to the list without discarding the draft.
- Prefix sources: typing the prefix as the first character switches the field's left icon to the
  source's icon and the placeholder to the source's; Backspace on just the prefix leaves the mode.
  ↵ in prefix mode on a `text` preview row sends `ext_run(row, "enter")`.
- Settings → Extensions: one row per known extension: name, version, state (Connected / Not running /
  Failed (reason) / Disabled), toggle, "Restart" for managed ones.
- `doctor` gains an "Extensions" section.

### 12.5 Tests and docs

- `crates/katniss-paneld/tests/extensions.rs`: register, query fan-out with deadline, late answers dropped, cancel on
  supersede, disconnect cleans up, disabled refused, managed restart backoff, `embed_texts` vector
  equals the worker's embedding for the same text (cosine ≥ 0.999).
- `tests/ext-demo/` a tiny Rust extension (counter view, echo source, form, streamed text) used by
  ui-trace.
- `EXTENSIONS.md`: the public contract with a 60-line example extension in Python (stdlib only:
  `socket`, `json`) for third parties. PROTOCOL.md §4 gets the v4 table; D-entry P-D39.

### Phase 12 acceptance

Demo extension: its command appears in the main list, `!` prefix source streams rows, its view opens with
chips, a form saves, a streamed answer renders with a caret then completes; killing the demo removes
everything within 1 s; Settings shows it as Not running; the managed restart works; budgets: main-list
keystroke p95 still within UI-DESIGN §5 with one `global` source that answers in 100 ms.

---

## Phase 13: Redesign (`phase-13-design`)

**Goal:** Katniss looks like a first-class Omarchy app: calm, legible, dense without clutter,
theme-true, with crisp motion. Behaviour unchanged.

### 13.1 Directions first (human picks)

Produce **three** directions as static HTML mockups (one page each, same content: Home, a typed
query with apps + files + preview, Clipboard grid, Settings, the Island compact/expanded), rendered in
two Omarchy themes (one dark, one light). Publish as one artifact for the human to compare. Stop
until the human picks one (record as P-D40).

Suggested directions:
1. **Quiet** — near-solid surface, one hairline, generous 12 px radius, accent used only for selection
   and focus; typography does the work.
2. **Glass** — frosted panel at 0.88 with stronger blur, inner 1 px highlight, soft shadow, rounded
   selection pill.
3. **Terminal** — mono headings, square corners matching Omarchy's default, accent rule on the left of
   the selected row, dense 36 px rows (fits the `omarchy` aesthetic in this machine's other apps).

### 13.2 Design system work (after the pick)

- **Tokens** (`Theme.qml`): spacing scale 4/8/12/16/24; radii; elevation (shadow color/blur per theme
  brightness); type scale (query 20, row title 14, caption 12, group 11 caps +0.06em tracking);
  state layers (hover 6 %, selected 14 %, pressed 20 % of accent); semantic tones ok/warn/danger/muted from
  the Omarchy palette (`colors.toml` → `color2`, `color3`, `color1`, `foreground@60%`).
- **Light themes:** compute contrast; never put `foreground@62 %` captions on a light frosted surface
  below 4.5:1 (WCAG AA) — derive caption alpha per theme until AA holds.
- **Components:** `ListRow` (icon 20/28 px, title, subtitle, accessory chip, keycap hint on selection
  only), `GroupHeader`, `Chip`, `Keycap`, `PreviewCard` (title row + body + metadata footer),
  `EmptyState` (icon, one line, one hint with a keycap), `Toast`, Island pill.
- **File rows:** 28 px thumbnails for images/screenshots/PDF first page (the `thumbnail` op exists, size 64);
  kind icon otherwise.
- **Footer:** one row of at most 4 keycap hints; the rest live in Ctrl+K.
- **Motion** (UI-DESIGN §4 values reviewed): open = 120 ms scale 0.98→1 + fade; selection highlight
  slides between rows (80 ms, ease-out); preview cross-fades 90 ms; reduce motion → no transforms.
- **Island:** align with the chosen direction; keep D29 behaviour.

### 13.3 Visual QA

- Extend `ui/gallery/shell.qml` to render every view with fixture data offscreen at scale 1.0 and 1.25 in a
  list of themes, writing PNGs to `target/gallery/<theme>/<view>.png` (no change to the user's live theme:
  the gallery reads theme files by path).
- Script `scripts/gallery-diff.sh` compares to approved baselines (`tests/gallery-baseline/`) with a
  per-pixel tolerance; CI uploads the diff images.
- Human sign-off on the gallery before merge.

### Phase 13 acceptance

The gallery matches the approved direction in ≥ 4 themes including one light theme; AA contrast check
passes for all text tokens in every bundled Omarchy theme (script computes ratios from `colors.toml`);
UI-DESIGN §5 budgets unchanged; live check by the human.

---

## Proposed decisions

- **P-D36 Pop to root per entry point** (11.2). Changes D19's amendment. Recommended: yes.
- **P-D37 Home on empty query** (11.3): Pinned, Running, Recent; no files. Resolves open question 6(b).
- **P-D38 Sensitive clipboard filter** (11.8): skip cards and secrets, expire one-time codes after 120 s,
  on by default.
- **P-D39 Protocol v4 extensions** (Phase 12): local same-uid extensions, managed or self-started;
  `embed_texts` exposes vectors to extensions only (an exception to PROTOCOL §4's "vectors never cross
  this socket", which was about UI latency; the reasoning still holds for UIs).
- **P-D42 Extension UI (Phase 14, human 2026-11-23)**: the human asked for a professional, keyboard-first look for what extensions draw
  (design canvas: Raycast-inspired, a private Claude Design canvas). Katniss gains generic, additive pieces (protocol v4
  fields, capability `ext-ui-2`): several chips per row, group counts and tones, chip counts and a starting chip, a properties block and title in
  markdown previews, toasts with an Undo button (Ctrl+Z), Ctrl+1…9 actions, ↵ saving forms, a date picker, a searchable choice, the `circle` and
  `checkcircle` row icons. Katniss stays free of Katniss code; `tests/ext-demo/katniss_like.py` is the stand-in used for screenshots and traces.
- **P-D40 Visual direction** (13.1): the human's pick.
- **P-D41 Panel background setting** (11.7): Solid / Frosted / Clear, default Frosted 0.94.
