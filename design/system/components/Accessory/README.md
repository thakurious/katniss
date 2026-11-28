# Accessory

What sits at the right end of a row: a tag, plain text, a date, an icon or keys. Tags carry state; text carries numbers.

**Provide:** one of `{tag, tone}`, `{text}`, `{date}` (ISO; formatted by Katniss), `{icon, tooltip}`, `{keys}`.

- Tag: 20 px, `radius-xs`, 11 px medium, padding 6, max 112 px with an ellipsis. Tones: neutral (`surface-2` / `text-secondary`), `accent`, `success`, `warning`, `danger`, `info`, each on its `*-soft` fill, and `outline` (1 px `border-strong`, no fill) for identifiers like snippet keywords.
- A tone always comes with a word; never a bare colored dot as the only signal (a `dot` may lead a word: "● 12:34").
- Text accessories: 12 px tabular `text-secondary` ("4 h", "13 %", "43 d").
- At most two per row in `list-detail`. Never a count of actions ("2 actions"), never a type label that the section header already says ("Command").
