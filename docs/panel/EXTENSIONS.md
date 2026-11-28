# Writing a Katniss extension (protocol v4, with the v5 additions)

An extension is any program, running as you, that connects to Katniss's socket and says what it
adds. Katniss does not know what the rows mean: it draws them, sends the user's typing and keys back,
and removes everything the moment the connection closes. No SDK is needed; the wire is
newline-delimited JSON (see `PROTOCOL.md` §1–2 for the envelope).

Katniss itself stays free of AI and of any particular extension. `embed_texts` (below) lets an
extension reuse the embedder Katniss already loads, so none has to load a second model.

## Connecting

1. Connect to `$KATNISS_PANEL_SOCKET`, else `$XDG_RUNTIME_DIR/katniss-panel/katniss-paneld.sock`.
2. `{"id":1,"op":"hello","protocol":4,"client":"extension","pid":<pid>}`.
3. `{"id":2,"op":"ext_register", ...}` (below). Registering again replaces what you registered.
   `ext_update` replaces only the parts you send.
4. Stay connected and answer the daemon's events. If you disconnect, your commands, sources and
   views vanish at once; reconnect and register again.

Every request has a positive integer `id` that you choose; replies echo it. Events from the daemon
have no `id` and an `event` name. **Name your own request fields carefully**: `id` is the envelope's, so
the extension's id is called `ext`.

`ext_register` fields: `ext` (`[a-z0-9][a-z0-9.-]{2,63}`), `name`, `version`, `icon`, `commands`,
`sources`, `views`. A switched-off extension (Extensions → ↵, or `[extensions.<id>] enabled = false` in
`config.toml`) is answered `not_allowed`.

## What you can add

**Command**: a row in the main list, matched like the built-in commands (name and keywords, ranked by
what the user runs).

```json
{"id":"todos","name":"Todos","subtitle":"Action items from meetings","keywords":["tasks"],
 "icon":"text","opens_view":"todos"}
```
`opens_view` opens one of your views; without it, ↵ sends you an `ext_action` with
`row_id:"cmd:<id>"` and `action_id` = the command's `action` (or its id).

**Source**: answers the main field. With a `prefix` (1–3 characters, no spaces; one owner each) the
field becomes yours when the text starts with it: the crumb shows your source's name, the placeholder
is yours, and only your rows are shown. With `"global": true` you get every text of at least 3
characters and your rows appear under your header between Applications and Files.

```json
{"id":"echo","name":"Echo","prefix":"!","placeholder":"Say something","deadline_ms":150}
```
`deadline_ms` (default 150, at most 1000): answers after it are dropped.

**View**: a full screen, list plus preview.

```json
{"id":"todos","title":"Todos","placeholder":"Filter todos","layout":"list-preview",
 "chips":[{"id":"open","label":"Open"},{"id":"done","label":"Done"}],
 "empty":{"title":"Nothing to do","subtitle":"Action items land here"}}
```

## Events from the daemon

| Event | Payload | Answer |
|---|---|---|
| `ext_query` | `request_id, source_id, text, deadline_ms` | one or more `ext_rows` with that `request_id`; the last has `"done":true`. Later answers add rows. |
| `ext_cancel` | `request_id` | a newer keystroke replaced it; stop work |
| `ext_view_open` | `view_session, view_id, params` | push `ext_view_rows` |
| `ext_view_query` | `view_session, text, filter` | push `ext_view_rows` (replaces the list) |
| `ext_view_close` | `view_session` | forget the session |
| `ext_preview_request` | `request_id, row_id, view_session?` | `ext_preview` (debounced 60 ms) |
| `ext_action` | `row_id, action_id, view_session?, form?` | do it; push new rows if the list changed |

## Ops you send

| Op | Fields |
|---|---|
| `ext_rows` | `request_id, rows, done` |
| `ext_view_rows` | `view_session, rows, status?` (replaces the list; `status` is the footer text) |
| `ext_preview` | `request_id, preview` |
| `ext_text` | `stream_id, delta?` or `replace?`, `done?`, `error?` |
| `ext_toast` | `text, ttl_ms?` |
| `embed_texts` | `texts` (1–64, each ≤ 8 KiB), `purpose` `"document"` or `"query"` |

### Rows

```json
{"id":"t812","title":"Send revised mapping to Ronan","subtitle":"from Weekly sync · due Fri",
 "icon":"text","accessory":{"text":"Fri","tone":"warn"},"group":"Today",
 "actions":[{"id":"done","label":"Mark done","keys":"enter"},
            {"id":"open-source","label":"Open meeting note","keys":"ctrl+enter"},
            {"id":"snooze","label":"Snooze to tomorrow"}]}
```
`id` and `title` are required. `icon` is one of Katniss's glyphs (`doc text folder image link timer
snippet terminal lock app code video audio pdf files clipboard pin settings keyboard process palette
power`); anything else draws as a document. `group` puts a header before the first row of each
consecutive group. `tone` is `ok`, `warn` or `muted`. Up to 200 rows per answer, 12 actions per row.
`keys` is one of the keys in §ext-ui-4 → Keys (`enter`, `ctrl+enter`, `shift+enter`, `ctrl+1` … `ctrl+9`, the View keys
pool, `ctrl+e`, `ctrl+c`, `ctrl+shift+c`, `ctrl+delete`, `ctrl+z`); on a row anything else is dropped from the action
(the action stays). ↵ runs the action named `enter`, else the first; Ctrl+K lists them all.

### Previews

```json
{"type":"markdown","markdown":"## Title\n\nText","footer":"Weekly sync · 14 Nov"}     // ≤ 64 KiB
{"type":"text","stream_id":"s-91","initial":"Thinking…"}                             // fed by ext_text
{"type":"form","fields":[{"id":"text","label":"Todo","kind":"text","required":true},
   {"id":"due","label":"Due","kind":"date"},{"id":"note","label":"Note","kind":"multiline"},
   {"id":"project","label":"Project","kind":"choice","value":"a",
    "options":[{"id":"a","label":"Katniss"},{"id":"b","label":"Katniss"}]}],
 "submit":{"id":"save","label":"Save"}}
{"type":"image","file":"/abs/path.png"}
```
A `text` preview is a streamed answer: append `ext_text` deltas (or `replace` the whole text); `done`
removes the caret; `error` shows the message with a Retry link that sends you
`ext_action {action_id:"retry"}`. A form's date field takes `fri`, `tomorrow`, `+3d` or `2026-11-21`
and you receive it as `YYYY-MM-DD`; Ctrl+↵ submits and you get `ext_action` with
`action_id` = the submit's id and `form` = `{field: value}`.

#### Blocks (Phase 17.D, P-D45)

You keep sending Markdown; the daemon adds the parsed form for the panel. Every `ext_preview` of `type:"markdown"`
reaches panels with `preview.blocks` beside the untouched `markdown`, and every `ext_text` reaches them with `blocks`
of the whole stream so far (the text preview's `initial`, then your deltas, a `replace` starting it again; at most
64 KiB is kept, and the stream is forgotten after `done`, `error`, or when you disconnect). The field is additive: an
older panel ignores it and draws `markdown` / the deltas as before. Don't send `blocks` yourself; katniss-paneld writes them.

Parsing is CommonMark with GFM tables, task lists and strikethrough. Before parsing, YAML front matter and HTML comments
(Katniss region markers included) are dropped and `[[path|label]]` / `[[path]]` become links to `obsidian-wiki:path`
(labelled with the last path segment without `.md` when there is no label); fenced code and code spans are left alone.
Superscript digit runs (`¹`, `⁶ ¹¹` = 6 and 11, `⁶¹¹` = 611) and `[3]` (digits only; `[3](x)` stays a link) become
citations.

```json
{"type":"heading","level":2,"html":"Summary"}
{"type":"paragraph","html":"<b>25 Aug</b> Paygate was added<cite>1</cite>."}
{"type":"list","ordered":false,"start":1,"items":[{"html":"Ship","checked":false,"blocks":[]}]}
{"type":"code","lang":"rust","text":"raw, unescaped"}
{"type":"quote","blocks":[…]}
{"type":"table","align":["left","none"],"header":["A","B"],"rows":[["1","2"]]}
{"type":"divider"}
```
An item's `html` is its first paragraph; anything after it (a nested list, more paragraphs) is its `blocks`. `checked`
is `null` outside task lists. `html` is escaped text (`& < > "`) plus only `<b> <i> <s> <code> <a href> <cite>N</cite>
<br>`; a soft line break is a space, an image is its alt text, and any other HTML (inline or a block) is shown as
escaped text.

### Embeddings

`embed_texts` returns `{"vectors":[base64 …],"dim":768,"model":"embeddinggemma-2"}`: little-endian
fp16, one per text, using Katniss's own task prefixes (`document` or `query`). It answers `not_ready`
while the worker is down: retry after a second. The worker starts on demand and unloads when idle
like for any other use, so keep batches to 64 texts.

## Phase 14 additions (capability `ext-ui-2` in `hello`)

All optional; an older Katniss ignores them. They exist so an extension can look like the rest of the panel.

- **Several chips on a row**: `"accessories": [{"text":"Fri 20 Nov","tone":"warn"},{"text":"AD-2299","tone":"blue"}]`
  (up to 4; `tone` is `ok`, `warn`, `muted`, `accent` or `blue`; a chip without text is dropped). A lone
  `accessory` still draws as plain text on the right.
- **Row icons** `circle` (a ring: an open todo) and `checkcircle` (a filled disc with a tick), plus `sparkles`,
  `inbox`, `calendar`, `user`. The ring and disc are drawn without the glyph tile.
- **Clearing the field**: `ext_view_rows {"clear_query": true}` empties the view's field (used after an add row is taken, so
  the next todo can be typed at once).
- **Group headers** show how many rows the group holds. A row may set `"group_tone": "warn"` to colour its header.
- **Chip counts and a starting chip**: a view declares `"default_chip": "open"` (the toolbar shows it selected) and
  `ext_view_rows` may carry `"counts": {"open": 7, "done": 12}` drawn on the chips.
- **A properties block above a markdown preview**:
  `{"type":"markdown","title":"Review PR 1479","properties":[{"label":"Due","value":"Today","tone":"accent","note":"Mon 23 Nov"},{"label":"Project","value":"ledger"}],"markdown":"…"}`
  (up to 12 properties; a value with a `tone` is a capsule). The `title` is drawn large; the markdown follows a hairline.
- **Toast with a button**: `ext_toast {"text":"Marked done","action":{"id":"undo","label":"Undo","keys":"ctrl+z"}}`.
  The button (and Ctrl+Z while the toast is up) sends you `ext_action` with `row_id:"toast"` and that `action_id`.
  `ctrl+z` is the only key a toast may claim. The toast stays up 6 s instead of 1.4 s.
- **Forms**: ↵ saves from any single-line field (Ctrl+↵ from a multiline one, where ↵ is a new line). A `date` field
  opens a calendar on ↓ (arrows, PgUp/PgDn, ↵ picks; `t` today, `m` tomorrow, `w` next week, `x` none) and also takes
  `fri`, `tomorrow`, `+3d`, `+2w`, `next week`, `eow`, `12 dec`, `2026-11-21`. A `choice` with more than eight options is
  searchable (type, ↑↓, ↵) instead of a row of pills. When a form is showing, ↵ in the list steps into it.
- **A `tags` field** (Phase 15): a list of names picked from a saved list or typed new. `{"id":"who","kind":"tags","value":["Mara"],"options":["Sasha","Mara"]}`
  (`options` are strings or `{id,label}`, most used first). Chosen names are capsules; typing searches `options` (prefix, then
  word start, then inside), ↑↓ choose, ↵ takes one, a name that isn't in `options` is offered as "Add “…”", `,` adds what was
  typed, ⌫ on an empty box takes the last name off, ↵ on an empty box saves. The form's `values[id]` is an array of strings.
- **Keys** `ctrl+1` … `ctrl+9` for numbered actions (snooze choices, the sources of an answer).

## Phase 17 additions (design system, all additive; older panels ignore them)

Spec: the Katniss design system (DECISIONS P-D45). Rows, previews and forms keep their v4 shapes; these fields are new.

**Rows.** `glyph: {kind, tone?, value?}` draws a 14 px status shape instead of the icon: `ring` (to do), `half` (in progress),
`dashed` (suggested), `tick` (done), `spinner` (working), `progress` (`value` 0–1), `dot`. `tone` is `warning`, `info`,
`success`, `danger` or `accent` (a `ring` with `warning` is overdue). `keywords: [string]` are matched by the filter but never
shown (put a ticket key there instead of in the title). Rows are one 36 px line: `title`, then `subtitle` inline (it hides when
the row is narrow), then at most two `accessories` in a list-detail view (three in a list): send the most important first. Tones
gain `danger`; `ok`, `warn`, `blue`, `muted` keep working. `icon` may also be any Lucide name (`ui/qml/Katniss/icons/lucide`).

**Previews.** A markdown preview may carry `subtitle` (one line under the title) and `tags: [{text, tone}]` (identity: a key,
a type, a project); don't repeat what a property row says. Markdown is drawn by Katniss's own renderer from `blocks` (above):
headings, paragraphs, nested and task lists, code, quotes, tables, links, `[n]` or superscript citations, Obsidian wiki links.

**Forms.** `title` and `description` are drawn above the fields. Fields may set `help`, `placeholder`, `optional` and `error`
(shown under the field). Kinds gain `number`, `duration` (the parsed value shows under the field) and `toggle`; a `choice` with
five options or fewer is a segmented control with the current value selected, more is a dropdown (searchable above eight).
The form draws no button: the action bar's primary shows the submit label and ↵ / Ctrl+↵ / Ctrl+S submit.

**Actions and views.** `style: "destructive"` lists an action last, in red; `confirm: {title, message, confirm_label}` asks
with a sheet first; `opens: "form"` shows the form's skeleton at once. A view's `empty.by_chip: {chip: {title, subtitle}}`
gives each chip its own empty text. `ext_toast.style` is `progress`, `success`, `failure` or `neutral`. Keys gain `ctrl+t`,
`ctrl+l`, `ctrl+r`, `ctrl+s`, `ctrl+g`, `ctrl+shift+n`, `ctrl+shift+c`, `ctrl+shift+p` (`ctrl+n` and `space` no longer run actions).

## Protocol v5 (Phase 17.G, capability `ext-ui-3` in `hello`; all additive)

A v4 extension keeps working unchanged. Say `hello` with `protocol: 4` as before; check `capabilities` for `ext-ui-3`
before relying on anything below. Katniss stays generic: nothing here knows what an "answer" or a "meeting" is.

**View layouts.** A view's `layout` is `"list-detail"` (the default; v4's `"list-preview"` means the same), `"list"` (the
list at full width, no pane, no previews asked) or `"detail"` (one full-width reading surface, no list). Any other value
fails `ext_register` / `ext_update` with `bad_request`. `icon` is a Lucide name for the breadcrumb (else the opening
command's icon). `scopes` / `default_scope` are accepted as aliases of `chips` / `default_chip`; `empty.by_chip` (or
`by_scope`) gives each one its empty text.

**Pushing a view.** `ext_push {view_session, view_id, params?}` pushes your view `view_id` on top of the view whose
session that is; Katniss then sends `ext_view_open` for it as usual (with `params`). Esc or ⌫ on an empty field pops back:
the view below comes back as it was (rows, query, chip, detail) on the exact row it was on, without asking you again, and
the pushed session gets `ext_view_close`. Without `view_session` (a toast's button, say) every open panel pushes it onto
whatever it shows (an extension view takes it into its trail; any other view opens it with Esc back). `view_id` must be
one of your views (`not_found` otherwise). A row action may carry `push: {view_id, params}` instead: running it pushes
that view with no round trip (no `ext_action` is sent). Closing the panel ends every pushed session.

**Detail views.** A `detail` view answers `ext_view_open` and `ext_view_query` with
`ext_view_detail {view_session, preview, actions?, status?, clear_query?}`. `preview` is any preview kind (markdown with or
without `blocks`, a `text` stream, a `form`, an image). `actions` are like a row's (`[{id, label, keys, icon, style,
confirm, push}]`): ↵ runs the one keyed `enter` (else the first), Ctrl+1–9 and the view key pool run theirs, Ctrl+K lists
them (plus "Open source n" for the sources no action claims); `ext_action` arrives with `row_id: ""`. The field stays
live: typing sends `ext_view_query` (a follow-up box, a transcript filter), and ↵ with text runs the `enter` action with
`query` set to the text in `ext_action`. `status` is the action bar's text (a finished answer without one shows
"Answered in 4.2 s · 3 sources · model"). `clear_query: true` empties the field after this detail arrives (a follow-up
was taken). The card spans the panel (6 px margins), its content column is at most 680 px with 20 × 28 padding; ↑↓ and
PgUp/PgDn from the field scroll it. When a transcript segment has `hit: true` the card scrolls to the first hit.

**Streams (Ask).** `ext_text` may carry these parts besides `delta` / `replace` (katniss-paneld relays them, cleaned):
- `status`: a thinking line ("Searching your history…", "Reading 12 notes") drawn with a spinner and a shimmer until the
  first text arrives, then collapsed to a caption with a check; send a last `status` with `finish` ("Read 12 notes") and
  the caption reads "Read 12 notes in 2.1 s".
- `sources: [{n, title, meta?, kind?, target?}]` (title required, `n` defaults to the position): the Sources block under
  the answer, 32 px rows (citation chip, title, meta). Ctrl+n, a click, a `[n]` chip in the text, or ↵ on the row in the
  reading zone sends `ext_action {action_id: "source:N"}`.
- `suggestions: [string]` (at most 3): chips under the answer; a click or ↵ on a focused one sends
  `ext_action {action_id: "suggest:I"}` (0-based).
- `finish: {elapsed_ms, model?}`: the answer is complete (it also ends the stream, like `done`).
A part alone after the stream finished leaves the text as drawn. A `text` preview may carry `question` (drawn above the
answer in the heading style) and `blocks_before` (blocks drawn above the question: earlier turns of a conversation, under
a rule). A whole conversation can also be sent as blocks with `turn` separators.

**More blocks.** You may send `preview.blocks` yourself (a markdown preview, a detail, `blocks_before`); katniss-paneld keeps them
and only parses `markdown` into blocks when there are none. They are cleaned to these shapes (unknown kinds dropped, at
most 6 deep, 256 KiB of JSON); every `H` is cut to the inline tags of §Blocks, everything else escaped; plain fields are
drawn as plain text:
```json
{"type":"callout","tone":"info|warning|danger|neutral","title":"H?","html":"H"}
{"type":"sources","items":[{"n":1,"title":"Paygate provider","meta":"PR · 25 Aug","target":"pr:1479"}]}
{"type":"transcript","segments":[{"t":"03:12","speaker":"Jazer","speaker_index":1,"html":"H","hit":false}]}
{"type":"diff","rows":[{"label":"Status","old":"In Progress","new":"Done"},{"label":"Due","new":"Fri"}]}
{"type":"mail","from":"Mara","to":["You"],"cc":[],"subject":"Invoice","date":"Tue 8 Sep","collapsed":false,"blocks":[…]}
{"type":"turn","question":"Which payment providers do we use?"}
{"type":"properties","items":[{"label":"Due","value":"Fri","tone":"warning","note":"in 2 days"}]}
```
A transcript shows `mm:ss` times (a segment may send `t_ms` instead of `t`, or `text` instead of `html`), the speaker's
name above the first segment of a run in `speaker-1…4` (from `speaker_index`, else by order), and hits on an accent band.
A diff strikes the old value through. A `collapsed` mail is one line "From · date · subject" that opens on a click or ↵.
Property values are plain text.

**Blocks of `ext-ui-4` (Phase 17.Q).** Send these only when `hello` lists `ext-ui-4` (an older panel draws an unknown
kind as an empty paragraph). katniss-paneld cleans them in `crates/katniss-paneld/src/ext_blocks.rs`:
```json
{"type":"timeline","items":[{"time":"09:12","title":"Session on **subscription**","meta":"Claude Code · 42 min","icon":"terminal","tone":"info"}]}
{"type":"metrics","items":[{"label":"Claude subscription","value":"62 %","tone":"warning","hint":"resets Fri","sparkline":[12,18,31,44,62]}]}
{"type":"image","path":"/home/you/Pictures/whiteboard.png","alt":"The whiteboard after standup","max_height":240}
```
- `timeline`: 28 px rows: `time` (plain, drawn in the tabular `numeric` style in a column as wide as the widest time), a
  16 px `icon` (a Lucide name; otherwise, or for a name Katniss doesn't ship, a dot) on a rail joining the rows, `title`
  (inline Markdown, converted by katniss-paneld to H; send `html` with H instead if you already have it) and `meta` (plain,
  `text-tertiary`, right). `tone` (`accent`, `success`, `warning`, `danger`, `info`, `neutral`; the v4 `ok`, `warn`,
  `blue`, `muted` are mapped) colours the icon or dot. At most 500 rows: the rest are cut and counted in `more`, drawn
  as "N more". Rows without a title are dropped. katniss-paneld answers with `{time, html, meta?, icon?, tone?}` items.
- `metrics`: tiles 8 px apart, four to a row (five or more wrap): `label` (caption), `value` (plain, `numeric` 15/20, in
  the tone's colour when `tone` is set), `hint` (one plain `text-tertiary` line), `sparkline` (numbers; the last 120
  finite ones are kept) drawn as a line in the tone's colour, else the accent, over its soft fill. Every tile of the block
  keeps the same height. At most 16 tiles; a tile needs a `label`. The Process Monitor's detail is drawn by the same
  component.
- `image`: a local absolute `path` (`file` is read as `path`; a `file://` URL without percent-escapes as its path) to a
  `png`, `jpg`/`jpeg`, `gif`, `webp` or `bmp` that katniss-paneld can `stat` as a file. Anything else (a web URL, a relative
  path, `..`, a missing file, a folder, another extension) keeps the block with `path: ""`, and Katniss draws the error
  state ("Can't show <alt>"). The picture is fitted to the reading width (never enlarged past its own size), at most
  `max_height` px tall (48–1200, default 360), with `radiusMd` corners, a skeleton while it loads, and `alt` (plain) as
  its caption. Not to be confused with the `image` *preview* type (`{type:"image", file}`), which is unchanged.

**Reading zone.** → on an empty field (or Ctrl+→, or a click on the card) gives the preview or detail card the keys and a
2 px focus ring: ↑↓ scroll 3 lines, Space / Shift+Space and PgDn / PgUp a page, Home / End, Tab / Shift+Tab walk links,
citation chips, source rows, suggestion chips and folded mails, ↵ opens the focused one, Ctrl+A selects all text and
Ctrl+C copies the selection (or, after Ctrl+A or with nothing selected, the whole card as plain text: code fenced, tables
as Markdown, sources listed); Ctrl+K and your actions' keys still work; Esc, ← or a typed character (which goes to the
field) give the keys back. Since 17.Q the card is one selectable document: a mouse drag (it also enters the reading
zone) or Shift+click selects across blocks, and Ctrl+C copies that selection as plain text in block order (code verbatim,
a table row's cells tab-separated, a list item's marker and a transcript line's time and speaker kept when the start of
the line is selected, blocks a blank line apart); a plain click clears it. When a `transcript` has segments with
`hit: true`, the card opens on the first, ↑↓ in the reading zone move to the previous / next hit (no wrap; scrolling stays
on Space / PgUp / PgDn / Home / End), the hit it is on gets a 2 px focus ring, and a chip at the card's bottom right says
"2 of 5" (with ↑ ↓ keycaps while reading).

**Forms.** Field `kind: "readonly"` shows its `value` as text (not editable, skipped by Tab); `disabled: true` draws any
field dimmed and takes no keys. Both are submitted with their value as sent. A form with `dirty_guard: true` asks
"Discard your changes?" (a ConfirmSheet) before a changed form is left: Esc / ⌫ popping the view, or the selection moving
to another row. `layout: "page"` keeps the fields in a column of at most 520 px (a form that is a whole detail view).

**Toasts.** `ext_toast.toast_id` (named so because `id` is the request envelope's): a toast with the same `toast_id` as
the visible one updates it in place, words and icon only (`progress` "Sharing…" → `success` "Shared").

**Island.** `island_post` activity `icon` is a Lucide name (or an older glyph name); katniss-paneld passes it through untouched
and the Island draws an unknown name as circle-help.

`tests/ext-demo/katniss_like.py` uses all of it (views `ask`, `calls`, `meeting`, `note`); `ui/harness/check.py` drives it.

## ext-ui-4 (Phase 17 completion; capability `ext-ui-4` in `hello`; all additive)

Send these only when `hello` lists `ext-ui-4`; a Katniss without it refuses `ext_view_state` and ignores the
new fields. `tests/ext-demo/demo.py` uses each of them (views `filters`, `days`, `shots`, the `albums` global source) and
`ui/harness/check.py` drives it.

**View state.** `ext_view_state {view_session, loading?, status?, search_accessory?, empty?, scope?}`; only what you send
changes.
`loading: true` shows the 2 px loading bar under the field (after 150 ms) and, while the list is empty, row-shaped
placeholders instead of the empty state; send `loading: false` when the fetch ends (rows arriving don't end it).
`status` replaces the action bar's text (`null` gives the view its own back: the `status` of your last `ext_view_rows`,
or the detail's). `search_accessory` replaces the accessory (`null` removes it). `empty` (`{title, subtitle?, icon?}`)
replaces the view's declared empty text, e.g. for a day picked in a date accessory (`null` gives the declared one back).
`scope` selects a scope tab by id, or `null` for none: the strip stays with no tab selected until the user picks one,
which reaches you as an `ext_view_query` with that `filter`, as always; Tab from no tab picks the first, and Esc's scope
step goes back to `default_scope`. Both persist across a push and its pop. An unknown `view_session`, or one that isn't
yours, is `not_found`; a malformed accessory, an `empty` without a `title` or a `scope` the view doesn't declare,
`bad_request`.

```json
{"op":"ext_view_state","view_session":7,"loading":true,"status":"Fetching channels…"}
{"op":"ext_view_state","view_session":7,"loading":false,"status":null}
{"op":"ext_view_state","view_session":7,"scope":null,"empty":{"title":"Nothing logged on Tue 24 Nov","icon":"calendar"}}
{"op":"ext_view_state","view_session":7,"empty":null}
```
The demo's `Work log` view (`tests/ext-demo/demo.py`) does exactly this with its date accessory.

**Search accessory.** One control at the right end of the query band, declared on the view (`search_accessory`) or sent
with `ext_view_state`:
```json
{"kind":"dropdown","id":"group","label":"Group","options":[{"id":"apps","label":"Apps"},{"id":"procs","label":"Processes"}],"value":"apps"}
{"kind":"date","id":"day","label":"Pick a day","value":null,"placeholder":"Today"}
{"kind":"status","text":"Indexing 42 %","icon":"refresh-cw"}
```
A dropdown shows its value's label with a chevron and opens a menu (searchable above eight options); a date shows the day
("Thu 26 Nov") or its `placeholder` / `label` and opens the calendar (arrows a day / a week, PgUp/PgDn a month, T today,
M tomorrow, W next week, X none, ↵ picks); a status is a word with its icon and opens nothing. Without the mouse: Ctrl+K
lists it as "<label>…" (a dropdown without a label: "Filter…") in its own group, after the numbered actions and above the
copy actions; choosing it opens the menu or calendar. Esc closes an open popover before anything else. A pick is shown at
once and sent as `ext_action {row_id:"accessory", action_id:<accessory id>, value, query, view_session}` (`value`: the
option id, `YYYY-MM-DD`, or `null` for X); answer with rows, `ext_view_state` or a push. A dropdown `value` that isn't
one of its options shows the first; a date `value` that isn't a real `YYYY-MM-DD` is refused.

**Keys.** An action's `keys` is one of: `enter`, `ctrl+enter`, `shift+enter` (primary, secondary, tertiary); `ctrl+1` …
`ctrl+9`; the View keys pool `ctrl+shift+n`, `ctrl+d`, `ctrl+t`, `ctrl+l`, `ctrl+r`, `ctrl+s`, `ctrl+shift+p`, `ctrl+g`,
`ctrl+up`, `ctrl+down`; and the global keys whose meaning the action carries: `ctrl+e` (edit), `ctrl+c` (copy),
`ctrl+shift+c` (copy a link), `ctrl+delete` (remove), `ctrl+z` (undo). A view may declare its own `actions` (no row:
"Refresh", "New…"; `ext_action` arrives with `row_id: ""`; they are listed in Ctrl+K after the selection's): one with any
other key fails `ext_register` / `ext_update` with error `bad_key`, whose message names the view, the action and the key.
On a row (or a detail's actions) such a key is dropped and the action kept; Katniss logs it once per view and key.
v4's `ctrl+n` and `space` are no longer accepted.

**Layout `grid`.** Rows drawn as tiles, four a row: the row's `image` (a local absolute path; URLs and relative paths are
dropped) or its `icon`, then `title` and `subtitle`; sections are not drawn. ↑/↓ move a row, ←/→ a tile (with an empty
field), ↵ runs the primary action, a click selects and a double click runs it. Ctrl+→ opens the selected tile's preview
beside the grid (three a row then) with the keys in its reading zone; Esc or ← closes it. Previews are only asked for
while it is open. *(The contract said "→"; plain → moves to the next tile in a grid, so the detail is on Ctrl+→, the
"anywhere" form of the reading-focus key.)*

**Push from the main search.** A row of yours in the main search (a global or prefix source) whose action carries
`push: {view_id, params}` opens that view on top of the search when the action runs (↵ for the primary, its key, or
Ctrl+K), with no `ext_action`; you get `ext_view_open` with `params`. Esc or ⌫ on the empty field come back to the search
with the same query, your hit selected again once your source has answered.

## Managed extensions

Put `~/.config/katniss-panel/extensions/<id>.toml` beside `config.toml`:

```toml
exec = ["katniss", "panel-ext"]
autostart = true
```
Katniss starts it with `KATNISS_PANEL_SOCKET` and `KATNISS_PANEL_EXTENSION` (the file's stem) set, restarts it when
it exits (after 1 s, 5 s, 30 s), then gives up: Extensions shows it as **Failed** with the reason,
and Ctrl+K → Restart tries again. `katniss-panel doctor` has an `extensions` line.

## Example (Python, stdlib only)

`tests/ext-demo/demo.py` is the full demo; this is the smallest useful one.

```python
import json, os, socket
s = socket.socket(socket.AF_UNIX)
s.connect(os.environ.get("KATNISS_PANEL_SOCKET") or os.environ["XDG_RUNTIME_DIR"] + "/katniss-panel/katniss-paneld.sock")
n = 0
def send(**o):
    global n; n += 1; o["id"] = n; s.sendall((json.dumps(o) + "\n").encode())
send(op="hello", protocol=4, client="extension", pid=os.getpid())
send(op="ext_register", ext="hello-demo", name="Hello", version="1",
     sources=[{"id": "hi", "name": "Hello", "prefix": ">", "placeholder": "Say hi"}])
for line in s.makefile():
    m = json.loads(line)
    if m.get("event") == "ext_query":
        send(op="ext_rows", request_id=m["request_id"], done=True,
             rows=[{"id": "greeting", "title": "Hello, " + (m["text"] or "world")}])
```

Type `> Ana` in Katniss and a row "Hello, Ana" appears under **Hello**.

## Limits and guarantees

- Same user only: the daemon refuses another uid.
- Replies to your requests carry `ok:false` with a `code` (`bad_request`, `not_found`, `not_allowed`,
  `busy` for a prefix someone else owns, `not_ready`).
- A row or preview that breaks the rules is refused as a whole (`bad_request`); nothing partial is drawn.
- Rows only go to the panel that asked; sessions end when that panel closes.
- Nothing here can reach the user's files or run commands: an extension's code runs in its own
  process, with your permissions, as any program you start.
