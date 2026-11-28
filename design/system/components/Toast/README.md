# Toast

Feedback for an action, shown in the action bar's status slot (not floating over content). Four styles: progress, success, failure, neutral.

**Provide:** `style`, `text`, optional `action` {label, keys} (Undo is always Ctrl Z), optional `id` so a later toast with the same id updates it in place.

- Progress: 14 px spinner, text in `text`. When the job ends, the spinner crossfades into a `success` check or a `danger` cross and the text changes in place.
- Success lasts 2 s; with an action or as a failure, 6 s; progress lasts until it resolves.
- Failure text says what went wrong and what to do: "Couldn't send: Jira said 403. Sign in again under Agents and integrations."
- Undoable deletes always toast with Undo; never ask a ConfirmSheet for them.
