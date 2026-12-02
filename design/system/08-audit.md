# Audit (25 Nov 2026)

Every screen below was rendered and looked at, not inferred: the real panel QML (`ui/omarchy-plugin/Panel.qml`) offscreen at scale 1.25 against `katniss-paneld --mock`, with the real `katniss panel-ext` attached to the live `katnissd` (read-only browsing: no action that writes or sends was run; forms were opened, never submitted). The Island was rendered by its own harness. About 150 captures in all.

## What was seen

| Area | States captured |
| --- | --- |
| Search | Home (pinned, running, recent), app match, file match with "From your work", selection on an extension row, calculator, action panel, no results, system command (Shut Down), snippet and timer queries |
| Clipboard | All, Images grid |
| Settings (Katniss) | list, Search Folders editor, Reduce Motion toggle |
| Timers, Process Monitor (+ "Press ↵ again to end"), Snippets, Create Snippet, Themes, Omarchy Menu (+ drill into Style), Lock Keyboard, Onboarding step 1 | each |
| Ask | Earlier answers (4), selected answers, action panel, a typed question (not sent), "Found in your work" selection |
| Todos | 5 scopes, Overdue / This week / No date / Suggested sections, quick-add parsing, a filter with no results, Edit form, Log time form, action panel |
| Jira sprint | 5 scopes incl. empty Waiting, Edit form (after a 2–6 s blank), Move form, Comment form, action panel |
| Work log | Today, entry detail, Edit form, action panel |
| Meetings | 4 meetings, previews with notes, action panel |
| Memory | All, Features (error), Sessions, PRs |
| Mail | Write with the compose form, reply selection, empty Waiting to send, action panel |
| Inbox | Open (empty), Resolved |
| Agents and integrations | Agents, Integrations, Following, Meetings and time, Usage, She remembers, What she's learned, a setting's form |
| Island | compact, split, more, progress, expanded, alert, alert settled |

**Not reachable offscreen:** meeting Review mode (the `review` action sets state but the view did not redraw; may be a real bug, check live), real key events inside form fields, Frosted blur, Quick Look, onboarding steps 2–5, the bar widget, and anything that sends.

## Findings

### Broken (fix first)

1. **Wrong preview for search rows inside extension views.** Selecting a "Found in your work" row in Ask (and a "From your work" row in root search) shows "This setting is gone." Captures: Ask typed question → row 2; root search "notes" → row 3.
2. **Jira Edit and Move open to a blank pane for 2–6 s** (only the row's title, centred) before the form appears; there is no loading state.
3. **Memory → Features: "Can't read this: nothing is stored for feature 592 (not_found)"** as the preview of the first feature.
4. **The action panel survives Esc in the harness path and overlays later screens**; with no actions it shows "Search actions" with "No matching actions" drawn under the field (Mail, Memory, Inbox).
5. **Jira "Waiting to send" empty state says "No Jira tasks · Turn Jira on in Agents and integrations"** while Jira is on; one empty text serves every scope.
6. **Katniss keys Katniss drops:** Ctrl T (Start the timer) and Ctrl L (Log time…) show no shortcut in the action panel because Katniss only accepts a fixed key list.
7. **Rows run under the action bar:** the last list row's icon overlaps the footer text (Ask, Memory, Mail).
8. **A settings row with no title** (Claude account directory): only a path tag is drawn.
9. **Create Snippet keeps the search field live:** typed text lands in the query ("screenshot", "hi") while the form is shown.

### Text rendering (the "very bad" part)

10. Meeting notes: an h1 "Summary" at ~26 px beside 13 px body; the date line indented as if quoted; bullets indented 40 px; the last line of a long note overprinted by a timestamp ("…creator studio. 03:32").
11. Links in Qt's default dark blue on a near-black ground (Agents and integrations help, Memory, Suggested todos): unreadable.
12. Memory session notes: soft line breaks turned into indented runs; tables in Qt's default grid with doubled borders; `[[Katniss/Projects/…|…]]` printed raw in PR notes.
13. Ask answers: citations as Unicode superscripts (¹ ⁴ ⁹) that are hard to see and impossible to act on; paragraph spacing faked with no-break spaces; sources not shown with the answer; a streaming answer stays plain text.
14. Property values are one elided line ("We discussed how can be ingest orbit royalty for p…"); labels are a fixed 84 px.
15. Inbox resolved items render the session note with a 26 px h1 inside the preview of a question.

### Layout and density

16. Rows try to hold two lines and up to four tags in a 330 px column: Todos titles cut to "AD-2335 Metrix A…", the quick-add row to "se…" next to four tags.
17. Jira rows repeat the key in title and subtitle; story points, "5 h logged", "42 h left" fill the subtitle instead of the title.
18. The Ask view keeps an empty 34 px toolbar strip (no chips).
19. The selected row is marked twice: an accent tint and a left accent rail.
20. Two different header styles: views summoned directly show a magnifier + crumb pill + field; extension views add a strip; Create Snippet shows a crumb with a full-width form below and the field still active.
21. The footer shows up to four keycap hints whose set changes per view and per selection (Paste / Copy / Remove / Actions in Clipboard; Open / Reveal / Quick Look / Copy in a no-results search).
22. Forms draw their own submit button and a hard-coded "tab next field · esc back to the list" hint; form titles and descriptions are never drawn (Jira's "Nothing goes to Jira yet" note is invisible).
23. Choice fields are unselected pills: the current Jira status is not marked, and "In Progress" appears twice.
24. Mail: the raw thread id is an editable field; the To label lists six addresses inline; recent mails have no body preview and no actions.
25. Onboarding uses a separate palette (green tile, white button) unlike every other screen.

### Keyboard

26. Ctrl N is "next row" in most views and "New" in Snippets; Ctrl 1–7 are kind tabs in search but actions on extension rows; Tab means scope, sort, "into the pane" or "next field" depending on view; Space is Quick Look only after arrowing; Ctrl C works only after arrowing.
27. There is no keyboard way to scroll, select or copy text in the preview: focus never leaves the query.
28. "Forget this meeting" and "Forget what was read" run with no confirmation and no undo.

### Content

29. ISO dates in rows ("2026-11-25") next to "Today"/"Mon 23 Nov" elsewhere.
30. Labels that mislead: "Open the session" and "Suggested from your sessions" on tasks from meetings; Todos and Jira share one icon; Close the day shares Compose mail's icon; the Island review notice uses "✎" as an icon name.
31. Raw keys in help text ("meetings.delete_old_audio"), raw agent ids ("agent:x").

### What already works and stays

The Island (springs, rings, buttons) reads well. The calculator card, Process Monitor sparklines, the date field's natural language parsing, quick-add parsing, Undo toasts, the settings value/source/applies model and the "preview before sending" rule are good ideas that this system keeps and restyles.
