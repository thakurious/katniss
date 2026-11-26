# Almanac views

Almanac draws through the extension protocol (v5, next section). Each view below is specified the same way as Trowel's. Dates follow the content rules ("Today", "Fri", "27 Nov"); never ISO in rows.

## Commands in search

Ask Almanac (sparkles), Todos (circle-check), Jira sprint (ticket), Work log (timer), Meetings (audio), Memory (book), Inbox (inbox), Compose mail (mail), Almanac settings (settings), Close the day (book-check), Copy standup (clipboard-copy). Each icon is distinct (today Todos and Jira share one, and Close the day shares "text" with Compose mail). Commands show the inline subtitle; no "Command" tag.

**Close the day** runs with a progress toast ("Writing today's Daybook…" → "Daybook written · Open it ↵"), then ↵ on the toast opens the Daybook in the Memory `detail` view. **Copy standup** toasts "Standup copied" with "Show" (opens it in a `detail` view).

**From your work** (global search source): up to 3 rows under their own section. Row: kind icon · title · "Commit · almanac" inline · Acc. date. Every kind has ↵: session / feature / todo / meeting → open in Almanac (Memory detail, Todos, Meetings); commit / PR → open the PR or commit on GitHub (secondary: Copy the hash). No row is inert.

## Ask Almanac

- **Layout** `list-detail` for the question list; ↵ on a question pushes the `detail` layout **Answer** (the conversation).
- **Search bar** placeholder "Ask about your work". **Scopes** none (no empty strip).
- **List sections**
  - *Ask* — one row when the query is not empty: sparkles · the typed question · Acc. `Ctrl ↵` hint never; nothing. Detail: a `callout` info "↵ asks Claude with the notes below. Uses your Claude subscription." followed by the 8 best matches as a `sources`-style block ("These notes will be read").
  - *Found in your work* — up to 8 matches (kind icon · title · kind and project inline · Acc. date). Detail: that item's own detail (never "This setting is gone").
  - *Earlier* (empty query) — the last 15 questions: sparkles · question · Acc. date. Detail: the stored answer rendered with Prose, with its sources (stored with it, not fetched on ↵).
- **Answer view (`detail`)** the conversation: each turn = question (`heading`), `Thinking` while working, the answer (Prose, citations), `Sources` block, follow-up `suggestions`. The query field becomes the follow-up box (placeholder "Ask a follow-up"); ↵ sends a follow-up, Esc goes back to the list with the question selected.
- **Actions** (answer) ↵ Follow up (when the query has text) · Ctrl C Copy answer · Ctrl R Ask again · Ctrl 1–9 Open source n · Ctrl Shift C Copy as Markdown with sources.
- **Status** "Answered in 4.2 s · 5 sources · claude sonnet" / "Answering…" / "Couldn't answer: Claude is rate limited until 15:40".
- **Empty** "Ask about anything you've worked on" · "Your sessions, commits, PRs, meetings and todos are searched first; Claude answers from them."

## Todos

- **Layout** `list-detail`. **Scopes** Open · Waiting · Done · Suggested · All, with counts. Default Open.
- **Quick add:** typing `+ text…` turns the first row into the add row: ring (dashed) · the parsed text (the words that became fields are removed from the title) · Acc. the parsed date. Detail: Properties showing every parsed field as it will be saved (Due, Project, Waiting on, Jira) and the syntax help under them. ↵ adds and clears the query; the new row animates in and stays selected.
- **"New todo…"** is an action (Ctrl Shift N), not a permanent first row. It pushes the `form` layout.
- **Sections** Overdue (`warning` header), Today, This week, Later, No date, Waiting on others (All), Done, Suggested from sessions, Suggested from meetings.
- **Row** status glyph (empty ring to do, half `info` ring in progress, `warning` ring overdue, dashed suggested, `success` tick done; a Jira-linked todo takes its glyph from Jira's status category) · todo text · project inline (drops first) · Acc. one tag: the running timer "● 12:34" (`accent`), else the due date (`warning` overdue, `accent` today, neutral otherwise), else a state the glyph cannot say ("Blocked" `warning`). Nothing else: no "N SP", "5 h logged", key, Jira status name or labels in the row.
- **Detail** title = todo text (no Jira key prefix; the key is a tag in the subtitle line), subtitle line: tags for Jira key (`info`), project, source; then Properties: Status, Due ("Sat 21 Nov · 4 days overdue"), Waiting on, Time ("5 h in all · 4 h today"), From (a link to the session, meeting, Slack message or mail); for Jira-linked: Sprint, Story points, Estimate / Remaining / Logged, Priority, Labels; then Notes (Prose); then "Also mentioned in" as a `sources` block.
- **Actions (open)** ↵ Mark done · Ctrl ↵ Open the source · Ctrl E Edit… · Ctrl T Start timer / Stop timer… · Ctrl L Log time… · Ctrl 1 Snooze to tomorrow · Ctrl 2 Snooze to next week · Ctrl 3 Waiting on someone… · Ctrl C Copy text · Ctrl Delete Drop (undoable). Jira-linked add Ctrl 4 Edit in Jira… · Ctrl 5 Move… · Ctrl 6 Comment… · Ctrl 7 Open in Jira.
- **Actions (suggested)** ↵ Add to my todos · Ctrl E Edit, then add… · Ctrl ↵ Open the session / meeting / message (label names the real source) · Ctrl Delete Not a todo (undoable).
- **Actions (done)** ↵ Reopen · Ctrl C Copy text.
- **Forms** Edit (pushed `form`): Todo (text), Due (date), Waiting on (tags over people, optional), Project (dropdown), Jira key (text, optional, validated `ABC-123`), Notes (multi-line). Log time (detail card): How long (duration), Day (date), What did you do (multi-line, optional). Stop timer (detail card): What did you do (optional).
- **Status** "8 open · 1 overdue · + adds one".
- **Empty** Open: "Nothing open" · "Type + and a todo to add one, like + send invoice fri #almanac". Suggested: "No suggestions" · "Follow-ups from your sessions, meetings and Slack appear here." Each scope has its own empty text.

## Jira sprint

- **Layout** `list-detail`. **Scopes** All · To do · In progress · Done · Waiting to send, **with counts**.
- **Sections** one per active sprint: "AD Sprint 9" with the dates as the section's right text ("16–30 Nov · 17"), then "Not in a sprint".
- **Row** status glyph from Jira's status category (empty to do, half `info` in progress, `success` tick done) · summary · key inline in `text-secondary` (drops first) · Acc. one tag: "N waiting" (`accent`) when changes wait to be sent, else a blocking status by name ("Blocked" `warning`), else the due date. The exact Jira status name, story points, estimates and labels live in the detail.
- **Detail** title = summary; subtitle tags: key (`info`), type, priority (only High/Highest, `warning`); Properties: Status, Sprint, Story points, Estimate · Remaining · Logged (one row: "16 h · 12 h left · 4 h logged"), Due, Labels, Parent; **Description** rendered with Prose (today it is never shown); latest 3 comments; "Waiting to send" as a `diff` block when changes are queued.
- **Actions** ↵ Mark done (prepares the move to Done) · Ctrl E Edit in Jira… (pushed `form`; loads with a skeleton, never a blank pane) · Ctrl 5 Move… · Ctrl 6 Comment… · Ctrl T Start timer · Ctrl L Log time… · Ctrl 7 Open in Jira.
- **Edit form** Summary · Status (dropdown, current value selected, duplicates removed) · Priority (segmented: Highest … Lowest, current selected) · Story points (number) · Original estimate · Remaining (durations) · Due (date) · Labels (tags) · Description (multi-line, Markdown) · submit "Prepare the change" → toast "1 change for AD-2320 waits for you · Review ↵" which opens the Waiting to send scope.
- **Waiting to send scope** rows: send icon · "AD-2320: status → Done, points 5 → 3" · Acc. "not sent" `warning`. Detail: `diff` block, then `actions_hint`. ↵ Send to Jira (progress toast → "Sent to Jira") · Ctrl Delete Discard (undoable).
- **Empty** per scope; Waiting: "Nothing waiting" · "Edits, moves and comments you prepare wait here until you press ↵." Jira off: "Jira is off" · ↵ Open Almanac settings.

## Work log

- **Layout** `list-detail`. **Scopes** Today · Yesterday · This week · Pick a day… (date picker in the search-bar accessory).
- **Sections** per day with the total on the right ("Today · 4 h"). A running timer is pinned as the first row with a `accent` "● 12:34" tag.
- **Row** timer icon · the todo text · Acc. duration in `numeric`. The note's first line shows only in the detail.
- **Detail** title = todo; Properties: Day, Time (`numeric`), Between ("14:04–18:04"), How (Timer, Jira, Typed), Ended (when stopped by idle or sleep, `warning`); Note (Prose) or `callout` "No note yet · ↵ adds one".
- **Actions** ↵ Edit… (detail-card form) / Stop the timer… (running) · Ctrl ↵ Open the todo · Ctrl Delete Delete (undoable).
- **Status** "1 entry · 4 h".

## Meetings

- **Layout** `list-detail`; ↵ on a finished meeting pushes the `detail` **Meeting** view; Review pushes the **Review** flow.
- **Scopes** All · Needs review · In progress · Stopped, with counts.
- **Sections** by day.
- **Row** state glyph (success tick when notes are ready, spinner when processing, `danger` stop when failed) · title · "14:05 · with Jazer" inline · Acc. (1) "Needs review" `accent` or "2 tasks" `info`, (2) duration.
- **Detail (preview)** title; subtitle "Wed 25 Nov · 13:36 · 4 min · with Jazer"; Properties: State, People, Language, Todos; Summary (Prose, first 2 sections only) and "↵ Read the notes".
- **Meeting view (`detail`)** Summary, Decisions, Action items (task list), Notes, then Transcript (`transcript` block). The query field filters the transcript (hits highlighted, ↑↓ jump between hits).
- **Processing** row tag "Transcribing 40 %" with a progress ring as the glyph; detail shows a step list (Recorded ✓ · Transcribing 40 % · Cleaning · Writing notes).
- **Actions** ↵ Read the notes / Review… (unreviewed) · Ctrl ↵ Open in Obsidian · Ctrl E Edit names, note and tasks… · Ctrl 2 Write the notes again · Ctrl 3 Delete the recording… (ConfirmSheet) · Ctrl C Copy the summary · Ctrl Delete Forget this meeting… (ConfirmSheet: "Forget "Orbit royalty…"?" · "The notes, transcript and recording are deleted. Todos you added stay." · Forget ↵ / Cancel Esc).
- **Review flow** (pushed `list-detail`, crumb "Meetings › Review"): steps as sections — People and note (one row → form in the detail card: Who was there (tags), A note (multi-line), Title), Voices (one row per speaker → form "Who is Speaker 2?" with their first words as a quote block), Tasks for you (suggested todo rows with Ctrl 2 Add all / Ctrl 3 Discard all), Finish (↵ Done reviewing). The action bar status shows progress "2 of 4 done".

## Memory

- **Layout** `list-detail`; ↵ pushes the `detail` view of the item.
- **Scopes** All · Daybooks · Features · Sessions · PRs · Meetings, with counts.
- **Sections** by day. Paged: 200 rows at a time; reaching the end loads the next page with a skeleton row (today it stops at 200 silently).
- **Row** kind icon · title · project inline · Acc. status tag only when meaningful (`success` merged, `info` active).
- **Detail** title; subtitle tags: kind, project, branch; Properties for the kind (session: agent, prompts, duration; PR: state, +/−, review; feature: status, sessions, PRs); the note rendered with Prose (wiki links become links); "Related" `sources` block. A missing note shows the error state "This feature has no note yet" · Ctrl R Regenerate, never "not_found".
- **Daybook detail** `timeline` of the day, then the Daybook sections (Prose), Slack and Email sections as Prose with permalinks.
- **Actions** ↵ Open · Ctrl ↵ Open in Obsidian · Ctrl Shift C Copy Obsidian link · Ask about this (Ctrl 1: opens Ask with the item as context).

## Inbox

- **Layout** `list-detail`. **Scopes** Open · Resolved, with counts.
- **Row** kind icon (help-circle for questions, alert-triangle for warnings, send for pending actions) · title · Acc. kind tag.
- **Detail** the question in `title-lg`; Properties (Asked because, Kind, When); the context as Prose (never a raw code block); the choices as a numbered list matching their keys.
- **Actions** ↵ the first answer ("Yes, file it under A4") · Ctrl 2 … Ctrl 9 the other answers · Ctrl Delete Dismiss.
- **Empty** "Nothing needs you" · "Almanac asks here when it isn't sure." The Island badge "Almanac · 3" opens this view.

## Compose mail

- **Layout** `list-detail`; Write and Reply push the `form` layout; ↵ on the form shows the `mail` preview in the detail card before anything is sent.
- **Scopes** Inbox · Waiting to send, with counts.
- **Row (Inbox)** mail icon (dot `accent` when important) · subject · sender inline · Acc. age.
- **Detail** the mail itself: `mail` block (From, To, Date, Subject, body as Prose), the thread's earlier messages collapsed above.
- **Actions** ↵ Reply… · Ctrl ↵ Reply all… · Ctrl Shift N New mail… · Ctrl 1 Open in Gmail.
- **Form** To (tags over recent addresses, with completion), Cc (tags, optional), Subject, Message (multi-line), When ↵ is pressed on the preview (segmented: Send · Save as draft). The thread id is never shown. Submit "Show the preview" → the `mail` preview in the detail with `actions_hint` "↵ sends exactly this".
- **Waiting to send** lists mail actions only (Jira actions live in Jira's scope; a combined list lives in Inbox under "Waiting to send").

## Almanac settings

- **Layout** `list-detail`. **Scopes** Agents · Integrations · Following · Meetings and time · Usage.
- **Row** setting icon · label · Acc. (1) value tag (`accent` "On", neutral text), (2) `warning` "After restart" or `outline` "config.toml". Every row has a label (today the Claude account directory row has none).
- **Detail** title, Properties (Value, From, Applies), help as Prose (keys shown as `code`, never raw `snake_case` in sentences), the readiness state as a callout (`success` Ready · `warning` Not ready), then the editor inline: toggle, segmented, dropdown, text — saving with ↵.
- **Integrations** rows Jira / Slack / Gmail: brand-neutral icons, Acc. state tag (`success` On, neutral Off, `warning` Needs setup, `danger` Problem) and "Read 8 min ago" in the detail. Actions ↵ Read now · Ctrl 1 Sign in again… · Ctrl Delete Forget what was read… (ConfirmSheet).
- **Following** rows: channel / person / label icon · name · Acc. `success` check "Following". ↵ Follow / Stop following (undoable). A loading skeleton while the list is fetched.
- **Usage** a `metrics` block on top (Claude subscription %, calls today, failures), then rows per day and provider with tokens in `numeric`.

## Island activities (Almanac)

| Activity | Pill | Expanded | Buttons |
| --- | --- | --- | --- |
| Recording | red pulsing dot · "Weekly sync" · `numeric` 12:41 | subtitle "Recording · started because a call began", two level meters | Stop · Mark moment · Discard (danger, asks again in the Island) |
| Call detected | mic icon · "A call is on" | "Almanac isn't recording" | Record |
| Timer | timer ring · todo text · 12:34 | "Stop logs it to today's work log" | Stop |
| Timer logged | check · "1 h 5 min logged" | todo text | Add a note (opens Work log at the entry) |
| Review ready | file-check icon · "Notes ready" | "Orbit royalty · 1 task for you" | Review (opens the Review flow) |
| Inbox | inbox icon · "Almanac · 3" | "3 questions need you" | Open (opens Inbox) |
| Todos due | circle-check · "3 due today" | "Still open after 16:00" | Open (opens Todos, Today) |
