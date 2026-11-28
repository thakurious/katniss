# Anatomy

## The window

One window, one size: `size-window-w` × `size-window-h` (820 × 520 at base 12; width is screen width − 32 when narrower; height is min(520, 62 % of the monitor)). Its top edge sits at 16 % of the monitor height. It never grows or shrinks with content: an empty query shows Home, not a collapsed field. The fill is `window` at the panel opacity setting (Frosted 0.94, Solid 1.0, Clear 0.82) over the compositor blur, with `radius-window` and `shadow-window`.

Top to bottom:

| Band | Height | Contents |
| --- | --- | --- |
| Search bar | 52 | Back button (only when the view is pushed), breadcrumb pill, query field, search-bar accessory (right). A 1 px `border` under it. The 2 px loading bar sits on that border. |
| Scope tabs | 36 | Only when the view declares scopes. Tabs left, the `Tab` hint right. A 1 px `border` under it. Never an empty strip. |
| Body | rest | One of the five layouts below. |
| Action bar | 40 | Left: status or toast. Right: the primary action (label + keycap), a separator, "Actions" + `Ctrl K`. A 1 px `border` above it. |

The window paints nothing outside these bands. Overlays (action panel, dropdowns, date picker, confirm sheet) float above the body; the toast lives inside the action bar.

### Search bar

- **Back button** (24 × 24, `surface-1`, chevron-left): shown when the view was pushed on top of another (Esc or ⌫ on an empty query goes back). Hidden in root views. Clicking it equals Esc.
- **Breadcrumb pill** (24 high, `surface-1`, 12 px medium): the view's icon (14 px) and name, e.g. "Todos". A drilled view shows the trail of up to two levels, "Meetings › Review". Root search shows no pill.
- **Query** in `query` style; placeholder in `text-tertiary`. The caret is `accent`, 1.5 px.
- **Search-bar accessory** (right, optional): a dropdown trigger for a secondary filter (e.g. Process Monitor "Apps ▾"), or a status word with an icon ("Indexing 42 %"). Never more than one.
- **Loading bar:** 2 px `accent` indeterminate bar on the bottom border, after 150 ms of loading, for the list or the detail.

### Scope tabs

Text tabs (26 high, 12 px medium, `radius-sm`); the selected tab has a `selected` fill and `text`; others `text-secondary`; a scope whose count is 0 reads `text-tertiary` but stays reachable. Counts follow the label in 11 px tabular `text-tertiary`. Every view with scopes has an explicit "All" tab when "no filter" is meaningful; there is no invisible "none" state. Right side: `Tab` keycap + "Scope".

### Action bar

- **Left, status:** the view's status line ("8 open · 3 overdue") in `caption` `text-secondary`, optionally with a 16 px leading icon. A toast replaces it while showing (see `Toast`).
- **Right, actions:** exactly two buttons. The primary action: its label + `↵` keycap (always the action ↵ runs right now, which changes with focus: in a form it is the form's submit). Then a 1 px separator. Then "Actions" + `Ctrl K`. When the selection has no actions, both buttons hide and only Esc remains implied.
- No other keycap hints appear here. Secondary keys are discoverable in the action panel, where every action shows its shortcut.

## The five layouts

| Layout | Body | Used for |
| --- | --- | --- |
| `list` | Full-width list, rows may show inline subtitles and up to three accessories | Commands-only lists without a useful preview (Omarchy Menu, Themes without preview, Extensions) |
| `list-detail` | List (328) + detail card (rest), detail card inset 6 px with `radius-md` on `surface-1` | Everything with something to read about the selection: search, clipboard, todos, Jira, meetings, memory, mail, settings |
| `detail` | One full-width reading surface, content column ≤ 680 wide, padded 20 × 28 | Reading long things: an Ask conversation, a meeting's notes and transcript, a Daybook, a mail thread |
| `form` | One full-width form, field column ≤ 520 wide, labels above fields | Creating or editing something with more than three fields: New snippet, Edit Jira issue, Compose mail |
| `grid` | Square cells, 4 columns (list-detail: 3), gap 8 | Images: clipboard images, screenshots |

A view declares its layout; Katniss never switches layout on its own. A list-detail view may push a `detail` or `form` view for one item (↵ "Open", Ctrl E "Edit…"); Esc pops back to the exact row.

Short forms (three fields or fewer: Log time, Comment, Move) stay in the detail card of `list-detail` with the list visible; long forms push the `form` layout.

### Body rules

- The list scrolls; the window does not. The selected row is kept 1 row away from the top and bottom edges while arrowing ("scroll padding" one row).
- The last row never sits under the action bar: the list's bottom padding is 6 px and it clips at the action bar's border.
- Section headers scroll with the list (not sticky) and are not selectable; ↑↓ skip them.
- The detail card scrolls independently. Its scrollbar is a 4 px `border-strong` thumb, visible while scrolling and on hover.

## Composition at a glance

```
┌──────────────────────────────────────────────────────────────┐
│ ‹  [◷ Todos]  Search todos                         Apps ▾    │ 52  search bar
├──────────────────────────────────────────────────────────────┤
│ [Open 8] Waiting 0  Done 22  Suggested 124  All     Tab Scope│ 36  scope tabs (optional)
├───────────────────────┬──────────────────────────────────────┤
│ Overdue             1 │ ┌──────────────────────────────────┐ │
│ ○ Metrix API V3 …  ▸ │ │ AD-2335 Metrix API V3 …         │ │
│ This week           2 │ │ Status   ● In Progress           │ │ body: list 328 + detail card
│█○ Admin QC Rehaul  ▸ █│ │ Due      Sat 21 Nov · overdue    │ │
│ ○ SSO login with …  ▸ │ │ …                                │ │
│                       │ └──────────────────────────────────┘ │
├───────────────────────┴──────────────────────────────────────┤
│ ◷ 8 open · 1 overdue            Mark done ↵ │ Actions Ctrl K │ 40  action bar
└──────────────────────────────────────────────────────────────┘
```
