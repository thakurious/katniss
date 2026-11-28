# Button

Buttons appear only in sheets, empty states and the `page` form footer; everywhere else the action bar is the button.

**Provide:** `label`, `style` (primary, secondary, danger, ghost), `keys?`.

- 30 px, `radius-sm`, 12 px semibold. Primary: `accent` / `on-accent`, one per screen. Secondary: `surface-2` with a `border-strong` inset. Danger: `danger` fill with `window` text, only in a ConfirmSheet.
- A keycap inside the button shows its key in the button's own color.
- Focus: 2 px `focus` ring offset 2 px.
