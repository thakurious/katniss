# ListItem

One row of a list: a 20 px leading icon or glyph, a one-line title, an optional inline subtitle, and up to two accessories (three in the `list` layout). 36 px high; 48 px in the rich variant, which puts the subtitle on its own line.

**Provide:** `title`, `subtitle?`, `icon` or `glyph` (ring, half, dashed, tick, progress, spinner, dot), `accessories[]` in priority order, `rich?`.

- Title `row-title` 13/18 medium `text`; subtitle 13 regular `text-secondary` after an 8 px gap on the same line. The subtitle shrinks and disappears first; the title keeps at least 55 % of the row before any accessory is dropped.
- Selected: `selected` fill on a `radius-md` shape inset 6 px from the list edges. No accent, no left rail. The highlight slides between rows (`duration-instant`).
- Hover: `surface-2`. Matched query words in search: `mark` (text weight 600 and a 1.5 px `accent` underline).
- App icons are 20 px with a 5 px radius. Line icons 16 px in `text-secondary`.
- Status lives in the glyph, not in a tag: an empty ring is to do, a half-filled `info` ring is in progress, a dashed ring is suggested, a `warning` ring is overdue, a `success` tick is done. A tag carries status only for states the glyph cannot say ("Blocked", "Couldn't send").
- The inline subtitle disappears entirely when fewer than 8 characters of it would show; it never ends as "A…".
- Use `rich` only where the view spec says so (mail, meetings in Review). Never a third line.
