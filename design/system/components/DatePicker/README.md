# DatePicker

A date field that understands words, with a calendar on ↓.

**Provide:** `label`, `value` (ISO), `optional?`.

- The field accepts "fri", "tomorrow", "+3d", "12 dec", "2026-12-12"; what it understood shows under it ("Fri 27 Nov").
- ↓ opens the calendar popover (`raised`, 252 px): 30 px day cells, today outlined, the chosen day `accent`, the keyboard cursor `selected`. Arrows move a day, PgUp / PgDn a month, T today, M tomorrow, W next week, X clears, ↵ picks.
