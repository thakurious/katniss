# TextField

One-line and multi-line text input, with label, help and error.

**Provide:** `label`, `value`, `placeholder?`, `help?`, `error?`, `optional?`, `multiline?`, `kind` (text, number, duration, email).

- Label above (`label`, `text-secondary`), 6 px gap, field 30 px (multi-line 76 px min, grows to 8 lines then scrolls).
- Field: `window` fill, 1 px `border-strong` inset, `radius-sm`, 13 px text, 10 px padding. Focus: 1 px `focus` inset plus a 3 px `accent-soft` halo. Error: 1 px `danger` inset and the message under the field.
- Optional fields say "optional" after the label; required ones say nothing.
- Durations and dates show what was understood under the field ("1 h 30 min", "Fri 27 Nov").
