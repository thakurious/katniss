# TagsField

Several names in one field: people at a meeting, labels, mail recipients.

**Provide:** `label`, `value[]`, `suggestions[]`, `kind` (tags or email).

- Chosen values are neutral tags with a × inside the field; the field grows to more lines.
- Typing shows matching suggestions in a popover (as Dropdown); ↵ adds the highlighted one, Comma adds what was typed, ⌫ on an empty box removes the last.
- Email kind completes from recent addresses; the label never lists addresses.
