# Implementation plan

Work happens in two repos under their own rules: **Katniss** (`~/Projects/digup-linux`, QML + Rust, its own CLAUDE.md, phases and gates) builds every generic piece; **Katniss** (`~/Projects/katniss`) only changes what it sends. Katniss stays free of Katniss code. Each phase below is one branch in the named repo, small commits, gates shown with command output in that repo's PROGRESS.md.

## Decisions (all decided by Alex, 25 Nov 2026)

Every decision below was taken as recommended. They are binding for the phases that follow; changing one needs the human again.

| # | Decision | Decided |
| --- | --- | --- |
| D1 | Adopt this system as Katniss's UI spec, replacing UI-DESIGN.md §visual (keep its behaviour sections) **Yes.** UI-DESIGN.md links here and keeps only behaviour this does not cover |
| D2 | Inter Variable + JetBrains Mono as Katniss's faces, overriding Omarchy's `font.family` inside the panel (base size still follows Omarchy) **Inter + JetBrains Mono.** Fall back to the Omarchy font if Inter is missing |
| D3 | Status tones from fixed OKLCH hues, not the theme's ANSI slots **Fixed hues** (the live theme's yellow is purple) |
| D4 | One fixed window size (820 × 520) for every view, no collapse on empty query | **Fixed size always** |
| D5 | Extension protocol v5 (layouts, scopes, blocks, forms, streams, confirm) **v5, additive.** v4 still accepted |
| D6 | Markdown → blocks conversion in `katniss-paneld` with `pulldown-cmark` (a new Rust dependency in Katniss) **pulldown-cmark in katniss-paneld.** Dependency approved |
| D7 | Icon set: Lucide geometry, vendored as SVGs (ISC licence) or redrawn into KindIcon **Vendor Lucide SVGs** (~90); KindIcon becomes a lookup |
| D8 | Keyboard changes that break habits: Space types (Quick Look → Ctrl Y), Ctrl Shift N for New, Tab for search kinds | **All three accepted** |
| D9 | Vercel's AI SDK: adopt its message-part vocabulary, not the library (Katniss is QML, not React) | **Vocabulary only** |

## Phases

### T-A · Foundations (Katniss) — 2–3 days
- `Theme.qml` rewritten as the token derivation in the README (neutrals, solved text tiers, accent-text, fixed tones, shadows, radii nesting, sizes × base/12). Unit test (node, like `settings-model-test.mjs`) computing all 24 Omarchy themes and asserting every pair in the README's contrast table.
- `Motion.qml`: the four durations and three Bezier easings; Reduce Motion path.
- `Type.qml`: the 13 text styles; Inter / JetBrains Mono loading with fallback.
- `Icon.qml` + vendored icon set; unknown names draw `circle-help` and warn.
- **Gate:** `scripts/contrast-check.py` extended to the new tokens passes on all themes; qmllint clean.

### T-B · Shell (Katniss) — 3–4 days
- `Window` (fixed size, open/close motion), `SearchBar` (back, crumb, query, accessory, loading bar), `ScopeTabs`, `ActionBar` (status/toast slot, primary + Actions), `ActionPanel` (ordering rule, groups, destructive group, numbered keys, filter at the bottom), `Toast` (progress → success/failure in place, Undo), `ConfirmSheet`, `EmptyState` (empty, error), `LoadingBar`, `Skeleton`.
- `KeyRouter.qml`: the focus model (query, action panel, reading, form) and the global key map in one place; views register view keys from the pool.
- **Gate:** keymap test drives every view through every global key; golden screenshots of the shell in 4 themes (catppuccin, tokyo-night, catppuccin-latte, rose-pine) via `scripts/gallery.py`, reviewed by the human before baselines update.

### T-C · Lists (Katniss) — 2 days
- `ListItem` (36 px single line, 48 px rich), glyphs (ring, tick, progress, spinner, dot), `Accessory` (tag, text, date, icon, keys) with the 55 % title rule, `SectionHeader`, the shared sliding selection, scroll padding, paging hook.
- Port AppRow, ResultRow, ClipRow, ProcRow, SettingRow, FolderRow onto `ListItem`.
- **Gate:** list goldens; a row-fitting unit test (titles keep ≥ 55 % at 328 px with two tags).

### T-D · Detail and Prose (Katniss) — 4–5 days
- `katniss-paneld`: Markdown → blocks (pulldown-cmark, D6), with goldens over the real previews captured in this audit (meeting notes, Memory notes, Ask answers, settings help).
- `Prose.qml`: one delegate per block type; inline StyledText renderer; `Properties` (wrapping values), `CodeBlock`, `Table`, `Callout`, `Sources` + citation chips, `Transcript`, `ChangeDiff`, `MailPreview`, `Timeline`, `Metrics`, `Image`.
- Reading focus zone: scroll, Tab through links and citations, selection across blocks, Ctrl C / Ctrl A.
- Detail swap debounce and crossfade; skeleton after 150 ms.
- **Gate:** the 15 rendering findings in the Audit each have a golden that shows them fixed.

### T-E · Forms (Katniss) — 3 days
- `Form` (inline in the detail card, or page layout), fields: text, multiline, number, duration, date (+ calendar popover), dropdown (searchable > 8), segmented, tags, checkbox, toggle, email, readonly; per-field help and error; title and description; dirty guard; submit through the action bar.
- **Gate:** form keyboard test (Tab order, ↵ / Ctrl ↵ submit, Esc keeps the draft, dirty guard) and goldens of every field state (rest, focus, error, disabled).

### T-F · Built-in views (Katniss) — 4–5 days
- Search (scopes via Tab, calculator card, Home), Clipboard (+ grid), Snippets (+ form page), Timers, Process Monitor (+ ConfirmSheet end), Settings (→ into the editor), Omarchy menu and commands, Themes grid, Lock keyboard, Extensions, Onboarding restyle, Quick Look restyle and ← / →.
- **Gate:** the existing `ui/harness/check.py` behaviour checks still pass; new goldens for every view in 4 themes; the human signs off the gallery.

### T-G · Extension protocol v5 (Katniss) — 3 days
- Registration (layouts, scopes, `empty.by_scope`, search accessory, key pool validation), rows (glyph, accessories, keywords, sections), details (blocks, streams with the AI-part events), forms v5, toasts with ids and `ttl_ms`, `ext_view_state`, `ext_push`, action `confirm` / `style` / `opens`.
- Update `EXTENSIONS.md`, `PROTOCOL.md` and `tests/ext-demo/demo.py` to v5; the demo exercises every block and field.
- **Gate:** protocol tests (v4 and v5 extensions side by side); the demo's goldens.

### A-1 · Katniss on v5 (Katniss) — 4–6 days
- Register protocol 5: layouts, scopes, per-scope empty texts, distinct icons, keys from the pool (Ctrl T and Ctrl L now work).
- Rows per the Katniss views spec (≤ 2 accessories, keys in `keywords`, dates as `{date}`).
- Details as blocks: todo, Jira (with description, comments, diff), meeting (Meeting view, transcript block), memory (paging, Daybooks, meetings, wiki links), inbox (no code blocks), settings (help without raw keys), mail (`mail` block, thread), usage (`metrics`).
- Ask: conversation `detail` view, stream events (`status`, `text_delta`, `source`, `suggestions`, `finish`, `error`), stored sources for Earlier answers.
- Confirm on Forget meeting / Forget what was read; meetings' Review flow fixed (redraw after `review`).
- Island: icon names from the set; Inbox badge opens Inbox.
- **Gate:** Katniss's tests (no LLM calls: recorded streams for Ask), offscreen captures of every Katniss view on a copy of the real data, the Audit's Katniss findings each closed with a capture, PROGRESS.md updated.

### Q · Acceptance (both) — 1–2 days
- A live session with the human: open each view, run the keyboard script from the Keyboard section, read a long meeting, ask a question, prepare and discard a Jira change. Real blur and real keys (the parts the harness cannot show).
- Performance: open-to-first-frame within one frame at 60 Hz; detail swap ≤ 50 ms for a 64 KiB note; keystroke-to-results unchanged against `BENCHMARKS.md`.

Total: about 5–6 weeks of focused work, Katniss first (T-A → T-G), Katniss after T-G. T-A to T-C can ship to the live panel early behind the existing views (they change look, not behaviour).

## Files touched (Katniss)

`ui/qml/Katniss/Theme.qml`, `Motion.qml`, new `Type.qml`, `Icon.qml`, `KeyRouter.qml`, `ListItem.qml`, `Accessory.qml`, `SectionHeader.qml`, `ScopeTabs.qml`, `ActionBar.qml`, `ActionPanel.qml`, `Toast.qml`, `ConfirmSheet.qml`, `EmptyState.qml`, `Prose.qml` (+ `blocks/*.qml`), `Form.qml` (+ `fields/*.qml`), `ExtensionView.qml`, `ExtPane.qml` (retired into `Prose`/`Form`), every `*View.qml`, `ui/omarchy-plugin/Panel.qml`; `crates/katniss-paneld` (markdown → blocks, protocol v5); `EXTENSIONS.md`, `PROTOCOL.md`, `UI-DESIGN.md`, `tests/ext-demo/demo.py`, `scripts/gallery.py`, `scripts/contrast-check.py`.

## Files touched (Katniss)

`crates/katniss/src/panel_ext.rs` (registration, Ask stream), `panel_ext/connect.rs`, `panel_todos.rs`, `panel_jira.rs`, `panel_meetings.rs`, `panel_worklog.rs`, `panel_settings.rs`, `panel_connect.rs`, a new `panel_blocks.rs` (block builders), `crates/katniss/tests/panel_ext.rs`, `docs/PLAN.md` (A5 UI notes).
