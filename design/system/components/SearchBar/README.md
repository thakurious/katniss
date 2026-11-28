# SearchBar

The 52 px band at the top of every view: back button, breadcrumb pill, query field, one optional accessory, and the loading bar on its bottom border.

**Provide:** `crumb` (icon + view name; none in root search), `pushed` (shows the back button), `placeholder` (five words or fewer, in `text-tertiary`), `accessory` (a dropdown trigger or a status word), `loading` (shows the 2 px `accent` bar after 150 ms).

- The query is set in `query` (17/24); the caret is a 1.5 px `accent` bar.
- The crumb is 24 px high on `surface-1`, 12 px medium, icon 14 px in `text-secondary`. Two levels at most: "Meetings › Review".
- In the `form` layout the query field is hidden: the crumb names the form ("Snippets › New").
- Do not put syntax help in the placeholder ("Filter, or type + and a todo (+ send invoice fri #project @person)" is too long); put it in the detail's empty-query state.
