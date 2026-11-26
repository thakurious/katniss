# AskAnswer

An answer from Almanac, drawn from typed parts the way Vercel's AI SDK UI and AI Elements model them: status (reasoning / loader), text (response), sources, suggestions, finish, error.

**Provide:** the question, then stream events: `status`, `text_delta`, `source`, `suggestions`, `finish`, `error`.

- The question in `heading` 15/20. Under it the `Thinking` line (spinner + shimmering status words) until the first text arrives; afterwards it collapses to "Read 12 notes in 2.1 s" in `caption`.
- Text is parsed as inline Markdown while streaming; the block caret sits at the end.
- Sources follow the answer; follow-up suggestions (3 at most) follow the sources.
- An answer without citations shows a neutral callout "Nothing in your history mentions this".
