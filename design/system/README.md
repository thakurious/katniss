Katniss is the keyboard launcher of an Omarchy laptop, and Katniss is the memory that lives inside it. This system defines how every Katniss surface looks, moves and responds to keys: the built-in views (search, clipboard, snippets, timers, processes, settings, menus), every extension view Katniss draws (Ask, Todos, Jira, Work log, Meetings, Memory, Mail, Inbox, Settings), the Island and the forms between them. Where this book and the code disagree, this book wins and the code is a bug.

Read the sections in order: **Anatomy** (the window and its five layouts), **Keyboard** (one key map for every view), **Motion**, **Content rendering** (how text, answers, transcripts and diffs are drawn), **Katniss views** and **Katniss views** (every screen, specified), **Extension protocol v5** (what an extension may ask for), **Audit** (what is wrong today, with evidence) and **Implementation plan**.

## Principles

1. **The list is for scanning, the detail is for reading.** A row is one line: an icon, a title, at most two accessories. Everything else goes to the detail pane, where it can wrap. Never shrink a title to make room for a tag; drop the tag into the detail.
2. **One key, one meaning, everywhere.** ↵ always runs the action named in the action bar. Ctrl K always opens the action panel. Tab always changes scope. Ctrl 1–9 always run the numbered actions of the selected item. A view may add keys; it may never redefine these.
3. **Text is the product.** Answers, meeting notes, transcripts, mail and Jira descriptions are rendered by one block renderer with one type scale. No view hands raw Markdown to Qt.
4. **Quiet chrome, one accent.** Selection is neutral (`selected`), not accent. The accent marks focus, the primary button, links and the caret. At most one filled accent element per screen.
5. **Say what happens before it happens.** Anything that leaves the machine is shown whole (`ChangeDiff`, `MailPreview`) and waits for ↵. Anything that cannot be undone asks with a `ConfirmSheet`. Anything that can be undone just happens and offers Undo.
6. **Never jump.** The window has one size. Lists keep their scroll and selection across refreshes. Detail content crossfades; it never blanks.

## Visual foundations

### Color

Katniss follows the live Omarchy theme. Five inputs come from `colors.toml`: `background`, `foreground`, `accent`, and the mode (dark or light by luminance of `background`). Every token is derived from those inputs with fixed rules, so any of the 24 Omarchy themes produces a legible panel. The values shown in this system are the derivation for the live theme (dark) and for Catppuccin Latte (light).

- **Neutrals** are `foreground` mixed into `background` at fixed weights: `surface-1` 4 % (light 3.5 %), `surface-2` 6.5 % (5.5 %), `selected` 10 % (8.5 %), `border` 10 % (12 %), `border-strong` 20 % (24 %). `raised` is 7.5 % in dark and pure white in light.
- **Text tiers** are solved, not picked: `text-secondary` is the lightest mix of `foreground` toward `background` that still reaches 4.6:1 on `selected`; `text-tertiary` the lightest that reaches 3:1 on `surface-1`. Each is solved on the worst ground the panel can show at its opacity (Frosted 0.94 over a black and a white backdrop), so on the live theme `text-secondary` is `#989999` in the panel against `#8f908f` on a solid ground. Use `text-tertiary` only for placeholders, disabled text and separators.
- **Accent** is the theme's own `accent`. `accent-text` is the accent moved toward `foreground` (dark) or black (light) until it reaches 4.6:1 on `selected`. `on-accent` is whichever of background, foreground, white or black has the most contrast on `accent`.
- **Status tones do not come from the theme's ANSI colors.** Themes reuse those slots freely (the live theme's `yellow` is a purple), so `success`, `warning`, `danger` and `info` are fixed OKLCH hues (150°, 70°, 25°, 245°) at L 0.80 / C 0.11 in dark and L 0.47 / C 0.15 in light. Each `*-soft` is its tone at 15 % (dark) or 9 % (light) over `window`. The hue never moves; where a tone would read under 4.6:1 on its soft fill (mid-dark themes such as Nord and Everforest), its lightness steps away from the ground until it does. Every status also carries a word or an icon; color is never the only signal.
- The **Island** keeps its own fixed near-black pill (`#0b0b0d`, text `#f4f4f5` / `#a1a1aa`) in every theme: it sits over arbitrary wallpaper and the bar, not inside the panel. Her face on it (components/VoiceIsland) adds two lights: the person's voice in a fixed cold white (`islandYou` `#e6edff`) and hers, `islandGlow`, the theme accent's hue at saturation ≥ 78 % and lightness 72 % (over 8:1 on the fill in every theme; a grey accent takes an ember hue), with `islandGlowSoft` (22 %) and `islandGlowText` (L 80 %); `islandSuccess` `#9ee6b4` and `islandWarning` `#f2c48d` are the status hues raised for the near-black.

Pairs and their contrast (dark / light): `text` on `surface-1` 17.7 / 6.7 · `text-secondary` on `selected` 4.9 / 4.6 · `accent-text` on `selected` 5.8 / 4.7 · `on-accent` on `accent` 7.8 / 4.9 · each tone on its soft fill ≥ 7.8 / ≥ 4.9 · `focus` on `surface-1` 6.8 / 5.0. `border-strong` on `surface-1` is 1.6 / 1.4 by design: inputs are told apart by fill and border together, and focus is always the 3:1 `focus` ring.

In code, tokens live in `Tokens.qml` with camel-case names (`surface1`, `textSecondary`, `accentSoft`); `on-accent` is `Tokens.textOnAccent`, because QML reads a property named `onAccent` as a signal handler.

## Type

Set the interface in Inter (variable, already installed on Omarchy) with features `cv11` and `ss01`, and data in JetBrains Mono. The sizes below are at Omarchy font base 12; Katniss multiplies them by base / 12 and rounds.

- `query` 17/24 for the search field. `title-lg` 18/24 semibold for the detail title. `heading` 15/20 semibold for prose headings. `row-title` 13/18 medium for every list row title. `body` 13/20 for prose and values. `label` 12/16 medium for labels and tags. `caption` 12/16 for status and help. `section` 11/16 semibold, sentence case, for section headers.
- `code` 12/18 mono for code, paths, PIDs and command lines; `numeric` 12/16 mono with tabular figures for timestamps and durations; `numeric-lg` 32/36 for the calculator and timers.
- Weights: 400, 500, 600 only. No bold (700) anywhere. No uppercase except keycap glyphs.
- Running text in the detail pane stops at 64 characters per line (`max-width: 64ch`) and is never justified.

### Space, size and radius

A 4 px grid (`space-half` … `space-8`). The window is `size-window-w` × `size-window-h` (820 × 520) for every view, with a `size-searchbar` (52) bar on top, an optional `size-scopebar` (36) strip, and a `size-actionbar` (40) bar at the bottom. List rows are `size-row` (36), or `size-row-rich` (48) where the view spec says so. The list column is `size-list-w` (328).

Radii nest: `radius-window` 12 → `radius-lg` 10 for popovers → `radius-md` 8 for rows and the detail card → `radius-sm` 6 for controls → `radius-xs` 4 for tags and keycaps. When the Omarchy theme sets corner radius 0, every radius is 0 (except `radius-full` on toggles and rings).

### Elevation

Three levels only. Level 0: everything on `window`. Level 1: the detail card and inputs on `surface-1`, no shadow. Level 2: things that float (action panel, dropdown, date picker, confirm sheet) on `raised` with `shadow-raised`. The window itself carries `shadow-window`. Nothing else casts a shadow.

### Motion

Motion explains where something came from. Durations are `duration-instant` 60, `duration-fast` 120, `duration-base` 160 and `duration-slow` 240 ms; things arrive with `ease-out` and leave with `ease-in`. The **Motion** section lists every animated moment. Reduce Motion (the Katniss setting or GNOME's `enable-animations=false`) sets every duration to 0 except crossfades, which keep 60 ms.

### States

| State | Treatment |
| --- | --- |
| Hover | `surface-2` fill, `duration-instant` |
| Selected (list) | `selected` fill on a `radius-md` shape inset 6 px from the list edges; no rail, no accent |
| Focus (keyboard, controls) | 2 px `focus` ring, offset 0 for inputs (plus a 3 px `accent-soft` halo), 2 px for buttons and chips |
| Pressed | `selected` fill for 60 ms |
| Disabled | `text-tertiary`, no hover, skipped by ↑↓ |
| Loading (view) | 2 px indeterminate `accent` bar under the search bar after 150 ms |
| Loading (detail) | keep the old content 150 ms, then a 3-line skeleton; never a centred copy of the row |
| Error | `EmptyState` in its error form with Retry (↵), or a `danger` toast for a failed action |

## Iconography

One line-icon set, drawn on Lucide's geometry (24 px grid, round caps and joins), at 16 px with a 1.75 stroke in rows, tags, the action panel and the action bar, and 20 px in empty states. Icons take `text-secondary` in rows and `text-tertiary` as accessories; tone colors only when the icon is the status (a `success` tick, a `danger` stop). App icons come from the desktop entry at 20 px with a 5 px radius. Extensions name icons from the set (`timer`, `sparkles`, `inbox`, `calendar`, `user`, `pin`, `audio`, `git-pull-request`, `git-commit`, `terminal`, `folder`, `file-text`, `mail`, `ticket`, `clock`, `check`, `circle`, …); an unknown name draws `circle-help` and logs a warning. Never emoji, never a Unicode glyph as an icon (the Island's "✎" is a bug).

Todo and task status lives in one 14 px glyph, never in a tag: an empty `tw-ring` (1.5 px `text-tertiary`) is to do, a half-filled `info` ring is in progress, a dashed ring is suggested, a `warning` ring is overdue, and `tw-tick` (a filled `success` disc with a check) is done.

## Content and voice

Katniss and Katniss speak plainly, in the second person, in sentence case.

- **Name things by what people recognize.** "Jira sprint", "Work log", "Waiting to send", not "pending actions" or "connectors".
- **Actions start with a verb and name the object when it is not obvious:** "Mark done", "Log time…", "Open in Jira", "Forget this meeting". An ellipsis means the action opens a form.
- **Status is short and factual:** "29 tasks · 3 sprints", "Saved", "Sent to Jira", "Couldn't send: Jira said 403. Sign in again under Agents and integrations → Integrations."
- **Errors say what went wrong and what to do**, never "Error:" or an apology.
- **Dates:** "Today", "Yesterday", "Tomorrow", weekday names within ±6 days ("Fri"), then "27 Nov", then "27 Nov 2025" outside the current year. Never ISO dates in rows. Times are 24-hour "14:05". Durations "4 h", "1 h 22 min", "45 min", "under a minute".
- **Counts** go in section headers and scope tabs, right-aligned or after the label, in tabular figures.
- **Placeholders** describe what the field does in five words or fewer: "Search todos", "Ask about your work". Syntax help lives in the detail pane's empty-query state, not in the placeholder.
