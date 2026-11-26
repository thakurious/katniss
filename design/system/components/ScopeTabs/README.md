# ScopeTabs

A 36 px strip of text tabs under the search bar that narrows the view. Only views that declare scopes show it; a view without scopes has no strip at all.

**Provide:** `scopes` [{id, label, count?}] and the selected id. There is no hidden "none" scope: offer "All" when unfiltered is meaningful.

- Tab 26 px high, 12 px medium, `radius-sm`. Selected: `selected` fill and `text`. Others `text-secondary`; a scope with count 0 reads `text-tertiary` and stays reachable.
- Counts follow the label in 11 px tabular `text-tertiary`.
- Tab / Shift Tab cycles, wrapping. Clicking selects. Esc returns to the default scope before it pops the view.
- The selected fill slides between tabs (`duration-fast`, `ease-standard`).
