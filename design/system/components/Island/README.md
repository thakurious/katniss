# Island

The pill under the bar that carries timers, recordings and notices while the panel is closed. It keeps a fixed near-black palette and spring motion in every theme.

**Provide (activity):** `id`, `icon` (from the icon set; never a Unicode glyph), `title`, `subtitle?`, `value?` or `ends_at`, `progress?`, `priority`, `alert?`, up to 3 `actions` [{label, danger?, opens?}].

- Compact 30 px pill (icon or ring, title ≤ 190 px, value in mono); split adds a 30 px bubble; expanded is 380 px with title, subtitle, big value, a 4 px progress bar, buttons and the other activities.
- Buttons are 26 px capsules; danger ones are tinted red and ask again inside the Island.
