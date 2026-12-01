# Design

- `system/` — **the Katniss design system** (tokens, type, motion, key map, components, content rendering, the extension
  protocol's UI vocabulary, Katniss's and Katniss's views). It is the spec for how every Katniss surface looks, moves and
  is driven by the keyboard (decision P-D45 / D1). Read `system/README.md` first, then the numbered sections.
  It is a copy of the Claude Design artifact a private Claude Design canvas (version 1795609558-e377,
  2026-11-25), kept here so every agent can read it offline. **This copy is canonical**; change it in the same commit as
  the code it describes (and say so in PROGRESS.md). The artifact is the visual reference: `system/components/*/preview.html`
  render with `system/components/bundle.css` + `system/tokens.css`.
- `linux/`, `reference/` — layout snapshots and reference captures from earlier phases.

## Added after the 2026-11-25 snapshot

- **Protocol `ext-ui-4`** (Phase 17 completion): blocks `timeline`, `metrics`, `image` (already described in
  `system/04-content-rendering.md`); `ext_view_state {loading, status, search_accessory, empty, scope}`; view
  `search_accessory` (dropdown, date, status); `layout: "grid"`; `push` from a main-search hit; `bad_key` at registration.
  Wire shapes: `EXTENSIONS.md` §Protocol v5 and `PROTOCOL.md`.
- **Key map**: every global key lives in `ui/qml/Katniss/KeyRouter.qml` and follows `system/02-keyboard.md`; the
  differences fixed in Phase 17.Q are listed in `UI-DESIGN.md` §3.4. Gate: `ui/harness/keymap/check.py`.
- **Change with AI** (2026-11-26, Katniss asked for it): a pattern any Katniss view can offer (`Shift ↵` on the row, a
  pushed `detail` view whose search bar is the request box, the proposal as a `diff` block, ↵ makes it). Built from
  existing components and protocol shapes only; spec in `system/06-views-katniss.md` §Change with AI.
- **Posts** (2026-11-27, Katniss asked for it, LinkedIn first): a composer (`form`), the post's preview as blocks
  (text as literal paragraphs, `image` blocks, check callouts), scopes Write · Waiting · Sent · Problems, a pushed
  `grid` of recent media, the LinkedIn card and public projects in Settings, three Island activities. Existing
  components and protocol shapes only; spec in `system/06-views-katniss.md` §Posts.
- **Batched Prose**: a long note draws its first 24 blocks at once and the rest in batches (`BENCHMARKS.md`, detail swap).

- **The phone** (2026-12-01, PLAN A33/A35, D67): `system/08-views-phone.md` (screens, states, touch equivalents of the keys, the
  verdict-to-UI mapping, copy, the wire shapes the front end relies on) and `system/tokens-phone.json` (the thumb scale, her amber and the
  phone's type, in rem), merged with `tokens.json` into `ui/phone/tokens.css` by `scripts/phone-tokens.mjs`. `scripts/ds-lint.py --phone`
  fails on a literal in `ui/phone/`. Canvas: a private Claude Design canvas.

## Spec → code

| Design system | QML (`ui/qml/Katniss/`) |
| --- | --- |
| Tokens (colour, spacing, radii, sizes) | `Tokens.qml` (derived by `ThemeModel.js` from the Omarchy theme) |
| Type | `Type.qml` (`Type.apply(item, Type.body)`, `Type.sans`, `Type.mono`) |
| Motion | `Motion.qml` (`instant/fast/base/slow`, `easeOut/easeIn/easeStandard`, `loop*`) |
| Icons (Lucide) | `Icon.qml` + `icons/lucide/`, `LucidePaths.js` (`scripts/lucide-paths.py`) |
| SearchBar, accessory | `QueryField.qml`, `SearchAccessory.qml`, `LoadingBar.qml` |
| ScopeTabs | `ScopeTab.qml` (in `FilterBar.qml` / `KindChips.qml`) |
| ListItem, SectionHeader, Accessory | `ListRow.qml`, `AppRow.qml`, `ClipRow.qml`, `ResultRow.qml`, `ProcRow.qml`, `SettingRow.qml`, `FolderRow.qml`, `GroupHeader.qml`, `AccessoryChip.qml`, `StatusGlyph.qml` |
| ActionBar, Button | `ActionBar.qml` (`BarButton`) |
| ActionPanel | `ActionPanel.qml` |
| Toast | `Toast.qml` (in the action bar) |
| ConfirmSheet | `ConfirmSheet.qml` |
| EmptyState | `EmptyState.qml`, `ViewEmpty.qml` |
| Loading | `LoadingBar.qml`, `Skeleton.qml`, `Spinner.qml`, `ThinkingLine.qml` |
| Keycap | `Keycap.qml` |
| Detail card, Properties | `DetailFrame.qml`, `DetailHead.qml`, `PropGrid.qml`, `PropertyRows.qml` |
| Prose, CodeBlock, Callout, Transcript, ChangeDiff, MailPreview, Timeline, Metrics, Image | `Prose.qml`, `ProseText.qml`, `ProseSelection.qml`, `ProseModel.js`, `PaneCallout.qml`, `Metrics.qml`, `MetricTile.qml`, `RoundedImage.qml` |
| Sources, Suggestion, AskAnswer | `SourceList.qml`, `SuggestionChips.qml`, `ExtPane.qml` |
| TextField, Dropdown, DatePicker, SegmentedControl, Toggle, TagsField | `ExtForm.qml` (every field kind, tags included) on `BoxField.qml`, `MenuField.qml`, `CalendarField.qml`, `SegmentedField.qml`, `ToggleField.qml` / `ToggleSwitch.qml`; popovers `PopField.qml` |
| CalcCard | `CalcCard.qml` |
| ImageGrid | `ClipboardView.qml` (grid), `ThemesView.qml`, extension `layout: "grid"` in `ExtensionView.qml` |
| Island | `Island.qml`, `IslandView.qml` (its own fixed palette) |
| The phone (A33): console, deck, sheets, Inbox, Today, Settings | `ui/phone/` (`index.html`, `app.css`, `js/*.js`, `sw.js`), tokens from `system/tokens*.json` |
| VoiceIsland (her face, A17.12) | `VoiceIsland.qml`, `shaders/ribbon.frag`, `shaders/edge.frag` (+ `.qsb`, built with `/usr/lib/qt6/bin/qsb --glsl "100 es,120,150" --hlsl 50 --msl 12`); her filament in the panel: `VoiceFilament.qml` in `QueryField.qml` |

## Rules for new UI (checked)

1. Build from the components above; a new component gets a section in `system/` (and a `components/<Name>/README.md`).
2. Colours, fonts, radii and durations come from `Tokens`, `Type` and `Motion` only — `scripts/ds-lint.py` fails on
   literals (run by `ui/harness/check.py`). A deliberate exception carries `// ds-allow: <reason>`.
3. Keys: global keys are `KeyRouter.qml`'s; a view adds keys only from the View keys pool (`system/02-keyboard.md`).
   `ui/harness/keymap/check.py` must stay green; add the new view to it.
4. Rows: one line, at most two accessories, the title keeps ≥ 55 %; dates in words ("Today", "Tue 24 Nov"), never ISO;
   the detail says each thing once. Long text goes through `Prose` blocks, never Qt's MarkdownText.
5. Look at it: offscreen screenshots in 4 themes (`scripts/gallery.py`; new views get a gallery entry), and the
   human signs off before `gallery.py --update`.
