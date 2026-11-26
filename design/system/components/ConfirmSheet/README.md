# ConfirmSheet

Asks before something that cannot be undone: forgetting a meeting, deleting a recording, forgetting what was read, ending a process, discarding a changed form.

**Provide:** `title` (a question naming the thing), `message` (what is lost and what stays), `confirm_label` (the verb), `destructive`.

- Centered over a `scrim` at 60 %; 360 px sheet on `raised`, `radius-lg`, 20 px padding; a 32 px `danger-soft` icon tile for destructive sheets.
- Buttons right-aligned: Cancel (Esc) then the confirm button (↵), `danger` when destructive.
- Never for something with Undo.
