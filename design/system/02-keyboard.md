# Keyboard

Katniss is used with the keyboard first; the mouse works everywhere but is never required. This page is the complete key map. A view may add keys only from the "View keys" pool below and may never change the meaning of a global key.

## Focus model

There are four focus zones. Exactly one has focus at a time, and the action bar always shows what ↵ does in that zone.

| Zone | How you get there | What the keys do | How you leave |
| --- | --- | --- | --- |
| **Query** (default) | Opening Katniss, Esc from any other zone | Typing filters; ↑↓ move the list selection while the caret stays in the query | — |
| **Action panel** | Ctrl K | Typing filters actions; ↑↓ move; ↵ runs; Ctrl 1–9 run directly | Esc or Ctrl K |
| **Detail (reading)** | → on an empty query, or Ctrl → anywhere, or clicking the detail card | ↑↓ scroll 3 lines, Space / Shift Space and PgDn / PgUp scroll a page, Home / End; Tab / Shift Tab move between links, citations and sources; ↵ opens the focused link; Ctrl A selects all text; Ctrl C copies the selection (or everything when nothing is selected) | Esc, ←, or typing a character (which goes to the query) |
| **Form** | ↵ on a row whose primary action is "Edit…"/"Fill in…", or a form layout view opening | Tab / Shift Tab next/previous field; ↵ submits from a one-line field; Ctrl ↵ submits from anywhere (including multi-line fields, where ↵ is a new line); field keys below | Esc (keeps the draft; Esc again on the list discards it after a ConfirmSheet if it changed) |

The detail card shows a 2 px `focus` ring while it has focus (reading mode). The list selection stays visible (`selected`) in every zone.

## Global keys (every view)

| Key | Meaning |
| --- | --- |
| ↑ / ↓, Ctrl P / Ctrl N | Previous / next row (skips headers and disabled rows; wraps at the ends: no) |
| PgUp / PgDn | Previous / next page of rows in the list (in reading mode: scroll the detail) |
| Home / End with an empty query | First / last row |
| ↵ | The primary action of the focused zone (always the label shown in the action bar) |
| Ctrl ↵ | The secondary action of the selection |
| Shift ↵ | The tertiary action of the selection (when it has one) |
| Ctrl K | Open / close the action panel |
| Ctrl 1 … Ctrl 9 | The selection's numbered actions, in the order the action panel lists them (the panel shows the numbers) |
| Tab / Shift Tab | Next / previous scope tab (wraps). In a form: next / previous field. In reading mode: next / previous link |
| Ctrl E | Edit the selection ("Edit…") when it can be edited |
| Ctrl C (no text selected in the query) | Copy the selection's primary text (a path, a todo's text, an answer, a result) and toast "Copied" |
| Ctrl Shift C | Copy a link to the selection (Obsidian link, Jira URL, file URI) |
| Ctrl Delete | Remove / delete / drop the selection. Undoable deletes happen at once with an Undo toast; irreversible ones open a ConfirmSheet |
| Ctrl Z | Undo the last action while its toast is showing |
| Ctrl Y | Quick Look the selected file or image (search, clipboard images, screenshots) |
| Ctrl , | Agents and integrations |
| → (empty query) / Ctrl → | Focus the detail for reading |
| Esc | Step back, in this order: close the open popover → leave the form or reading zone → clear the query → leave the scope filter for the view's default scope → pop the view → close Katniss. A view opened straight from the Island (its Review button) or by `panel_show` has the launcher's home under it, so its Esc ends at the home, and one more closes |
| ⌫ on an empty query | Pop the view (in a root view: nothing) |
| Ctrl W | Close Katniss from anywhere |

**Removed from today's map:** Space as Quick Look (Space now always types), Ctrl 1–7 as kind tabs in search (now Tab), Ctrl N as "New" (now Ctrl Shift N), Ctrl O in every view (now only an action "Open in Katniss window" in search), Tab as "move into the pane" in Settings (now → or ↵).

## View keys (the only extra keys a view or extension may bind)

| Key | Conventional meaning |
| --- | --- |
| Ctrl Shift N | New … in this view (snippet, todo, mail) |
| Ctrl D | Duplicate, or mark Done where "done" is not ↵ |
| Ctrl T | Start / stop a timer on the selection |
| Ctrl L | Log time… |
| Ctrl R | Reload / read now / retry |
| Ctrl S | Save (in a form; same as Ctrl ↵) |
| Ctrl Shift P | Pin / unpin |
| Ctrl G | Toggle grouping (Process Monitor: apps ↔ processes) |
| Ctrl ↑ / Ctrl ↓ | Reorder (pins on Home) |

An extension declares keys from this pool and the global numbered keys only. Katniss refuses anything else at registration with a clear error, so a shortcut can never silently do nothing (today Ctrl T and Ctrl L are listed by Katniss but Katniss drops them).

## Field keys (forms)

| Field | Keys |
| --- | --- |
| Text | Standard editing; ↵ submits (one-line); Ctrl ↵ submits |
| Multi-line | ↵ new line; Ctrl ↵ submits |
| Dropdown (more than 5 options) | ↓ or Space opens; type to filter; ↑↓; ↵ picks; Esc closes |
| Segmented (2–5 options) | ← / → move the selection; the field is one Tab stop |
| Date | Type naturally ("fri", "tomorrow", "+3d", "12 dec") and the parsed date shows under the field; ↓ opens the calendar: arrows move a day, PgUp / PgDn a month, T today, M tomorrow, W next week, X clears, ↵ picks |
| Tags | Type to search saved names; ↑↓; ↵ adds the highlighted; Comma adds what was typed; ⌫ on an empty box removes the last tag |
| Checkbox / toggle | Space toggles |
| Duration | "1h 30m", "45m", "1.5h"; the parsed value shows under the field |

## The action panel's ordering rule

The panel lists, in order: the primary action (↵), the secondary (Ctrl ↵), the tertiary (Shift ↵), then the numbered actions 1–9 in the order the item gives them, then copy actions, then destructive actions in a separate last group in `danger`. Each item shows its shortcut on the right. The panel's title is the selection's title. Typing filters; matched letters are not highlighted.

## Mouse

Click selects a row; double click runs ↵; right click opens the action panel for that row; clicking a scope tab selects it; clicking outside the window closes Katniss; the action bar's buttons are clickable. Hover never changes the selection.

## Verification

Every view is covered by one table-driven test that presses each global key and checks the resulting state (`ui/harness` keymap test). A view that binds a key outside the pool fails registration in tests.
