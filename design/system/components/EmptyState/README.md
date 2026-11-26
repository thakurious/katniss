# EmptyState

What a list or detail shows when there is nothing, or when something failed.

**Provide:** `icon`, `title`, `subtitle`, `action?` {label, keys}; each scope has its own.

- Centered in the body: a 40 px `surface-1` tile with a 20 px icon, `heading`-size title, 13/20 `text-secondary` subtitle (balanced, ≤ 360 px), optional secondary button.
- Error form: `danger-soft` tile, a title saying what failed, a subtitle saying what to do, Retry on ↵.
- Say why it is empty in this scope ("Nothing waiting · Edits you prepare wait here until you press ↵"), never a generic "No Jira tasks".
