# ActionPanel

The Ctrl K popover listing everything the selection can do, with its shortcut. It floats above the action bar at the bottom-right, 340 px wide, on `raised` with `shadow-raised` and `radius-lg`.

**Provide:** the selection's title (the panel's header) and its actions [{label, icon, keys, group?, destructive?}].

- Order: primary (↵), secondary (Ctrl ↵), tertiary (Shift ↵), numbered (Ctrl 1–9), copy actions, then destructive actions in a last group drawn in `danger` (selected fill `danger-soft`).
- Items are 32 px, icon 16 px `text-secondary`, label 13 px, keycaps right-aligned.
- The filter field is at the bottom, 38 px, placeholder "Search actions". Typing filters; ↑↓ move; ↵ runs; Esc or Ctrl K closes; Ctrl 1–9 still run directly.
- No actions: the panel does not open (the action bar hides "Actions").
