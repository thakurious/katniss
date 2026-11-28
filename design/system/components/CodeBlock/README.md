# CodeBlock

Code, commands and logs inside Prose.

**Provide:** `text`, `language?` or `filename?`.

- `window` fill with a 1 px `border` inset, `radius-sm`. A 28 px header with the language or file name (11 px `text-tertiary`) and a copy affordance.
- Mono 12/18, never wrapped; wide lines scroll horizontally inside the block.
- Syntax colors use only `accent-text` (keywords), `success` (strings) and `text-tertiary` (comments).
- In reading mode the block is a Tab stop; Ctrl C copies just the block.
