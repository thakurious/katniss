# Content rendering

Today an extension sends a Markdown string and Katniss hands it to Qt's `TextEdit.MarkdownText`. The audit shows the result: unthemed headings at Qt's sizes (an h1 at ~26 px next to 13 px body), dark-blue default links that cannot be read on a dark ground, indented "paragraphs" where Markdown had soft breaks, raw `[[wiki links]]`, tables in Qt's default grid, no code-block background, overlapping text at the bottom of long notes, and answer spacing faked with no-break spaces. Streaming answers are plain text until done and never become Markdown.

The fix is one renderer: **Prose**. It draws a list of typed **blocks** with native QML delegates that use this system's tokens and nothing else. Every long text in Katniss goes through it: Ask answers, meeting notes and transcripts, Memory notes, Daybooks, mail bodies, Jira descriptions and comments, settings help, Inbox items, file passages.

## Blocks

A detail is `{title?, subtitle?, accessories?, properties?, blocks[], actions_hint?}`. Blocks, in the order they appear:

| Block | Fields | Drawn as |
| --- | --- | --- |
| `heading` | `level` 1–3, `text` (inline) | level 1–2: `heading` 15/20 semibold, 8 px extra space above; level 3: `subheading` 13/20 semibold. Never larger than the detail title. |
| `paragraph` | `text` (inline) | `body` 13/20, `max-width: 64ch` |
| `list` | `ordered`, `items[]` (each inline text and optional nested `list`), `task` with `checked` | 20 px hanging indent, 4 px between items, markers in `text-tertiary`; task items draw a 14 px `tw-check` |
| `quote` | `text` (inline), `cite?` | 2 px `border-strong` rule, 12 px indent, `text-secondary` |
| `code` | `language?`, `text`, `filename?` | `CodeBlock`: `window` fill, `border` outline, mono 12/18, no wrap (horizontal scroll), header bar with language or filename and a copy affordance (Ctrl C copies it when the block is focused in reading mode) |
| `table` | `columns[]`, `rows[][]` (inline), `align?` | 12/18, header `text-secondary` semibold with a `border-strong` rule, row rules in `border`, horizontal scroll when wider than the pane |
| `divider` | — | 1 px `border`, 4 px margin |
| `callout` | `tone` (info, warning, danger, neutral), `title?`, `text` (inline) | `Callout`: soft tone fill, tone icon |
| `properties` | `items[]`: `{label, value (inline), tone?, note?, tag?}` | `Properties`: 2-column grid, label column 96–128 px, values **wrap** (never elide), `note` after the value in `text-secondary` |
| `sources` | `items[]`: `{n, title, kind, meta, target}` | `Sources`: 32 px rows with a citation chip `[n]`, title, meta; focusable in reading mode, ↵ opens |
| `transcript` | `segments[]`: `{t_ms, speaker, speaker_index, text, hit?}` | `Transcript`: 44 px mono time column, speaker name in `speaker-N` above the first of a run, consecutive segments of one speaker grouped |
| `diff` | `rows[]`: `{label, old?, new}` | `ChangeDiff`: old value struck through in `text-tertiary`, new value in `text` medium |
| `mail` | `from`, `to[]`, `cc[]`, `subject`, `date`, `body` (blocks or plain text) | `MailPreview`: header grid and body, exactly as it will be sent |
| `timeline` | `items[]`: `{time, title (inline), meta?, icon?}` | 28 px rows: time in `numeric`, icon, title; for Daybooks and Memory days |
| `image` | `file`, `alt`, `max_height?` | fitted, `radius-sm`, with a loading skeleton and an error state |
| `metrics` | `items[]`: `{label, value, tone?, sparkline?}` | 2–4 tiles in a row, value in `numeric` 15 px, optional sparkline (Process Monitor, Usage) |
| `actions_hint` | `text` | one `caption` line at the end in `text-secondary`, e.g. "↵ sends exactly this. Ctrl Delete throws it away." |

### Her console's blocks (A21)

| Block | Fields | Drawn as |
| --- | --- | --- |
| `results` | `title`, `columns[]`, `rows[{cells[], entity?, said}]`, `total`, `matched`, `where?`, `sort?`, `selected?`, `live?` | a table drawn from the turn's own tool results (never retyped); entity rows; filter and sort by voice; see `components/Console` |
| `suggestions` | `items[]` (≤ 3) | chips, each something to say; a click says it |
| `preview` | `title`, `text` | what a yes would send, framed in her light, with Send and Don't send: the floor's item |

### Inline text

Inline text is a small, safe markup: `**strong**`, `*emphasis*`, `` `code` ``, `[label](url)`, `[n]` citations, `{day:2026-11-25}` dates (rendered with the date rules: "Today", "Fri", "27 Nov"), `{key:Ctrl K}` keycaps. Katniss renders it to Qt `StyledText` with token colors; nothing else is interpreted. Links are `accent-text` with a 40 % underline. `[[Obsidian links]]` become links labelled with their last path segment.

### Legacy Markdown

Until every extension sends blocks, Katniss converts a Markdown preview to blocks itself (CommonMark + GFM tables and task lists) before drawing, so legacy previews look the same as block previews. Front matter, HTML comments and Katniss region markers are dropped. A soft line break inside a paragraph is a space; a hard break (two spaces or `\`) is a line break.

## AI answers (Ask)

The Ask view adopts the message-part model of Vercel's AI SDK UI (the same parts AI Elements draws) and maps each part to a Katniss component. Katniss does not run React or the SDK; it speaks the same vocabulary so an answer is a sequence of typed parts, not one string.

| AI SDK part / AI Elements component | Katniss stream event | Drawn as |
| --- | --- | --- |
| `reasoning` / `Reasoning`, `Loader` | `status` `{text}` ("Searching your history", "Reading 12 notes") | `Thinking`: 16 px spinner + shimmering status text, above the answer, removed when the first text arrives (kept collapsed as "Read 12 notes in 2.1 s" after) |
| `text` / `Response` | `text-delta` `{delta}` | `Prose`: the deltas are parsed as inline Markdown **while streaming** (paragraph and list structure appear live), with the block caret at the end |
| `source-url`, `source-document` / `Sources`, `InlineCitation` | `source` `{n, title, kind, day, target}` | Citation chips `[n]` in the text and the `Sources` block under the answer |
| `data-*` | `data` `{kind, …}` | Reserved: `properties`, `diff` blocks inside answers |
| `finish` | `finish` `{elapsed_ms, model}` | The caret goes, `Actions` row appears, the action bar status reads "Answered in 4.2 s · 5 sources" |
| `error` / error state | `error` `{message, retry}` | `Callout` danger with the message and "Press ↵ to try again" |
| `Actions` | — | Answer actions in the action panel: Copy answer (Ctrl C), Follow up (Shift ↵), Ask again (Ctrl R), Open source 1–9 (Ctrl 1–9) |
| `Suggestion` | `suggestions` `{items[]}` | Up to 3 follow-up chips under the answer; Tab focuses them in reading mode; ↵ asks |
| `Conversation` | — | The Ask thread: each turn is the question in `heading` 15/20, then the answer; earlier turns stay above |

Rules for answers:

- Citations are chips, never Unicode superscripts. Ctrl n opens source n.
- An answer that cites nothing says so in a neutral `callout` ("Nothing in your history mentions this").
- Sources are listed once, under the answer, in citation order. A source row opens the note (↵) or copies its link (Ctrl Shift C).
- No artificial spacing: block gaps come from the renderer (12 px between blocks).

## Long text

- **Selection and copy:** in reading mode, the whole detail is one selectable document: drag or Shift arrows select across blocks; Ctrl C copies the selection as plain text (Markdown for code blocks and tables); Ctrl A then Ctrl C copies everything.
- **Size:** previews up to 64 KiB render whole; beyond that the extension sends the first 64 KiB plus `truncated: {shown, total, open_action}` and Katniss draws a closing callout "Showing the first 40 of 300 segments. Open the full transcript (Ctrl ↵)".
- **Transcripts:** grouped by speaker run, timestamps `mm:ss` (`h:mm:ss` past an hour), search hits in the query get `accent-soft` behind the segment and the detail scrolls to the first hit.
- **Truncation in rows** is always end-ellipsis, except file paths (middle-ellipsis keeps the file name).
