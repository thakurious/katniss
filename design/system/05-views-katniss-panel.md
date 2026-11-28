# Katniss views

Every built-in view, specified. Columns: layout, scopes, row anatomy (title · inline subtitle · accessories, at most two in list-detail), detail, primary / secondary actions, status line, empty states. "Acc." lists accessories in priority order; when space runs out, lower ones drop to the detail.

## Search (root, Super D)

- **Layout** `list-detail`. **Scopes** All · Apps · Files · Images · Screenshots · Documents · Media · Code (Code only when code folders exist). Tab cycles; scopes with 0 results dim.
- **Sections** in order: Calculator (card, full width above the body), Commands, Applications, Files (by place: Documents, Pictures…), From your work (extension source), Weaker matches (fold).
- **Rows**
  - App: app icon 20 · name · generic name (inline, `text-secondary`) · Acc. "N actions" never; nothing. (Action count lives in the panel.)
  - Command: line icon · name · subtitle inline · Acc. the source as a `outline` tag only for extension commands ("Katniss").
  - File: kind icon or 20 px thumbnail · file name (middle-ellipsis) with matched words as `mark` · folder (inline) · Acc. date (relative).
  - Extension result: icon · title · kind and project (inline, e.g. "Commit · katniss") · Acc. date.
- **Detail** App: 48 px icon, name in `title-lg`, description, Properties (Launched, Last used, Desktop file), Actions list. File: preview (image fitted / PDF page / code with line numbers and matched words / passage with marks / audio waveform / video with moment bar), Properties (Kind, Size, Modified, Folder). Extension row: the extension's detail.
- **Actions** ↵ Open / Launch / Run · Ctrl ↵ Reveal in Files (files) or the secondary of the row · Ctrl Y Quick Look · Ctrl C Copy path · Ctrl Shift P Pin to Home · Hide from the launcher (danger group).
- **Status** "128 results · 12 weaker" · "Matching meaning…" with the loading bar while semantic search runs.
- **Empty query (Home):** sections Pinned, Running (timers, recordings), Recent. Detail as for the selection.
- **Empty / error:** no match: "No results for "zzzz"" · "Try fewer words, or search the web" (↵ "Search the web"). Daemon down: error state "Katniss's index isn't running" · ↵ Start it. Searching: never a centred "Searching…" in the body; keep the previous results with the loading bar.

## Calculator (inside search)

`CalcCard` full width under the scope tabs: expression left (`text-secondary`), "=" centre, result right in `numeric-lg` 24 with its unit and kind caption ("Conversion"). Selected by default when present; ↵ copies the result, Ctrl ↵ pastes it, Shift ↵ copies the expression and result.

## Clipboard history

- **Layout** `list-detail` (Images scope: `grid`, 3 columns in the list column, the detail shows the selected image). **Scopes** All · Text · Images · Files · Links · Colors.
- **Rows** kind icon (color swatch 14 px for colors, 20 px thumbnail for images) · first line of the clip · Acc. the source app's icon, then the age ("43 d").
- **Sections** Pinned, Today, Yesterday, Earlier.
- **Detail** by kind: text (Prose for Markdown-looking text, otherwise mono for code, `body` for prose), link (title, domain, URL, Open), color (swatch, HEX / RGB / HSL rows, each copyable), image (fitted, size), files (list), HTML (rendered text + "Has formatting" tag). Properties at the bottom: Source, Copied, Size / Characters. A one-time code shows its countdown.
- **Actions** ↵ Paste · Ctrl ↵ Copy · Shift ↵ Paste as plain text · Ctrl Shift P Pin · Ctrl Delete Remove (undoable).
- **Status** "7 items" · **Empty** "Nothing copied yet" · "Copy something and it appears here."

## Snippets

- **Layout** `list-detail`; New / Edit push `form`. **Rows** braces icon · name · keyword as an `outline` mono tag.
- **Detail** the text with placeholders as `accent-soft` tags, Properties (Keyword, Used, Last used), and argument fields when the snippet has `{argument:…}` blanks (filling them is a short form in the detail; ↵ pastes).
- **Actions** ↵ Paste · Ctrl ↵ Copy · Ctrl E Edit… · Ctrl Shift N New snippet… · Ctrl D Duplicate · Ctrl Delete Delete (undoable).
- **Form (New / Edit)** Name, Keyword (optional, mono), Text (multi-line, mono) with the placeholder help as field help, not a footer. The search bar shows the crumb "Snippets › New" and the query field is hidden in `form` layout (no stray typing).

## Timers

- **Layout** `list-detail`. **Sections** Start (typed duration first, then presets 1, 3, 5, 10, 15, 25, 30, 45, 60 min) · Running.
- **Rows** timer icon · "25 min tea" · Acc. the countdown in `numeric` (running) or "Paused".
- **Detail** `ProgressRing` 160 px with the time in `numeric-lg`, label, state; for a new timer one line "↵ starts it; it counts down on the Island".
- **Actions** ↵ Start / Pause / Resume / Dismiss · Ctrl 1 +1 min · Ctrl 2 +5 min · Ctrl Delete Cancel.
- **Empty (typed nonsense)** "That isn't a duration" · "Try 25m, 1h 30m or 15:30."

## Process Monitor

- **Layout** `list-detail`. **Scopes** CPU · GPU · Memory · Disk (sort). **Search-bar accessory** dropdown "Apps ▾ / Processes".
- **Rows** process icon (lock icon for protected) · name · PIDs count inline · Acc. the sorted metric in `numeric`.
- **Detail** name, command line (`code`), `metrics` block with four sparklines (CPU, GPU, Memory, Disk), Properties (PSS, Threads, Started, Scope), GPU engines.
- **Actions** ↵ End… (ConfirmSheet "End ghostty?" · "2 processes. Unsaved work is lost." · End ↵ / Cancel Esc; protected processes say why and offer Force end in the sheet) · Ctrl ↵ Copy PID.
- **Status** "CPU 25 % · GPU 30 % · 12.0 of 30.0 GB".

## Agents and integrations

- **Layout** `list-detail`. **Scopes** none; **Sections** General, Folders, Code, Launcher, Clipboard, Index and storage.
- **Rows** setting icon · name · Acc. the current value as text ("Super D", "On", "4 folders").
- **Detail** title, description (Prose), then the editor: hotkey recorder, toggle row, segmented control, editable folder list (rows with remove, "Add folder…"), two-step actions ("Clear the index…" opens a ConfirmSheet).
- **Keys** → or ↵ focuses the editor; Esc returns to the list. Toggles: ↵ toggles directly. No Tab into the pane.

## Omarchy menu, Omarchy commands, Themes, Lock keyboard, Extensions

| View | Layout | Rows | Detail | ↵ |
| --- | --- | --- | --- | --- |
| Omarchy menu | `list` (drills; crumb shows the path "Menu › Style") | icon · item · Acc. chevron for submenus, check for checked | none | Open submenu / Run |
| Omarchy commands | `list-detail` | terminal icon · command name · script name `outline` tag | what it runs (`code`), description | Run |
| Themes | `grid` 3 columns, each cell the theme's wallpaper thumbnail with its name and 5 color dots | — | — | Apply (the current theme has a `success` check and "Current") |
| Lock keyboard | `list-detail` | clock icon · duration | `callout` info explaining what is locked and how to unlock | Lock |
| Extensions | `list-detail` | extension icon · name · Acc. state tag (`success` Running, `warning` Restarting, `danger` Failed, neutral Off) | Properties (Version, State, Commands, Views), recent errors in a `code` block | Turn on / off · Ctrl R Restart |

## Onboarding

Five steps inside the same window size, same tokens: Welcome → Folders → Code (opt-in) → Shortcut → Ready. No separate brand palette: the green "T" tile and the white button go; the primary button is `accent`. Step dots at the bottom-left of the action bar; ↵ Next, ⌫ / Esc Back. The model download shows a real progress bar and a `danger` callout with "Try again" on failure.

## Quick Look (separate window)

1200 × 800, same tokens; title bar 44 px (file name, place tag, "Esc closes"); content fitted on `window`; ← / → previous / next result, Space or Esc closes, Ctrl ↵ Reveal, Ctrl C Copy path.

## Island

The Island keeps its own fixed palette and spring motion (see `Island`). States: compact pill (icon or ring, title ≤ 190 px, trailing value), split (+ bubble for a second activity), expanded (title, subtitle, big value, progress, up to 3 buttons, other activities), alert (expanded + one bounce). Icons from the icon set only.
