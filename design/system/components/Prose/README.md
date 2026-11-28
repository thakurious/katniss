# Prose

The block renderer: every long text in Katniss (answers, notes, transcripts, mail, descriptions, help) is a list of blocks drawn with these styles and nothing else.

**Provide:** `blocks[]` (heading, paragraph, list, quote, code, table, divider, callout, properties, sources, transcript, diff, mail, timeline, image, metrics, actions_hint). Legacy Markdown is converted to blocks first.

- 12 px between blocks; paragraphs `body` 13/20, max 64 characters per line.
- Headings: levels 1–2 `heading` 15/20, level 3+ `subheading` 13/20. A heading is never larger than the detail title.
- Lists: 20 px hanging indent, 4 px between items, markers `text-tertiary`.
- Links `accent-text` with a 40 % underline; inline code mono 12 on `surface-2`; strong is 600.
- Selectable in reading mode (Ctrl → or → on an empty query); Ctrl C copies the selection.
