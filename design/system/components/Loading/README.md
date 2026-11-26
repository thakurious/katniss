# Loading

Waiting, shown only when it is long enough to notice.

**Provide:** nothing; views set `loading` and the detail reports when its content is not ready.

- Under 150 ms: nothing changes. Then the 2 px `accent` loading bar runs on the search bar's bottom border.
- Detail: the previous content stays for 150 ms, then a 3-line skeleton (`surface-2` bars with a shimmer). Never a centred copy of the row's title.
- A form that is being prepared (Jira edit fetching transitions) shows its field skeletons, not a blank pane.
