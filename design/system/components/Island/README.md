# Island

The pill under the bar that carries timers, recordings and notices while the panel is closed. It keeps a fixed near-black palette and spring motion in every theme.

**Provide (activity):** `id`, `icon` (from the icon set; never a Unicode glyph), `title`, `subtitle?`, `value?` or `ends_at`, `progress?`, `priority`, `alert?`, `needs_you?`, up to 3 `actions` [{label, danger?, opens?}].

- Compact 30 px pill (icon or ring, title ≤ 190 px, value in mono); split adds a 30 px bubble; expanded is 380 px with title, subtitle, big value, a 4 px progress bar, buttons and the other activities.
- **Several at once, never hidden (todo 730).** Something that `needs_you` (a Review button, a question, a preview) gets its own 44 px row under the pill, with its buttons, centered, always pressable; while her face is the first activity, every other activity with buttons gets one too (a bubble can't be pressed). At most 3 rows, the rest counted ("+N more waiting"); rows follow the pill's spring. The input mask includes them. While something `needs_you`, her face shrinks to its one-line (minimized) form so both fit, unless she herself waits for a yes or a choice, can't do it, or holds a button such as Undo; she still listens, works and speaks, and the person can talk and press at the same time. The daemon never expires a `needs_you` activity on its `ttl`: it stays until a button is pressed or it is dismissed (a "Later" button sends `dismiss`).
- Buttons are 26 px capsules; danger ones are tinted red and ask again inside the Island.
