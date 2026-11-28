# ChangeDiff

Exactly what will be sent to another service, as changes. Used for every pending action (Jira edits, moves, comments) before ↵ sends it.

**Provide:** rows [{label, old?, new}] and an `actions_hint`.

- 1 px `border` box, `radius-sm`, rows 8 × 12 with 112 px labels.
- Old value struck through in `text-tertiary`, new value in `text` medium. A new field has no old value; a removed one shows "—" as new.
- Under it, one caption: "↵ sends exactly this to Jira. Ctrl Delete throws it away."
