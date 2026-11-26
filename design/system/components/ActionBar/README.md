# ActionBar

The 40 px band at the bottom of every view. Left: the view's status, or a toast. Right: exactly two buttons, the primary action with `↵` and "Actions" with `Ctrl K`.

**Provide:** `status` (text, optional 16 px icon), `primary` (the label of what ↵ does right now; it follows focus: in a form it is the submit label).

- No other keycap hints appear here. Every other shortcut is listed in the action panel.
- When the selection has no actions, the right side is empty.
- Buttons are 28 px high, `radius-sm`, hover `surface-2`; they are clickable.
- A toast replaces the status for its lifetime (see Toast).
