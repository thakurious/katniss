# Dropdown

Pick one of many. Searchable when it has more than 8 options.

**Provide:** `label`, `options` [{id, label, icon?, section?}], `value`.

- Trigger: a 30 px field showing the current value and a chevron; ↓ or Space opens.
- Menu: `raised`, `shadow-raised`, `radius-lg`, 6 px padding, 32 px items, the current value with a check, max 8 visible rows then scroll; with more than 8 options a filter field sits at the top.
- Options are unique: never the same label twice ("In Progress" appears once).
