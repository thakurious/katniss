# Capabilities: everything a person can do, and how the voice assistant reaches it

The capability inventory of D40 (`docs/VOICE.md` §6), filled by the A17 capability audit (2026-11-27) from the code, not the
docs: `katnissd`'s dispatcher (`crates/katnissd/src/server.rs`), the Katniss extension (`crates/katniss/src/panel_*.rs`,
`panel_ext/`), the bar widget (`plugin/`), the `katniss` CLI (`crates/katniss/src/main.rs` and its command files), Katniss's
socket ops (`~/Projects/katniss-panel/crates/katniss-panel-proto/src/ops.rs` at `758d802`) and Katniss's built-in views (`ui/qml/Katniss/`,
`FEATURES.md`, `design/system/05-views-katniss-panel.md`). A16 Change with AI is installed from its branch but not merged; its rows
are marked "A16, unmerged".

Two levels:

- **Actions** (the tables below): one row per thing a person can do in a surface, with the op(s) behind it. Status:
  `voice-ready` (an MCP tool calls the op today and its arguments can be said), `op-only` (the op exists, no tool yet),
  `ui-only` (part of the action lives only in a view or the CLI: a V1 gap), `excluded` (with its reason, `docs/VOICE.md` §4).
- **The registry** (the last section, generated): one row per op of `katnissd` and of Katniss, from
  `crates/katniss-core/src/capabilities.rs`. Its coverage tests fail on an op with neither an entry nor an exclusion
  (`crates/katnissd/src/server.rs` `capability_coverage`, `katniss-core` `capabilities::tests`), and on an op named in the
  tables below that doesn't exist. `UPDATE_CAPABILITIES=1 cargo test -p katniss-core` rewrites the generated section.

Counts at the audit (2026-11-27; the registry's are kept current by its generated section, the action rows by hand):

| | Action rows | voice-ready | op-only | ui-only | excluded |
|---|---|---|---|---|---|
| Katniss (views, Island, bar widget, CLI) | 137 on `main` + 6 A16 | 57 + 1 A16 | 38 + 4 A16 | 20 | 22 + 1 A16 |
| Katniss (built-in views) | 62 | 0 | 45 | 6 | 11 |
| Registry, Katniss (77 ops; variants apart) | 88 | 49 | 27 | — | 12 |
| Registry, Katniss (85 ops; variants apart) | 87 | 0 | 49 | — | 38 |

Op names: plain for `katnissd` (`todo_status`), `katniss-panel.` for Katniss (`panel.timer_start`), `{…}` for one variant of an op
(`meeting_do{forget}`). The gap ids (G1…) point at §3.

## 1. Katniss

### Katniss: commands, search and Ask

| Surface | Action (as the person sees it) | Op (Katniss or Katniss) | Class | Undo | Speakable arguments | Example request | Status |
|---|---|---|---|---|---|---|---|
| Katniss · commands | Open a Katniss view (Ask, Todos, Jira sprint, Memory, Work log, Meetings, Katniss settings, Compose mail, Inbox) | `panel.panel_show` (G1 fixed) | local | close it | the view by name | "Open my todos" | op-only |
| Katniss · commands | Close the day | `day_close` | spend | — | a day in words | "Close the day" | op-only |
| Katniss · commands | Copy standup (the latest day that has one) | `days_list`, `panel.calc_copy` | local | — | none | "Copy my standup" | op-only |
| Katniss · search | From your work: rows in the main search | `search` | read | — | words | "Find my work on the Island" | voice-ready |
| Katniss · Ask | Ask (↵), Ask as a follow-up (Shift ↵), Ask again (Ctrl R) | `ask` | spend | — | the question | "Ask Katniss what we decided" | op-only |
| Katniss · Ask | Earlier questions and their answers | `ask_history` | read | — | how many | "What did I ask yesterday?" | op-only |
| Katniss · Ask / Answer | Copy the answer, Copy as Markdown with sources (Ctrl Shift C) | `panel.calc_copy` | local | — | none | "Copy that answer" | op-only |
| Katniss · Ask / Answer | Open source N (Ctrl 2–4), Open the first source | `entity_get`, `panel.open_url` (G2 fixed) | local | — | the source's number | "Open the second source" | op-only |

### Katniss: Memory, an item, search hits

| Surface | Action (as the person sees it) | Op (Katniss or Katniss) | Class | Undo | Speakable arguments | Example request | Status |
|---|---|---|---|---|---|---|---|
| Katniss · Memory | Chips All, Features, Sessions, PRs, Meetings; filter by title or project | `memory_list` | read | — | kind, words | "Show my recent sessions about Katniss" | voice-ready |
| Katniss · Memory | Chip Daybooks | `days_list` | read | — | how many | "Which days are closed?" | voice-ready |
| Katniss · Memory | More (the page rows) | `memory_list` | read | — | — | — | excluded: paging moves through a list (§4) |
| Katniss · Memory / item / hit | Read it (↵) | `entity_get` | read | — | the item, found by search | "Tell me about that session" | voice-ready |
| Katniss · Memory / item | A Daybook in full | `day_get` | read | — | a day in words | "Read me Friday's Daybook" | voice-ready |
| Katniss · Memory / item | A day's timeline | `day_timeline` | read | — | a day in words | "What did I do this morning, in order?" | op-only |
| Katniss · item | Copy the standup of a Daybook | `day_get`, `panel.calc_copy` | local | — | a day in words | "Copy Friday's standup" | op-only |
| Katniss · Memory / item / hit | Open in Obsidian | `entity_get`, `panel.open_url` (G2 fixed) | local | — | the item | "Open it in Obsidian" | op-only |
| Katniss · Memory / item / hit | Open the pull request, Open the commit on GitHub | `entity_get`, `panel.open_url` (G2 fixed) | local | — | the item | "Open that PR" | op-only |
| Katniss · Memory / item / hit | Copy Obsidian link (`obsidian_url` from the op, G3 fixed) | `entity_get`, `panel.calc_copy` | local | — | the item | "Copy the Obsidian link" | op-only |
| Katniss · Memory / item / hit | Copy the title, Copy the hash | `entity_get`, `panel.calc_copy` | local | — | the item | "Copy that commit's hash" | op-only |

### Katniss: Todos

| Surface | Action (as the person sees it) | Op (Katniss or Katniss) | Class | Undo | Speakable arguments | Example request | Status |
|---|---|---|---|---|---|---|---|
| Katniss · Todos | Chips Open, Waiting on, Done, Suggested, All; filter | `todo_list` | read | — | status, words, project | "How many tasks are waiting on someone?" | voice-ready |
| Katniss · Todos | A todo's detail | `todo_get` | read | — | the todo by its words | "What are the notes on the invoice task?" | voice-ready |
| Katniss · Todos | + a todo in the field (+ send invoice fri #project @person): the preview of the line | `todo_parse` | read | — | the line as said | "Add send the invoice on Friday" | op-only |
| Katniss · Todos | Add todo (↵ on the + line), New todo form → Add todo | `todo_add` | local | `todo_status` dropped | text, due in words, project, owner, Jira key | "Remind me to send the invoice on Friday" | voice-ready |
| Katniss · Todos | Mark done (↵) | `todo_status` | local | the previous status | the todo by its words | "Mark the authentication task done" | voice-ready |
| Katniss · Todos | Back to open (Ctrl 3), Add to my todos (a suggestion, ↵) | `todo_status` | local | the previous status | the todo | "Put the invoice task back on my list" | voice-ready |
| Katniss · Todos | Waiting on someone else (Ctrl 3), then whom (Edit) | `todo_status`, `todo_update` | local | the previous status and owner | the todo, the person | "I'm waiting on Jazer for the invoice" | voice-ready |
| Katniss · Todos | Drop it (Ctrl Delete) | `todo_status` | local | the previous status | the todo | "Drop the invoice todo" | voice-ready |
| Katniss · Todos | Snooze to tomorrow (Ctrl 1), to next week (Ctrl 2) | `todo_snooze` | local | the previous due date | the todo, the day in words | "Snooze that to next week" | voice-ready |
| Katniss · Todos | Edit (Ctrl E) → Save | `todo_update` | local | the previous values | the todo, the new values in words | "Move the invoice task to Monday" | voice-ready |
| Katniss · Todos | Start the timer (Ctrl T) | `time_start` | local | stop it, delete the entry | the todo | "Start the timer on the invoice task" | voice-ready |
| Katniss · Todos | Log time… (Ctrl L) → Log time | `time_add` | local | `time_delete` | the todo, the length in words, the day | "Log an hour and a half on the invoice task" | voice-ready |
| Katniss · Todos | Stop the timer form → Stop and save | `time_stop` | local | `time_delete` | what was done | "Stop the timer, I reviewed the PR" | voice-ready |
| Katniss · Todos | Undo in the toast (Ctrl Z) | `todo_status`, `todo_update`, `time_add` | local | — | none ("undo that") | "Undo that" | voice-ready |
| Katniss · Todos | Copy the text | `todo_get`, `panel.calc_copy` | local | — | the todo | "Copy the invoice task's text" | op-only |
| Katniss · Todos | Open the session (Ctrl ↵): the note it came from | `todo_get`, `panel.open_url` (G2 fixed) | local | — | the todo | "Open where that todo came from" | op-only |
| Katniss · Todos | Change with AI… (Shift ↵) → Propose (A16, unmerged) | `act_info`, `act_plan` | spend | — | the todo, the change in words | "Move this to Friday and log an hour on it" | op-only |
| Katniss · Todos | Make these N changes (↵ on the diff) (A16, unmerged) | `act_apply` | system | per change | — | "Yes, make them" | op-only |
| Katniss · Todos | Propose again (Ctrl R) (A16, unmerged) | `act_plan` | spend | — | the change in words | "Try again, but keep the due date" | op-only |
| Katniss · Todos | Throw the changes away (Ctrl Delete) (A16, unmerged) | `act_discard` | local | propose again | none | "Never mind" | op-only |
| Katniss · Todos | Copy the changes as text (A16, unmerged) | `panel.calc_copy` | local | — | none | "Copy the proposed changes" | op-only |
| Katniss · Todos | Linked work: commits and PRs on a todo (A16, unmerged) | `todo_get` | read | — | the todo | "Which commits are linked to the invoice task?" | voice-ready |

### Katniss: Jira sprint

| Surface | Action (as the person sees it) | Op (Katniss or Katniss) | Class | Undo | Speakable arguments | Example request | Status |
|---|---|---|---|---|---|---|---|
| Katniss · Jira | Chips All, To do, In progress, Done; filter by key, words, label, status or sprint | `jira_issues` | read | — | words, status, sprint, label | "Which Jira tasks are in progress?" | voice-ready |
| Katniss · Jira | An issue's detail | `jira_issue` | read | — | the key as said | "What's AD-12 about?" | voice-ready |
| Katniss · Jira | Chip Waiting to send | `pending_list` | read | — | none | "What's waiting for me to send?" | voice-ready |
| Katniss · Jira | Mark done, Drop it, Snooze, Waiting, Start the timer, Log time, Edit (a Jira issue's todo, as in Todos) | `todo_status`, `todo_snooze`, `todo_update`, `time_start`, `time_add` | local | as in Todos | the key or words | "Start the timer on AD-12" | voice-ready |
| Katniss · Jira | Edit in Jira… (Ctrl 4) → Prepare the change | `jira_issue_edit` | outside | discard the preview | the key, fields in words | "Set AD-12 to three points" | voice-ready |
| Katniss · Jira | Move to another status… (Ctrl 5) → Prepare the move | `jira_options`, `jira_move` | outside | discard the preview | the key, the status by name | "Move AD-12 to in progress" | voice-ready |
| Katniss · Jira | Comment… (Ctrl 6) → Prepare the comment | `jira_comment` | outside | discard the preview | the key, the text | "Comment on AD-12 that the fix is on staging" | voice-ready |
| Katniss · Jira | Open in Jira (Ctrl 7) | `jira_issue`, `panel.open_url` (G2 fixed) | local | — | the key | "Open AD-12 in Jira" | op-only |
| Katniss · Jira / Compose mail | Waiting to send: Send (↵) | `pending_confirm` | system | — | the preview by what it is | "Send it" | op-only |
| Katniss · Jira / Compose mail | Waiting to send: Discard (Ctrl Delete) | `pending_discard` | system | — | the preview by what it is | "Throw that preview away" | op-only |

### Katniss: Work log

| Surface | Action (as the person sees it) | Op (Katniss or Katniss) | Class | Undo | Speakable arguments | Example request | Status |
|---|---|---|---|---|---|---|---|
| Katniss · Work log | Chips Today, Yesterday, This week; Pick a day… (date accessory, ext-ui-4) | `time_day` | read | — | a day or range in words | "How much did I log yesterday?" | voice-ready |
| Katniss · Work log | Filter by todo or note (G4 fixed) | `time_day` | read | — | words | "How long did I spend on reviews this week?" | voice-ready |
| Katniss · Work log | Stop the timer (↵ on the running row) | `time_stop` | local | `time_delete` | none | "Stop the timer" | voice-ready |
| Katniss · Work log | Edit (↵) → Save | `time_update` | local | the previous values | the entry by todo and day, new values | "Make that entry two hours" | voice-ready |
| Katniss · Work log | Delete (Ctrl Delete) | `time_delete` | local | `time_add` the same entry | the entry by todo and day | "Delete the last time entry" | voice-ready |

### Katniss: Meetings, a meeting, its review

| Surface | Action (as the person sees it) | Op (Katniss or Katniss) | Class | Undo | Speakable arguments | Example request | Status |
|---|---|---|---|---|---|---|---|
| Katniss · Meetings | The list | `meeting_list` | read | — | how many | "Which calls did I record?" | voice-ready |
| Katniss · Meetings | Chips In progress, Stopped; filter by title or person (G4 fixed) | `meeting_list` | read | — | state, words, a person | "Which meetings failed?" | voice-ready |
| Katniss · Meetings / Meeting | Read the notes (↵), the transcript | `meeting_get` | read | — | the meeting by title or day | "What did we decide in this morning's call?" | voice-ready |
| Katniss · Meetings / Meeting | Open the notes in Obsidian (Ctrl ↵) | `meeting_get`, `panel.open_url` (G2 fixed) | local | — | the meeting | "Open the call's notes" | op-only |
| Katniss · Meetings / Meeting | Copy the summary (the notes without the transcript) | `meeting_get`, `panel.calc_copy` | local | — | the meeting | "Copy the planning call's summary" | op-only |
| Katniss · Meetings | Try again (↵ on a stopped one) | `meeting_do{retry}` | local | — | the meeting | "Try the failed meeting again" | op-only |
| Katniss · Meetings | Transcribe now, even on battery | `meeting_do{retry_now}` | local | — | the meeting | "Transcribe it now, even on battery" | op-only |
| Katniss · Meetings / Meeting | Write the notes again (Ctrl 2) | `meeting_do{resummarize}` | spend | — | the meeting | "Write the notes of that call again" | op-only |
| Katniss · Meetings | Delete the recording, keep the notes (Ctrl 3, asks first) | `meeting_do{delete_audio}` | system | — | the meeting | "Delete the audio of that call" | op-only |
| Katniss · Meetings | Forget this meeting (Ctrl Delete, asks first) | `meeting_do{forget}` | system | — | the meeting | "Forget the test call" | op-only |
| Katniss · Meetings / Meeting | Edit names, note and tasks (Ctrl E): opens the review | none (the view's own state) | — | — | — | — | excluded: moving into a sub-view; its actions are the rows below (§4) |
| Katniss · review | Add names and a note → Save (who was there, title, note) | `meeting_do{details}` | local | the previous names and note | the meeting, names as said | "Jazer and Pia were in the planning call" | op-only |
| Katniss · review | The note prefilled with a short summary; "What Speaker N said" excerpts (G5 fixed: `note_suggestion`, `excerpt`) | `meeting_get` | read | — | the meeting, the voice's number | "What did speaker two say?" | voice-ready |
| Katniss · review | Name a voice → Save | `meeting_do{speaker}` | local | the previous name | the meeting, the voice, the name | "Speaker two was Jazer" | op-only |
| Katniss · review | A task: Add to my todos (↵), Edit first (Ctrl E), Not a todo: dismiss | `todo_status`, `todo_update` | local | the previous status | the task by its words | "Add the deploy task from that call" | voice-ready |
| Katniss · review | Add them all (Ctrl 2) | `meeting_do{add_all}` | local | drop each one | the meeting | "Add all the tasks from the planning call" | op-only |
| Katniss · review | Discard them all (Ctrl 3) | `meeting_do{drop_all}` | local | accept each one | the meeting | "None of those tasks are mine" | op-only |
| Katniss · review | Done reviewing | `meeting_do{finish_review}` | local | none yet | the meeting | "I'm done reviewing that call" | op-only |
| Katniss · review | Open in Obsidian | `meeting_get`, `panel.open_url` (G2 fixed) | local | — | the meeting | "Open its note" | op-only |
| CLI | katniss meeting diarize | `meeting_do{diarize}` | local | — | the meeting | "Split the voices of that call again" | op-only |

### Katniss: Inbox

| Surface | Action (as the person sees it) | Op (Katniss or Katniss) | Class | Undo | Speakable arguments | Example request | Status |
|---|---|---|---|---|---|---|---|
| Katniss · Inbox | Chips Open, Resolved; an item's detail | `inbox_list` | read | — | open or resolved | "Anything in my inbox?" | voice-ready |
| Katniss · Inbox | Filter (G4 fixed) | `inbox_list` | read | — | words | "Any inbox item about Jira?" | voice-ready |
| Katniss · Inbox | Answer an item: Yes, file it there; Make it a new feature; Skip; Keep my edits; Regenerate it; Send it; Throw it away; a dead job's answers | `inbox_resolve` | system | — | the item, the answer's words | "File it under the existing feature" | op-only |

### Katniss: Katniss settings

| Surface | Action (as the person sees it) | Op (Katniss or Katniss) | Class | Undo | Speakable arguments | Example request | Status |
|---|---|---|---|---|---|---|---|
| Katniss · settings | Chips Agents, Integrations, Follow, Meetings and time; read a setting and where its value comes from | `settings_list` | read | — | the setting by name | "Are agents allowed to change my todos?" | op-only |
| Katniss · settings | Chip Usage: calls per day, five-hour use, failures | `usage` | read | — | days | "How much of my Claude limit have I used?" | voice-ready |
| Katniss · settings | Change (↵) → Save; Back to config.toml (Ctrl Delete) | `settings_set` | system | the previous value | the setting and value in words | "Turn off agent writes" | op-only |
| Katniss · settings | Test this agent (Ctrl T, one model call) | `agent_test` | spend | — | primary or backup | "Check that the backup agent works" | op-only |
| Katniss · settings | An integration: Read now (Ctrl R) | `integration_sync` | local | — | jira, slack or gmail | "Refresh Jira" | op-only |
| Katniss · settings | Sign in to Google; Sign in again, allowing compose (Ctrl G) | `gmail_connect` | system | — | with or without compose | "Connect Gmail" | op-only |
| Katniss · settings | Forget what was read (Ctrl Delete, asks first) | `integration_purge` | system | — | jira, slack or gmail | "Forget everything from Slack" | op-only |
| Katniss · settings | Follow chip: what could be followed | `integration_options` | read | — | slack or gmail | "Which Slack channels could you follow?" | op-only |
| Katniss · settings | Follow chip: Follow / unfollow a channel, person or label (↵) | `integration_select` | system | follow or unfollow again | the channel, person or label by name | "Follow the design channel" | op-only |
| Katniss · settings | Filter settings | `settings_list` | read | — | the setting's words | "Which settings are about Slack?" | op-only |

### Katniss: Compose mail

| Surface | Action (as the person sees it) | Op (Katniss or Katniss) | Class | Undo | Speakable arguments | Example request | Status |
|---|---|---|---|---|---|---|---|
| Katniss · mail | Chip Write: recent mail and who the person writes to | `mail_list` | read | — | how many | "Which mails should I answer?" | voice-ready |
| Katniss · mail | Filter recent mail | `mail_search` | read | — | words, a sender | "Find the bank's mail about the invoice" | voice-ready |
| Katniss · mail | New mail → Show the preview | `mail_compose` | outside | discard the preview | recipients, subject, the message | "Draft a mail to Asha about the demo" | voice-ready |
| Katniss · mail | Reply… (↵) → Show the preview | `mail_compose` | outside | discard the preview | the mail it answers, the message | "Reply to the bank that I'll send it Monday" | voice-ready |
| Katniss · mail | Open in Gmail (Ctrl 1) | `mail_list`, `panel.open_url` (G2 fixed) | local | — | the mail | "Open that mail in Gmail" | op-only |
| Katniss · mail | Chip Waiting to send; Send; Discard | `pending_list`, `pending_confirm`, `pending_discard` | system | — | the preview by what it is | "Send the reply" | op-only |

### Island (Katniss's activities in Katniss's Island)

| Surface | Action (as the person sees it) | Op (Katniss or Katniss) | Class | Undo | Speakable arguments | Example request | Status |
|---|---|---|---|---|---|---|---|
| Island · recording | Stop | `meeting_stop` | local | `meeting_resume` | none | "Stop recording" | voice-ready |
| Island · recording | Mark moment | `meeting_mark` | local | — | none | "Mark this moment" | voice-ready |
| Island · recording | Discard → "Discard this recording?" Discard / Keep | `meeting_stop{discard}` | system | — | none | "Throw this recording away" | voice-ready |
| Island · stopped for silence | Undo (carry on in the same meeting) | `meeting_resume` | local | `meeting_stop` | none | "Keep recording, I'm still on the call" | voice-ready |
| Island · "A call looks to be on" | (no button; says a call is on) | `meeting_live` | read | — | none | "Am I recording?" | voice-ready |
| Island · timer | Stop (the todo timer) | `time_stop` | local | `time_delete` | none | "Stop the timer" | voice-ready |
| Island · Inbox badge, "N due today", "Notes ready to review" | Open (opens the Inbox, Todos or the review) | `panel.panel_show` (G1 fixed) | local | — | the view | "Show me what's due today" | op-only |

### Bar widget (`plugin/io.github.thakurious.katniss-bar`)

| Surface | Action (as the person sees it) | Op (Katniss or Katniss) | Class | Undo | Speakable arguments | Example request | Status |
|---|---|---|---|---|---|---|---|
| Bar widget | Left click: record a call | `meeting_start` | local | `meeting_stop{discard}` | none | "Record this call" | voice-ready |
| Bar widget | Left click while recording: stop | `meeting_stop` | local | `meeting_resume` | none | "Stop recording" | voice-ready |
| Bar widget | Left click after a stop for silence: carry on | `meeting_resume` | local | `meeting_stop` | none | "Carry on recording" | voice-ready |
| Bar widget | Middle click twice: discard the recording | `meeting_stop{discard}` | system | — | none | "Discard the recording" | voice-ready |
| Bar widget | Right click: open Meetings in Katniss | `panel.panel_show` (G1 fixed) | local | — | none | "Show my meetings" | op-only |
| Bar widget | Click while Katniss is down: start it | none (systemctl) | system | — | — | — | excluded: the assistant runs inside katnissd |
| Bar widget | State, level meters, tooltip (drawn from the `subscribe` stream) | `meeting_live` | read | — | none | "Is the call being recorded?" | voice-ready |

### CLI (`katniss …`)

| Surface | Action (as the person sees it) | Op (Katniss or Katniss) | Class | Undo | Speakable arguments | Example request | Status |
|---|---|---|---|---|---|---|---|
| CLI | katniss status | `status` | read | — | none | "Is Katniss working?" | voice-ready |
| CLI | katniss doctor (G6 fixed) | `doctor` | read | — | none | "Is anything broken in Katniss?" | voice-ready |
| CLI | katniss todo add / list | `todo_add`, `todo_list` | local | `todo_status` dropped | as in Todos | "Add a task to call the bank" | voice-ready |
| CLI | katniss todo done / reopen / wait / drop / snooze / edit | `todo_status`, `todo_snooze`, `todo_update` | local | the previous values | as in Todos | "Mark the bank task done" | voice-ready |
| CLI | katniss time start / stop / add / log / edit / delete | `time_start`, `time_stop`, `time_add`, `time_day`, `time_update`, `time_delete` | local | as in Work log | as in Work log | "Log 45 minutes on the bank task" | voice-ready |
| CLI | katniss time status | `time_running` | read | — | none | "What am I timing?" | voice-ready |
| CLI | katniss meeting start / stop / discard / mark / status / list / show | `meeting_start`, `meeting_stop`, `meeting_stop{discard}`, `meeting_mark`, `meeting_live`, `meeting_list`, `meeting_get` | local | as on the Island | the meeting by title or day | "Show me yesterday's call" | voice-ready |
| CLI | katniss meeting resume | `meeting_resume` | local | `meeting_stop` | none | "Carry on recording" | voice-ready |
| CLI | katniss meeting retry [--now] / resummarize / delete-audio / forget | `meeting_do{retry}`, `meeting_do{retry_now}`, `meeting_do{resummarize}`, `meeting_do{delete_audio}`, `meeting_do{forget}` | system | — | the meeting | "Forget the test call" | op-only |
| CLI | katniss projects list | `projects_list` | read | — | none | "Which projects do you know?" | voice-ready |
| CLI | katniss projects rename / exclude | `projects_rename`, `projects_exclude` | local | rename back, include again | the project by name | "Stop tracking the scratch project" | op-only |
| CLI | katniss day close | `day_close` | spend | — | a day in words | "Close the day" | op-only |
| CLI | katniss day list, katniss standup | `days_list` | read | — | a day | "What was my last standup?" | voice-ready |
| CLI | katniss features (reads the database so it works while katnissd is down; the op gives the same) | `features_list` | read | — | project, status | "What's active in katniss?" | voice-ready |
| CLI | katniss search (works while katnissd is down, A3.5; the op gives the same) | `search` | read | — | words, project, days | "Search my work for redaction" | voice-ready |
| CLI | katniss usage (G7 fixed: the shared report) | `usage` | read | — | days | "How many model calls did Katniss make this week?" | voice-ready |
| CLI | katniss jobs list / retry / cancel | `jobs_list`, `jobs_retry`, `jobs_cancel` | local | cancel or retry | the job by kind | "Retry the failed job" | op-only |
| CLI | katniss backfill --status | `backfill_status` | read | — | none | "Is the backfill done?" | op-only |
| CLI | katniss backfill (and --dry-run, which estimates in the CLI) | `backfill_start` | spend | — | how many days | "Import the last month" | op-only |
| CLI | katniss integrations status | `integrations_status` | read | — | none | "Is Slack connected?" | voice-ready |
| CLI | katniss integrations sync | `integration_sync` | local | — | which | "Refresh Gmail" | op-only |
| CLI | katniss integrations purge | `integration_purge` | system | — | which | "Forget everything from Gmail" | op-only |
| CLI | katniss pending list | `pending_list` | read | — | none | "What's waiting to send?" | voice-ready |
| CLI | katniss pending confirm / discard | `pending_confirm`, `pending_discard` | system | — | the preview | "Send the AD-12 comment" | op-only |
| CLI | katniss mail compose | `mail_compose` | outside | discard the preview | as in Compose mail | "Mail Asha the notes" | voice-ready |
| CLI | katniss gmail connect | `gmail_connect` | system | — | with or without compose | "Connect Gmail" | op-only |
| CLI | katniss jira comment | `jira_comment` | outside | discard the preview | the key, the text | "Comment on AD-12" | voice-ready |
| CLI | katniss settings list | `settings_list` | read | — | none | "What's my primary agent?" | op-only |
| CLI | katniss settings set / reset | `settings_set` | system | the previous value | the setting and value | "Make opencode the primary agent" | op-only |
| CLI | katniss settings test | `agent_test` | spend | — | primary or backup | "Test the primary agent" | op-only |
| CLI | katniss ask | `ask` | spend | — | the question | "Ask Katniss about the retry decision" | op-only |
| CLI | katniss config check (the doctor's first check) | `doctor` | read | — | none | "Is my Katniss config valid?" | voice-ready |
| CLI | katniss config path; katniss setup katniss-panel / mcp / keys | none | system | — | — | — | excluded: one-time setup at a terminal that edits live config after asking (CLAUDE.md) |
| CLI | katniss mcp, katniss mcp tools, katniss panel-ext | none | — | — | — | — | excluded: processes other programs start, not actions |
| CLI | katniss assistant "…" (A17.3) | `assistant_turn` | — | — | the request in words | "What's on my plate today?" | excluded: the person talking to her is the conversation itself |
| CLI | katniss assistant: pick a choice, yes / no to a preview | `assistant_answer` | — | — | a number, the choice's words, yes or no | "The second one", "Yes, send it" | excluded: only the person answers her (D31) |
| CLI | katniss assistant: undo what she just did | `assistant_undo` | local | — | none | "Undo that" (fast path, no model) | excluded: the person's Undo on her turn |
| CLI | (her conversations, kept a week) | `assistant_list`, `assistant_get` | read | — | how many days | "What did I ask you yesterday?" | op-only |
| CLI | katniss assistant stats: how she has sounded (repetition, acknowledgements, timings, model requests) | `assistant_stats` | read | — | how many days back | "How repetitive have you been this week?" | op-only |
| Ears | the talk key going up (her timings start there; the key-up sound) | `assistant_released` | — | — | none | — | excluded: the talk key going up, not an action she takes |
| CLI | katniss assistant eval / judge (D49: the live evaluation and its judge) | — (CLI only: a temporary daemon and the model CLI) | spend | — | — | — | excluded: a developer's measurement run, opt-in, never by voice |

## 2. Katniss

Katniss's own views and keys (`design/system/05-views-katniss-panel.md`, `FEATURES.md`, the QML). None is reachable by voice yet: the
assistant that would call them through Katniss's `katniss-panel-link` client (D35) is A17.3, so every row with an op is `op-only`.

| Surface | Action (as the person sees it) | Op (Katniss or Katniss) | Class | Undo | Speakable arguments | Example request | Status |
|---|---|---|---|---|---|---|---|
| Katniss · panel | Open the panel, or a view (Super D, `omarchy-shell katniss-panel clipboard`, `… desk timers`) | `panel.panel_show` (G1 fixed) | local | close it | the view by name | "Open the clipboard history" | op-only |
| Katniss · search | Search files (scopes All, Files, Images, Screenshots, Documents, Media, Code) | `panel.search` | read | — | words, a kind | "Find the screenshot of the payment error" | op-only |
| Katniss · search | A hit's preview | `panel.preview` | read | — | the hit | "What does that PDF say about the due date?" | op-only |
| Katniss · search | Open at the place that matched (↵) | `panel.open` | local | — | the hit ("the second one") | "Open it" | op-only |
| Katniss · search | Reveal in Files (Ctrl ↵) | `panel.reveal` | local | — | the hit | "Show me where it is" | op-only |
| Katniss · search | Quick Look (Ctrl Y) | `panel.quick_look` | local | — | the hit | "Show it bigger" | op-only |
| Katniss · search | Copy path (Ctrl C) | `panel.copy_path` | local | — | the hit | "Copy that file" | op-only |
| Katniss · search | Search the web (no results) | none | local | — | words | "Search the web for that error" | excluded: not built in Katniss (in the design only) |
| Katniss · search | Weaker matches (fold), Tab between scopes | `panel.search` | read | — | — | — | excluded: moving through a list (§4) |
| Katniss · search | Applications: find and launch (↵), desktop actions (Ctrl K) | `panel.apps_query`, `panel.app_launch` | local | — | the app by name | "Open Firefox" | op-only |
| Katniss · search | Hide from the launcher | `panel.app_hide` | local | show it again | the app | "Hide the Avahi browser" | op-only |
| Katniss · search | Pin to Home (Ctrl Shift P), reorder pins (Ctrl Shift ↑/↓) | `panel.home_pin` | local | the previous pin | the app or command | "Pin Obsidian to Home" | op-only |
| Katniss · search | Home: pinned, running timers, recent | `panel.home_get`, `panel.timer_list` | read | — | none | "What's pinned?" | op-only |
| Katniss · search | Typed timer ("Start Timer · 25:00 tea") | `panel.timer_parse`, `panel.timer_start` | local | `panel.timer_cancel` | the length and label | "Set a 25 minute tea timer" | op-only |
| Katniss · search | Snippet keyword (;sig) → paste | `panel.snippet_query`, `panel.snippet_paste` | local | — | the snippet by name | "Paste my signature" | op-only |
| Katniss · calculator | The card: copy (↵), paste (Ctrl ↵), copy expression and result (Shift ↵) | `panel.calc`, `panel.calc_copy` | local | — | the expression as said | "What's 200 plus 15 percent? Copy it" | op-only |
| Katniss · calculator | History | `panel.calc_history` | read | — | none | "What did I calculate last?" | op-only |
| Katniss · clipboard | Scopes All, Text, Images, Files, Links, Colors; search; an entry's detail | `panel.clip_query`, `panel.clip_get` | read | — | words, kind, source app | "What was the link I copied from GitHub?" | op-only |
| Katniss · clipboard | Paste (↵), Copy (Ctrl ↵), Paste as plain text (Shift ↵) | `panel.clip_paste` | local | — | the entry | "Paste what I copied before lunch" | op-only |
| Katniss · clipboard | Copy one color format (HEX, RGB, HSL) | `panel.calc_copy` | local | — | the entry, the format | "Copy that color as RGB" | op-only |
| Katniss · clipboard | Pin (Ctrl Shift P) | `panel.clip_pin` | local | unpin | the entry | "Pin the staging URL" | op-only |
| Katniss · clipboard | Remove (Ctrl Delete) | `panel.clip_delete` | system | — | the entry | "Delete that from the history" | op-only |
| Katniss · clipboard | Save as snippet (Ctrl K) | `panel.snippet_save` | local | `panel.snippet_delete` | the entry, a name | "Save that as a snippet called address" | op-only |
| Katniss · clipboard | Open a link | `panel.clip_get`, `panel.open_url` (G10 fixed) | local | — | the entry | "Open the link I copied" | op-only |
| Katniss · clipboard | Clear, Pause capturing (Ctrl K), Import Omarchy's history | `panel.clip_clear`, `panel.clip_pause`, `panel.clip_import` | system | resume, delete the imported | how long | "Stop recording my clipboard for ten minutes" | op-only |
| Katniss · snippets | The list, a snippet's text | `panel.snippet_query`, `panel.snippet_get` | read | — | the name or keyword | "What does my signature snippet say?" | op-only |
| Katniss · snippets | Paste (↵), Copy (Ctrl ↵), fill {argument} blanks | `panel.snippet_paste` | local | — | the snippet, the blanks' values | "Paste the meeting link for Thursday" | op-only |
| Katniss · snippets | New (Ctrl N), Edit (Ctrl E), Duplicate (Ctrl D) | `panel.snippet_save` | local | delete it, or the previous text | name, keyword, text | "Save a snippet called home address" | op-only |
| Katniss · snippets | Delete (Ctrl Delete) | `panel.snippet_delete` | system | — | the snippet | "Delete the old signature" | op-only |
| Katniss · snippets | Export to ~/katniss-panel-snippets.json, Import Raycast's | `panel.snippet_export`, `panel.snippet_import` | local | delete the imported ones | the file | "Export my snippets" | op-only |
| Katniss · timers | Start (presets 1–60 min, a typed length or time) | `panel.timer_start` | local | `panel.timer_cancel` | the length or end time, a label | "Remind me at half past three" | op-only |
| Katniss · timers | Running list, the countdown | `panel.timer_list` | read | — | the timer by label | "How long is left on the tea timer?" | op-only |
| Katniss · timers | Pause / Resume (↵) | `panel.timer_pause`, `panel.timer_resume` | local | the other one | the timer by label | "Pause the tea timer" | op-only |
| Katniss · timers | +1 min (Ctrl 1), +5 min (Ctrl 2) | `panel.timer_add` | local | none (Katniss can't take time off) | the timer, minutes | "Five more minutes" | op-only |
| Katniss · timers | Cancel (Ctrl Delete) | `panel.timer_cancel` | local | start it again with the time left | the timer | "Cancel the tea timer" | op-only |
| Katniss · timers / Island | A finished timer: +5 min, Dismiss | `panel.island_action`, `panel.island_dismiss` | local | — | the timer | "Dismiss the timer" | op-only |
| Katniss · processes | Apps or processes by CPU, GPU, memory, disk (Tab, Ctrl G) | `panel.proc_subscribe` | read | — | sort in words | "What's using all the CPU?" | op-only |
| Katniss · processes | A process's detail | `panel.proc_list`, `panel.proc_detail` | read | — | the process by name (G8 fixed) | "How much memory is Firefox using?" | op-only |
| Katniss · processes | End… (↵, ↵ again), Force quit (Ctrl K) | `panel.proc_list`, `panel.proc_kill` | system | — | the process by name (G8 fixed) | "Quit Chrome" | op-only |
| Katniss · processes | Copy PID | `panel.calc_copy` | local | — | the process | "Copy Firefox's PID" | op-only |
| Katniss · processes | Open btop (Ctrl K) | `panel.app_launch` (G10 fixed: btop's desktop entry) | local | — | none | "Open btop" | op-only |
| Katniss · system commands | Toggles (Night Light, Keep Awake, Do Not Disturb, Hide Bar, Touchpad, Suspend in Menu) and their state | `panel.system_commands`, `panel.system_run{look}` | local | toggle it again | the toggle by name | "Turn on Night Light" | op-only |
| Katniss · system commands | Restart Wi-Fi, Bluetooth, Audio, Shell; Next Background | `panel.system_run{look}` | local | — | the command by name | "Restart the Wi-Fi" | op-only |
| Katniss · system commands | Lock Screen, Sleep, Log Out, Restart, Shut Down (the last three ↵ twice) | `panel.system_run{session}` | system | — | the command by name | "Shut down the laptop" | op-only |
| Katniss · Themes | Apply a theme (grid) | `panel.system_commands`, `panel.system_run{look}` | local | the previous theme | the theme by name | "Switch to Tokyo Night" | op-only |
| Katniss · Omarchy menu, Omarchy commands | Run a menu item or an omarchy-* script (installs, removals, updates) | `panel.system_commands`, `panel.system_run{omarchy}` | system | — | the item by name | "Update the system" | op-only |
| Katniss · system commands | Pause / Resume Indexing | `panel.pause`, `panel.resume` | local | the other one | none | "Pause indexing" | op-only |
| Katniss · system commands | Pause / Resume Clipboard History | `panel.clip_pause` | local | the other one | how long | "Pause the clipboard history" | op-only |
| Katniss · Lock keyboard | Lock for 15 s … 30 min (or a typed length) | `panel.keyboard_lock` (G9 fixed) | system | Unlock on the Island | the length in words | "Lock the keyboard for a minute, I'm cleaning it" | op-only |
| Katniss · Lock keyboard / Island | Unlock | `panel.island_action` | local | — | none | "Unlock the keyboard" | op-only |
| Katniss · Extensions | The list with states | `panel.ext_list` | read | — | none | "Is the Katniss extension running?" | op-only |
| Katniss · Extensions | Restart (Ctrl R) | `panel.ext_restart` | local | — | the extension | "Restart Katniss's extension" | op-only |
| Katniss · Extensions | Turn on / off (↵) | `panel.config_set` | system | turn it back | the extension | "Turn the Katniss extension off" | op-only |
| Katniss · Island | Any activity's buttons; what is on it | `panel.island_action`, `panel.island_list` | local | the button's opposite | the activity and button | "What's on the Island?" | op-only |
| Katniss · settings | Folders, code, launcher, clipboard limits and excluded apps, index speed, timer sound, pop to root, reduce motion, panel background | `panel.config_get`, `panel.config_set` | system | the previous value | the setting and value in words | "Add my Work folder to Katniss" | op-only |
| Katniss · settings | The shortcut (hotkey recorder) | `panel.set_hotkey` | system | the previous keys | the keys in words | "Make Katniss's shortcut super space" | op-only |
| Katniss · settings | Start Katniss at login | `panel.autostart_get`, `panel.autostart_set` (G11 fixed) | system | turn it back | on or off | "Start Katniss when I log in" | op-only |
| Katniss · settings | Model status, download; health checks; index status | `panel.model_status`, `panel.doctor`, `panel.status` | read | — | none | "Is Katniss healthy?" | op-only |
| Katniss · settings | Download the model, clear the index | `panel.model_download` | system | — | start or cancel | "Download the search model" | op-only |
| Katniss · settings | Open the index or models folder | `panel.open` (G10 fixed) | local | — | — | "Open Katniss's index folder" | op-only |
| Katniss · onboarding | Welcome, folders (with estimates), code, shortcut, ready | `panel.estimate`, `panel.config_set` | system | — | folders by name | "How long would indexing my Downloads take?" | op-only |
| Katniss · Quick Look | Previous / next result, close | none | — | — | — | — | excluded: moving through a window's list (§4) |

## 3. Gaps, and how each was closed (D41: "fix everything", 2026-11-27)

The audit's gaps, all closed in the same branch (Katniss `a17-capabilities`; Katniss `scriptable-ops`, not merged). Sizes were
S unless said. What stays `op-only` waits only for the assistant's connection (A17.3), which calls every registry entry.

### 3.1 ui-only (logic that lived only in a view, the bar widget or the CLI)

| Id | Gap | Closed by |
|---|---|---|
| G1 | Showing a view (Katniss's views, the Island's Open buttons, the bar's right click, the panel itself) had no op: shell IPC only | Katniss `panel_show {view? \| ext+view_id, params?, query?}` (event to the panels; Panel.qml opens the view) |
| G2 | Opening a link or note (Obsidian, PR, commit, Jira, Gmail, a todo's source, an Ask source): the extension ran `xdg-open` | Katniss `open_url {url}` (http, https, mailto, obsidian only), fed by the URL or `obsidian_url` the read ops return |
| G3 | Copy Obsidian link built the URL in the view | `obsidian_url` in `entity_get`, `meeting_get`, `day_get` (`katniss_core::paths::obsidian_url`); the extension uses it |
| G4 | Filters only in views: Work log, Meetings' chips, Inbox | `text` on `time_day` and `inbox_list`; `state` and `text` (and `counts`) on `meeting_list`; the views and MCP tools use them |
| G5 | The meeting review's prefilled note and "What Speaker N said" were computed in `panel_meetings.rs` | `meeting_get` returns `note_suggestion` and each voice's `excerpt` (`katniss_core::meeting_text`); the forms only show them |
| G6 | `katniss doctor` only in the CLI (M) | op `doctor` (runs the CLI's checks from outside the daemon, `{checks, failed, warnings, said}`); MCP `health_check` |
| G7 | CLI `usage` read the database itself | op `usage` over `katniss_llm::report` (the CLI prints the same report); MCP `usage_report`. `katniss search` and `katniss features` keep their offline path by design (A3.5: they work while katnissd is down); their ops `search` and `features_list` give the same |
| G8 | Processes by name: only a stream | Katniss `proc_list {text, sort, group, limit}` |
| G9 | Lock keyboard ran the `katniss-panel keyboard lock` CLI from QML | Katniss `keyboard_lock {seconds}`, `keyboard_unlock`, `keyboard_status` (the CLI's own safety, unchanged); KeyLockView sends the op |
| G10 | Small QML actions: open a copied link, Open btop, open the index or models folder | `open_url`; `app_launch {app_id: "btop"}`; `open {path}`. "Search the web" isn't built in Katniss (design only) |
| G11 | Start Katniss at login ran the `katniss-panel autostart` CLI from QML (found while fixing) | Katniss `autostart_get`, `autostart_set {on}`; Settings uses them |

### 3.2 op-only

| Id | Was | Closed by |
|---|---|---|
| O1 | `meeting_resume` had no tool | MCP `resume_recording` |
| O2 | `current_timer` read `time_day` | `current_timer` → `time_running {peek: true}` (leaves the idle-stop notice for the screen) |
| O3–O8 | Meeting actions, deletes, spend ops, reads, project/job/sync ops, A16's ops | Registry entries with class and undo (and D41's former person-only ops as `system`/`spend`); they become tools on the assistant's connection (A17.3), which the registry generates. A16's entries come with its merge (the coverage test asks for them) |
| O9 | Everything op-only had no way in for her (A17.3, 2026-11-28) | `katniss mcp --scope assistant`: the agents' tools plus one generated tool per capability no agent tool reaches (170 tools, ≈ 14 k tokens, before Slack and Jira's), so for her every row here is reachable; "op-only" in §4 still means "no agent tool" |

### 3.3 Across the board

- **V8 `said`:** every successful reply now carries one (`katnissd/src/said.rs`, added by the dispatcher; an op that knows better
  sets its own, as `inbox_resolve`, `doctor`, `usage`, `resolve`); a test runs every capability through it and refuses ids, links
  and markdown in the sentence.
- **V3 `resolve`:** op `resolve {text, kinds?, limit?}` (`katniss_core::resolve`): todos of every state, Jira issues (a spoken key
  like "AD 12" too), people, followed Slack channels and people, projects, features, meetings, ranked with why; names also match by
  sound (Soundex), so "Jusar" finds Jazer. MCP `find_by_name`.
- **V5 confirmation in the daemon:** built. A connection whose `hello` says `scope: "assistant"` may call every registry entry
  (`katnissd/src/assistant.rs`): Katniss's ops directly, Katniss's through `panel_call {op, params}`. Reads, local changes and
  `outside` previews run (a preview waits in the Inbox anyway); `system` and `spend` calls are held and come back as
  `{held, question, said}`; the person answers with `confirm_answer {held, yes}` (once only, 5 minutes), which an assistant
  connection may not send; `confirm_list` shows what waits. Anything without an entry is refused with its EXCLUDED reason. Katniss's
  `system_run` is split by command: toggles and looks run, the session (lock, sleep, restart, shut down) and Omarchy's scripts are
  held. The UI's own delete confirmations stay in the UI.
- **Parameters:** every capability has a typed parameter spec (`capabilities::PARAMS`, `schema()`), the JSON Schema the
  assistant's tools will take; a test checks that every call the real MCP tools send fits it.
- **V10 steps:** only Ask streams; `day_close`, `meeting_do{resummarize}` and `integration_sync` stream nothing yet (with A17.3's
  `step` events).

## 4. Registry (generated from `crates/katniss-core/src/capabilities.rs`)

<!-- registry:start -->
### Katniss (`katnissd`): 54 voice-ready, 178 op-only, 45 excluded

| Op | Class | Undo | Speakable arguments | MCP tools | Example request | Status |
|---|---|---|---|---|---|---|
| `status` | read | — | none | `status` | "Is Katniss working?" | voice-ready |
| `integrations_status` | read | — | none | `status` | "Is Jira connected?" | voice-ready |
| `jobs_list` | read | — | states in words (failed, queued) | none | "Did any job fail today?" | op-only |
| `jobs_retry` | local | jobs_cancel while it is still queued | the job, from jobs_list (described by its kind and when it failed) | none | "Try the failed summary job again." | op-only |
| `jobs_cancel` | local | jobs_retry | the job, from jobs_list | none | "Cancel the queued backfill job." | op-only |
| `backfill_status` | read | — | none | none | "Is the backfill finished?" | op-only |
| `day_close` | spend | — | a day in words (today, yesterday, fri, -3d) or YYYY-MM-DD | none | "Close the day." | op-only |
| `days_list` | read | — | how many days | `list_days` | "Which days are closed?" | voice-ready |
| `day_get` | read | — | a day in words (today, yesterday, fri, -3d) or YYYY-MM-DD | `get_day` | "What did I do yesterday?" | voice-ready |
| `day_timeline` | read | — | a day in words (today, yesterday, fri, -3d) or YYYY-MM-DD | none | "What did I do this morning, in order?" | op-only |
| `projects_list` | read | — | none | `list_projects` | "Which projects do you know?" | voice-ready |
| `projects_rename` | local | projects_rename back to the previous name | the project by name, the new name | none | "Rename the acme platform project to Platform." | op-only |
| `projects_exclude` | local | projects_exclude with include, or the other way round | the project by name | none | "Stop tracking the scratch project." | op-only |
| `search` | read | — | what to look for in plain words; project by name; days in words; kinds | `search_memory` | "What did we decide about the mandate retry?" | voice-ready |
| `resolve` | read | — | the words as said; kinds | `find_by_name` | "Which task is the authentication one?" | voice-ready |
| `session_turns` | read | — | the session, found by search_memory from what it was about | `get_session_turns` | "What did I ask Claude in the session about the review fixes?" | voice-ready |
| `commits_list` | read | — | project by name, words in the message, days in words | `list_commits` | "What did I commit in katniss today?" | voice-ready |
| `prs_list` | read | — | project by name, state (open, merged, closed), words in the title | `list_prs` | "Which pull requests are open?" | voice-ready |
| `entity_get` | read | — | the item, found by search_memory | `get_entity` | "Tell me more about the session where I fixed the skeleton." | voice-ready |
| `memory_list` | read | — | kind, words in the title or project | `list_memory` | "What have I worked on lately?" | voice-ready |
| `features_list` | read | — | project by name, status (active, merged, stale, abandoned) | `list_features` | "What's active in acme platform?" | voice-ready |
| `project_context` | read | — | the repository by name (the assistant turns it into its folder) | `project_context` | "Where does the katniss repo stand?" | voice-ready |
| `activity` | read | — | days in words | `activity_summary` | "Where did my time go today?" | voice-ready |
| `ask_history` | read | — | how many | none | "What did I ask Katniss yesterday?" | op-only |
| `todo_list` | read | — | status in words, project by name, words in the text or a Jira key | `list_todos` | "What's on my plate?" | voice-ready |
| `todo_get` | read | — | the todo, by words of its text (found with list_todos' text filter) | `get_todo` | "What are the notes on the invoice task?" | voice-ready |
| `todo_parse` | read | — | the line as said | none | "Add send the invoice on Friday for acme." | op-only |
| `todo_add` | local | todo_status dropped on the new todo | the text; due date in words; project by name; owner by name; a Jira key | `add_todo` | "Remind me to send the invoice on Friday." | voice-ready |
| `todo_update` | local | todo_update with the previous values | the todo, by words of its text (list_todos' text filter); the new values in words | `update_todo` | "Move the invoice task to Monday." | voice-ready |
| `todo_status` | local | todo_status back to the previous status | the todo, by words of its text (list_todos' text filter); the state in words (done, drop it, back to open, waiting) | `set_todo_status` | "Mark the task for the authentication feature done." | voice-ready |
| `todo_snooze` | local | todo_update with the previous due date | the todo, by words of its text (list_todos' text filter); the day in words (tomorrow, next week) | `snooze_todo` | "Snooze the invoice task to tomorrow." | voice-ready |
| `time_day` | read | — | a day in words (today, yesterday, fri, -3d) or YYYY-MM-DD | `get_time` | "How much did I log today?" | voice-ready |
| `time_running` | read | — | none (peek: leave the idle-stop notice for the screen) | `current_timer` | "What am I timing?" | voice-ready |
| `time_start` | local | time_stop, then time_delete of the entry it made | the todo, by words of its text (found with list_todos' text filter) | `start_timer` | "Start the timer on the invoice task." | voice-ready |
| `time_stop` | local | time_delete of the entry it made, then time_start again | what was done, in words | `stop_timer` | "Stop the timer." | voice-ready |
| `time_add` | local | time_delete of the new entry | the todo, by words of its text (list_todos' text filter); the length in words (an hour and a half); the day in words | `add_time` | "Log an hour and a half on the invoice task." | voice-ready |
| `time_update` | local | time_update with the previous values | the entry, found in get_time by its todo and day; the new values in words | `update_time_entry` | "Make today's invoice entry two hours." | voice-ready |
| `time_delete` | local | time_add with the entry's todo, length, day and note | the entry, found in get_time | `delete_time_entry` | "Delete the last time entry." | voice-ready |
| `meeting_list` | read | — | words of the title or a person's name; the state in words (failed, still processing) | `list_meetings` | "Which meetings failed?" | voice-ready |
| `meeting_get` | read | — | the meeting, found in list_meetings by title or day | `get_meeting` | "What did we decide in this morning's call?" | voice-ready |
| `people_list` | read | — | none | `list_people` | "Who have I had meetings with?" | voice-ready |
| `meeting_live` | read | — | none | `live_meeting` | "Am I recording?" | voice-ready |
| `meeting_start` | local | meeting_stop with discard | a title in words | `start_recording` | "Record this call." | voice-ready |
| `meeting_stop` | local | meeting_resume within 5 minutes (carries on in the same meeting) | none | `stop_recording` | "Stop recording." | voice-ready |
| `meeting_stop{discard}` | system | — | none | `stop_recording` | "Throw this recording away." | voice-ready |
| `meeting_mark` | local | none needed: a mark only highlights a moment (no op removes one yet) | none | `mark_moment` | "Mark this moment." | voice-ready |
| `meeting_resume` | local | meeting_stop | none | `resume_recording` | "Keep recording, I'm still on the call." | voice-ready |
| `meeting_do{retry}` | local | none needed: it only queues the step again | the meeting by title or day | none | "Try the failed meeting again." | op-only |
| `meeting_do{retry_now}` | local | none needed: it only queues the step again | the meeting by title or day | none | "Transcribe yesterday's call now, even on battery." | op-only |
| `meeting_do{details}` | local | meeting_do details with the previous names, title and note | the meeting; names as said (resolved against people_list) | none | "Jazer and Pia were in the planning call." | op-only |
| `meeting_do{speaker}` | local | meeting_do speaker with the previous name | the meeting; the voice by its number; the name | none | "Speaker two in the planning call was Jazer." | op-only |
| `meeting_do{diarize}` | local | none needed: it recomputes the voices | the meeting | none | "Split the voices of yesterday's call again." | op-only |
| `meeting_do{finish_review}` | local | none yet (no op reopens a review) | the meeting | none | "I'm done reviewing the planning call." | op-only |
| `meeting_do{add_all}` | local | todo_status dropped on each todo it added | the meeting | none | "Add all the tasks from the planning call." | op-only |
| `meeting_do{drop_all}` | local | todo_status open on each dismissed task (accepts it) | the meeting | none | "None of the tasks from that call are mine." | op-only |
| `meeting_do{resummarize}` | spend | — | the meeting | none | "Write the notes of the planning call again." | op-only |
| `meeting_do{delete_audio}` | system | — | the meeting | none | "Delete the audio of last week's calls." | op-only |
| `meeting_do{forget}` | system | — | the meeting | none | "Forget the test call I recorded." | op-only |
| `inbox_list` | read | — | open or resolved; words in the item | `list_inbox` | "Anything in my inbox?" | voice-ready |
| `pending_list` | read | — | pending, sent or discarded | `list_pending_actions` | "What's waiting for me to send?" | voice-ready |
| `slack_followed` | read | — | none | `slack_followed` | "Which Slack channels do you follow?" | voice-ready |
| `slack_search` | read | — | words; a channel or a person by name; days in words | `search_slack` | "What did Jazer say yesterday?" | voice-ready |
| `slack_thread` | read | — | the thread, found by search_slack | `get_slack_thread` | "Read me the thread about the release." | voice-ready |
| `mail_search` | read | — | words; a sender by name; important, fyi or ignore; days in words | `search_mail` | "Any important mail today?" | voice-ready |
| `mail_thread` | read | — | the thread, found by search_mail | `get_mail_thread` | "Read me the whole invoice conversation." | voice-ready |
| `mail_list` | read | — | how many | `recent_mail_to_answer` | "Which mails should I answer?" | voice-ready |
| `mail_compose` | outside | — | recipients by name or address; subject; the message; the mail it answers | `compose_mail` | "Reply to the bank that I'll send it on Monday." | voice-ready |
| `jira_issues` | read | — | words, status or sprint by name, label, priority, type, project key | `list_jira_issues` | "What's in my sprint?" | voice-ready |
| `jira_issue` | read | — | the key as said (AD twelve), or found by list_jira_issues' words | `get_jira_issue` | "What's AD-12 about?" | voice-ready |
| `jira_options` | read | — | the key | `list_jira_transitions` | "Where can AD-12 move?" | voice-ready |
| `jira_issue_edit` | outside | — | the key; the fields in words (three points, high priority, two hours remaining) | `edit_jira_issue` | "Set AD-12 to three points." | voice-ready |
| `jira_move` | outside | — | the key; the status by the name Jira shows | `move_jira_issue` | "Move AD-12 to in progress." | voice-ready |
| `jira_comment` | outside | — | the key; the comment | `comment_on_jira` | "Comment on AD-12 that the fix is on staging." | voice-ready |
| `remote_tools` | read | — | which server: slack or jira | none | "What can you do in Jira?" | op-only |
| `remote_read` | read | — | the server; the tool by name; its arguments | none | "Which sprints does AD have?" | op-only |
| `remote_propose` | outside | — | the server; the tool by name; its arguments | none | "Create a Jira task in AD Sprint 10 for the SKU fix." | op-only |
| `post_create` | local | pending_discard of the waiting post, by the person | the text; files by name (social_media); who sees it (connections only) | none | "Draft a LinkedIn post saying I shipped the meeting recorder." | op-only |
| `post_edit` | local | post_edit with the reply's previous values | which post, by its words (post_list text); the new text; a file by name; who sees it | none | "Add the recorder demo video to the post." | op-only |
| `post_list` | read | — | the state; words in the post | none | "How many posts are waiting?" | op-only |
| `post_get` | read | — | the post, found with post_list's text filter | none | "Read me the post that's waiting." | op-only |
| `social_media` | read | — | words in the file name | none | "What screenshots did I take today?" | op-only |
| `social_status` | read | — | none | none | "Is LinkedIn connected?" | op-only |
| `social_refresh` | read | — | the platform (linkedin) | none | "Check my LinkedIn sign-in." | op-only |
| `social_projects` | read | — | none | none | "Which projects are public?" | op-only |
| `settings_list` | read | — | none | none | "Are agents allowed to change my todos?" | op-only |
| `usage` | read | — | how many days back | `usage_report` | "How much of my Claude limit have I used?" | voice-ready |
| `doctor` | read | — | none | `health_check` | "Is anything broken in Katniss?" | voice-ready |
| `agent_test` | spend | — | primary or backup | none | "Check that the backup agent works." | op-only |
| `integration_sync` | local | none needed: reading again changes nothing the person made | jira, slack or gmail | none | "Refresh Jira." | op-only |
| `integration_options` | read | — | slack or gmail | none | "Which Slack channels could you follow?" | op-only |
| `assistant_list` | read | — | how many days back | none | "What did I ask you yesterday?" | op-only |
| `assistant_get` | read | — | the conversation, from assistant_list | none | "What did you tell me this morning about the sprint?" | op-only |
| `assistant_stats` | read | — | how many days back | none | "How repetitive have you been this week?" | op-only |
| `task_list` | read | — | the state (live, needs you, done, all); the kind (t3_run, pr, slack_reply, jira, remind, draft); what it is about in words | none | "What are you watching?" | op-only |
| `task_get` | read | — | the task, from task_list (found by what it is about) | none | "How's the watch on PR 412?" | op-only |
| `task_watch` | local | task_cancel drops the watch | the thread, PR, person or Jira key by name; status (merged, ci_passed, Done); at in words (at four, in 20 minutes); text of a reminder | none | "Tell me when Robin replies." | op-only |
| `task_cancel` | local | task_cancel with restore puts it back | the task, from task_list (found by what it is about) | none | "Stop watching that." | op-only |
| `routine{draft}` | local | a draft with the previous card; routine log shows the versions | the card; the routine by name to change one | none | "Every weekday at 9:30 tell me what's due today." | op-only |
| `routine{list}` | read | — | state (live, paused, draft, needs_you, removed), words of a name | none | "What routines do I have?" | op-only |
| `routine{get}` | read | — | the routine by name | none | "How's the Slack desk doing?" | op-only |
| `routine{log}` | read | — | the routine by name; kind (acted, asked, drafted, passed, error) | none | "What did the Slack desk tell people today?" | op-only |
| `routine{versions}` | read | — | the routine by name | none | "What changed in the Slack desk?" | op-only |
| `routine{check}` | spend | — | the routine by name | none | "Check the Slack desk again." | op-only |
| `routine{rehearse}` | spend | — | the routine by name | none | "Try it on yesterday first." | op-only |
| `routine{run}` | spend | — | the routine by name | none | "Run the morning brief now." | op-only |
| `routine{start}` | system | — | the routine by name | none | "Start it." | op-only |
| `routine{pause}` | local | routine resume | the routine by name; why | none | "Pause the Slack desk." | op-only |
| `routine{resume}` | local | routine pause | the routine by name | none | "Resume the Slack desk." | op-only |
| `routine{remove}` | local | routine restore | the routine by name | none | "Delete the Slack desk." | op-only |
| `routine{restore}` | local | routine remove | the routine by name | none | "Bring back the Slack desk." | op-only |
| `routine{answer}` | local | answer again before the routine acts on it | the question; the answer in their words; rule in a sentence | none | "Tell it Kabir's money comes in December." | op-only |
| `routine{send}` | system | — | the draft; drop | none | "Send the Slack desk's draft." | op-only |
| `task_snooze` | local | task_snooze until now lifts it | the task, from task_list; until in words (till lunch, at five, tomorrow) | none | "Nothing about the SSO thread till lunch." | op-only |
| `quiet_set` | local | quiet_set with clear removes the rule | level (all, needs_you, none) or mute (t3, slack, jira, prs, or words of a subject); until in words (until five, for an hour, till lunch, now) | none | "Quiet until five." | op-only |
| `missed_list` | read | — | how many | none | "What did I miss?" | op-only |
| `attention_list` | read | — | none | none | "What are you doing?" | op-only |
| `attention_next` | local | attention_next again brings the other one round | none | none | "Next." | op-only |
| `draft_start` | local | task_cancel drops the draft | target: the thread by its title, the person by name, or the Jira key; kind (t3, slack, jira) when unclear; text to start with | none | "New prompt for the auth thread." | op-only |
| `draft_change` | local | draft_change set puts the old text back | the draft (task_list kind draft); op (append, replace_last, drop, set); the text; index of the part to drop (1 first, 0 last) | none | "Change the last part to use Redis." | op-only |
| `draft_send` | outside | — | the draft (task_list kind draft) | none | "Send it." | op-only |
| `console_show` | local | console_show the tab that was in front | subject in words (the Slack one, the auth thread); step 1 or -1; index; overview true | none | "Show me what happened with the Slack task." | op-only |
| `console_open` | local | console_close; mini the other way | the stream's tab, from console_show; where to dock it; mini true or false | none | "Let me type." | op-only |
| `console_close` | local | console_open | none | none | "Hide it." | op-only |
| `console_pin` | local | console_pin the other way | on true or false | none | "Pin it." | op-only |
| `console_size` | local | console_size the other way | step 1 (bigger) or -1 (smaller) | none | "Bigger." | op-only |
| `console_scroll` | local | console_scroll the other way | step 1 (down) or -1 (up); to top or bottom | none | "Scroll down." | op-only |
| `console_close_tab` | local | console_show brings a closed tab back | stream, from console_show; done true for every finished tab | none | "Close this." | op-only |
| `topic_open` | local | console_show the tab that was in front | title, two to four words | none | "Let's go back to the refund topic." | op-only |
| `topic_rename` | local | topic_rename back to the old title | topic (its number from topic_list or the screen); title | none | "Call that tab Refunds." | op-only |
| `topic_delete` | system | — | topic, its number from topic_list | none | "Delete the Jira tab and everything in it." | op-only |
| `topic_list` | read | — | closed true to include the closed ones | none | "What have we talked about today?" | op-only |
| `system_now` | read | — | none | none | "How much battery do I have?" | op-only |
| `machine_set` | local | machine_set the values it reports as before | volume or brightness as a number or a step in words (up, down, a bit louder); mute true or false | none | "Turn the volume down a bit." | op-only |
| `remember` | local | forget the memory it made | kind (alias, preference or fact); text, one short sentence | none | "No, I meant Sasha." | op-only |
| `forget` | local | remember the same text again | memory (its number) or text (its words) | none | "Forget that my tickets go in AD." | op-only |
| `memories` | read | — | none | none | "What do you remember about me?" | op-only |
| `skill_list` | read | — | query, a word of its name or when to use it | none | "What skills do you have?" | op-only |
| `skill_get` | read | — | name, the skill's name or words that single it out (the release one) | none | "Cut a release." | op-only |
| `skill_save` | local | skill_save the old steps back, or skill_remove if it was new | name, description (one line: when to use it), steps (the person's own words, numbered, short) | none | "Remember how I cut a release: check main is green, tag it, push, tell the team." | op-only |
| `skill_remove` | local | skill_save the same skill back | name, the skill's name or words that single it out | none | "Forget how I do releases." | op-only |
| `learn{list}` | read | — | state (live, all, candidate, active, retired), query, a word of the lesson, its scope or kind | none | "What have you learned about how I write to Mikrank?" | op-only |
| `learn{show}` | read | — | lesson, its number or words that single it out | none | "Show me the lesson about backlog tickets." | op-only |
| `learn{why}` | read | — | turn, its number (the last one by default) | none | "Why did you do that?" | op-only |
| `learn{teach}` | local | learn forget the lesson it made | text, one short sentence; kind (alias, style, default, example, extraction; default by default); scope (global, project:<id>, person:<name> or capability:<op>) | none | "From now on tickets go to the backlog." | op-only |
| `learn{edit}` | local | learn edit with the previous words | lesson, its number or words; text, the new words | none | "Make that lesson say three points, not five." | op-only |
| `learn{keep}` | local | learn forget the lesson | lesson, its number or words that single it out | none | "Yes, keep that one." | op-only |
| `learn{forget}` | local | learn restore the lesson | lesson, its number or words that single it out (that, when it was just shown or used) | none | "Forget that." | op-only |
| `learn{restore}` | local | learn forget the lesson | lesson, its number or words that single it out | none | "Bring that lesson back." | op-only |
| `learn{pause}` | local | learn resume | scope (all by default; project:<id> or capability:<op>) | none | "Stop learning for today." | op-only |
| `learn{resume}` | local | learn pause | scope (everything by default) | none | "Start learning again." | op-only |
| `learn{status}` | read | — | days, how far back (30 by default) | none | "What's your correction rate?" | op-only |
| `learn{note}` | local | nothing to undo: it adds one line to what is counted; learn pause stops counting | kind (correction, heard_fix, suggestion); outcome, the short fact; detail; capability, the op it was about; turn, the turn corrected | none | "No, I meant Sasha, not Sagar." | op-only |
| `learn{distill}` | local | learn forget each lesson it made | none | none | "Learn from what I corrected this week." | op-only |
| `learn{consolidate}` | spend | learn forget each lesson it made | none | none | "Look back over today and learn from it." | op-only |
| `card_filter` | local | card_reset shows all the rows again | text in words (overdue, in progress, Robin) or where (field op value) | none | "Only the overdue ones." | op-only |
| `card_sort` | local | card_reset puts the first order back | column by name (priority, due, status); order asc or desc | none | "Sort them by priority." | op-only |
| `card_reset` | local | card_filter or card_sort again | none | none | "Show all of them again." | op-only |
| `card_more` | local | card_reset | none | none | "Show all." | op-only |
| `card_read` | read | — | how many rows | none | "Read them to me." | op-only |
| `card_select` | read | — | row: its place, 1 for the first | none | "The third one." | op-only |
| `t3_threads` | read | — | words of the thread's title or its project | none | "Which threads are about authentication?" | op-only |
| `t3_send` | outside | — | thread by its title ("the auth thread"); text, the prompt; how: auto (steers a running turn, else starts one), after (queued), now (steer) | none | "Ask the auth thread to add MFA." | op-only |
| `t3_pr_merge` | system | — | the PR's number; the thread it belongs to, when known | none | "Merge PR 412." | op-only |
| `ask` | spend | — | the question in words | none | "Ask Katniss what we decided about retries." | op-only |
| `ask_cancel` | local | ask again | none | none | "Stop that answer." | op-only |
| `settings_set` | system | — | the setting by its words (agent writes, primary agent, compose mail); the value in words | none | "Turn off agent writes." | op-only |
| `voice_list` | read | — | none | none | "Which voices do you have?" | op-only |
| `voice_preview` | read | — | the voice by name (Mara, Iris, the backup); optionally the line to say | none | "Let me hear the Mara voice." | op-only |
| `voice_stop` | read | — | none | none | "Stop." | op-only |
| `integration_select` | system | — | slack or gmail; the channel, person or label by name (integration_options); for many at once, items: a list of {kind, ref, label, on} instead of kind and ref | none | "Follow the design channel." | op-only |
| `integration_purge` | system | — | jira, slack or gmail | none | "Forget everything from Slack." | op-only |
| `gmail_connect` | system | — | with or without compose | none | "Connect Gmail." | op-only |
| `t3_overview` | read | — | optionally a project | none | "What's going on in T3?" | op-only |
| `t3_thread` | read | — | the thread by title or branch | none | "Catch me up on the auth thread." | op-only |
| `t3_projects` | read | — | optionally a name | none | "Which projects do I have in T3?" | op-only |
| `t3_models` | read | — | a model and effort in words | none | "Which models can I use?" | op-only |
| `t3_queue` | read | — | the thread by title or branch | none | "What's queued for the auth thread?" | op-only |
| `t3_pr` | read | — | the thread by title or branch | none | "Is CI green on the auth thread's PR?" | op-only |
| `t3_start` | outside | — | project, prompt, model and effort as said | none | "Start a thread in acme platform to fix the OTP retry, Opus on high, plan first." | op-only |
| `t3_answer` | outside | — | the thread by title or branch; the answer as said | none | "Redis." | op-only |
| `t3_queue_change` | outside | — | the thread by title or branch; the message by number or words | none | "Drop the second queued message." | op-only |
| `t3_project_add` | outside | — | a folder (~/Work/foo) or a repository (owner/name) | none | "Add ~/Work/foo as a project." | op-only |
| `t3_pr_reply` | outside | — | the thread by title or branch; what to say | none | "Reply on the PR that the naming is fixed." | op-only |
| `t3_ci_rerun` | outside | — | the thread by title or branch; optionally the check | none | "Re-run CI on the auth thread." | op-only |
| `hands{log}` | read | — | how many; of: shell, run, windows, claude; since_hours | none | "What did you do on my laptop today?" | op-only |
| `hands{windows}` | outside | — | list|workspaces|monitors|focus|move|move_all|workspace|launch|tidy|restore|float|fullscreen|pin|center|resize|place|monitor|special|close; the window by app, handle or words of its title; workspace and from_workspace numbers; app; follow; apply; width and height; x and y; monitor; name | none | "What do I have open?" | op-only |
| `hands{keep}` | outside | — | find|use|status; the site in words (query) or a login's id (item); password or username (field); clipboard, type, file or speak (to); the window to type into (target); a path for a file | none | "Put my GitHub password on the clipboard." | op-only |
| `hands{omarchy}` | outside | — | find|help|groups|run; the words of what it does (query); the command like theme set; its arguments; refresh | none | "Switch the theme to Tokyo Night." | op-only |
| `hands{shell}` | outside | — | the command; the folder; a timeout in seconds | none | "How much disk is left?" | op-only |
| `hands{run}` | outside | — | the app by name, or a file path and optionally the app to open it with, or a program and its arguments | none | "Open Firefox." | op-only |
| `hands{claude}` | outside | — | terminal, headless or thread; the folder; a first prompt | none | "Open Claude in the katniss folder." | op-only |
| `hands{files}` | outside | — | find|read|write|edit|copy|move|mkdir|trash; for find the words of the name, the kind (video, audio, image, document, folder), a folder to look in; otherwise the path; to; content; old and new text for an edit | none | "Find the video named vacation trip." | op-only |
| `hands{undo}` | outside | — | which action, by its number or none for the newest | none | "Undo that." | op-only |
| `hands{keys}` | outside | — | the window; text, or a combo like ctrl+shift+t | none | "Type my address into that form." | op-only |
| `hands{click}` | outside | — | the window; x and y; left, right or middle | none | "Click the Save button." | op-only |
| `hands{screen}` | outside | — | window or screen; which window; do stop to stop looking | none | "Look at this window and tell me what's wrong." | op-only |
| `hands{root}` | outside | — | kind: service, install, remove, timezone, journal; the unit, package names, zone | none | "Restart Bluetooth." | op-only |
| `hands{sudo}` | outside | — | the command | none | "Update the whole system as root." | op-only |
| `heal{status}` | read | — | none | none | "Are you backed up?" | op-only |
| `heal{diagnose}` | read | — | none | none | "Is something wrong with you?" | op-only |
| `heal{backup}` | local | nothing to undo: a backup only adds a copy, and the oldest are removed by the retention rules | a label; everything for the database | none | "Back yourself up." | op-only |
| `heal{rollback}` | outside | — | which backup (last good, newest, a label); with_data | none | "Roll back." | op-only |
| `heal{restart}` | outside | — | none | none | "Restart yourself." | op-only |
| `heal{build}` | outside | — | what to build or fix | none | "The console flickers when I resize it, fix it." | op-only |
| `heal{check}` | local | heal_change_abandon (nothing of hers was changed by checking) | which change (default newest) | none | "Check what it made." | op-only |
| `heal{drop}` | local | start it again with heal_change_start | which change (default newest) | none | "Forget that change." | op-only |
| `heal{apply}` | outside | — | which change (default newest checked) | none | "Apply it." | op-only |
| `t3_organize` | local | the inverse action (unpin, unsnooze, unsettle, unarchive) | threads by name or id, or a project and state; a day in words for until | none | "Settle it." | op-only |
| `t3_rename` | local | rename it back to the old title | the thread by title or branch; the new title | none | "Rename it to OTP retry backoff." | op-only |
| `t3_configure` | local | switch back to the model it had | the thread by title or branch; model and effort in words | none | "Switch it to Sonnet." | op-only |
| `t3_project_change` | local | the old title or model | project by name; the new title or model | none | "Rename the playground project to sandbox." | op-only |
| `t3_pr_watch` | local | stop watching (or watch again) | the thread by title or branch | none | "Watch its CI." | op-only |
| `t3_issue_link` | local | unlink it (or link it again) | the thread by title or branch; the Jira key as said (AD 2320) | none | "Link it to AD-2320." | op-only |
| `t3_open` | local | nothing to undo: closing the window is the person's | optionally a thread or project | none | "Open the thread about authentication in acme." | op-only |
| `t3_stop` | system | — | the thread by title or branch | none | "Stop the migration thread." | op-only |
| `t3_project_remove` | system | — | project by name | none | "Remove the old playground project." | op-only |
| `t3_connect` | system | — | none | none | "Sign in to T3." | op-only |
| `pending_confirm` | system | — | the preview, by what it is (the reply to the bank, the AD-12 move) | none | "Send the reply to the bank." | op-only |
| `pending_discard` | system | — | the preview, by what it is | none | "Throw the AD-12 comment away." | op-only |
| `inbox_resolve` | system | — | the item by what it asks; the answer by its words | none | "Yes, file it under the existing feature." | op-only |
| `backfill_start` | spend | — | how many days back | none | "Import the last two weeks." | op-only |
| `phone{pair}` | local | the code ends by itself in five minutes; phone revoke removes a phone that paired | none | none | "Pair my phone." | op-only |
| `phone{list}` | read | — | none | none | "Which phones are paired?" | op-only |
| `phone{revoke}` | system | — | the phone, by words of its name (the only one if there is one) | none | "Revoke my phone." | op-only |
| `phone{pause}` | local | phone resume | minutes, as a length in words (an hour by default) | none | "Pause my phone for an hour." | op-only |
| `phone{resume}` | local | phone pause | none | none | "Let my phone back in." | op-only |
| `phone{state}` | read | — | none | none | "What is on my phone?" | op-only |
| `phone{set}` | local | set the key to its previous value | key (notify.ask, notify.done, notify.news, notify.brief, away_only, push_detail, quiet, speak_replies, speak_laptop) and value | none | "Don't send news to my phone." | op-only |
| `phone{rename}` | local | rename it back | the new name; the phone by words of its old name | none | "Call my phone Work iPhone." | op-only |
| `phone{test}` | local | nothing to undo: it is one notification | none | none | "Send my phone a test notification." | op-only |
| `phone{push}` | local | turn notifications on again in the app's Settings | on: false (on is only done on the phone) | none | "Stop sending notifications to my phone." | op-only |
| `phone{token}` | read | — | none | none | "Make a token for a Siri shortcut." | op-only |
| `post_retry` | — | — | — | none | — | excluded: sends a failed post again: sending is the person's (D26) |
| `post_resolve` | — | — | — | none | — | excluded: the answer to “Did it post?”: Inbox answers are the person's (D25), and Send it again sends (D26) |
| `post_delete` | — | — | — | none | — | excluded: removes something public, and asks first (D26) |
| `social_connect` | — | — | — | none | — | excluded: sign-ins are the person's (D25) |
| `social_app` | — | — | — | none | — | excluded: the app's secrets are typed by the person, never spoken or shown (D25) |
| `social_disconnect` | — | — | — | none | — | excluded: sign-ins are the person's (D25) |
| `social_project_public` | — | — | — | none | — | excluded: what may be made public is the person's choice (D27) |
| `act_info` | — | — | — | none | — | excluded: Change with AI's head (the typed way to change an item with the model); the assistant changes items with their own ops |
| `act_plan` | — | — | — | none | — | excluded: Change with AI's proposal: a model call on the typed path; the assistant is the spoken path to the same changes |
| `act_apply` | — | — | — | none | — | excluded: the person's ↵ on a Change with AI proposal (D29) |
| `act_discard` | — | — | — | none | — | excluded: throws away a Change with AI proposal on the person's screen |
| `hello` | — | — | — | none | — | excluded: the connection's handshake, not an action |
| `subscribe` | — | — | — | none | — | excluded: the event stream the bar widget and the Island draw from, not an action |
| `panel_call` | — | — | — | none | — | excluded: the assistant's door to the panel: each panel op has its own entry, which gates it |
| `confirm_list` | — | — | — | none | — | excluded: what the assistant holds for the person: the host's and the Island's to show |
| `confirm_answer` | — | — | — | none | — | excluded: the person's answer to a held action (D31): the host sends it on a spoken yes, never the model |
| `assistant_begin` | — | — | — | none | — | excluded: the talk key going down: the person starting to talk to her, not an action she takes |
| `assistant_turn` | — | — | — | none | — | excluded: the person's own words to her: the conversation itself, not an action she takes |
| `assistant_answer` | — | — | — | none | — | excluded: the person's answer to her question or preview (D31): only the person sends it, never the model |
| `assistant_stop` | — | — | — | none | — | excluded: the person's Stop (the key held, the Island's button): it interrupts her, she doesn't call it |
| `outside_gate` | — | — | — | none | — | excluded: the hook of her own session asking whether one of Claude's other tools may run (D81): a read passes, a change is held as a preview for the person's yes |
| `outside_grant` | — | — | — | none | — | excluded: the person's yes to a held change by one of Claude's other tools (D81): run by the host when they say yes, never called by the model |
| `assistant_undo` | — | — | — | none | — | excluded: the person's Undo on her last turn (“undo that” runs it without the model) |
| `assistant_ask` | — | — | — | none | — | excluded: her own question to the person (the ask_person tool), not an action the person takes |
| `assistant_released` | — | — | — | none | — | excluded: the talk key going up: when her timings start, not an action she takes |
| `assistant_drop` | — | — | — | none | — | excluded: the person ending one of her streams (the Assistant view's End); “drop the Slack one” runs it without the model |
| `assistant_say` | — | — | — | none | — | excluded: her own say tool: a short line of hers spoken now while she works (A22.5), not an action the person takes |
| `console_attach` | — | — | — | none | — | excluded: the person's own attachments for their next typed request (the paperclip, Ctrl V; D59): attaching is the person's act, never hers |
| `console_detach` | — | — | — | none | — | excluded: takes off one of the person's own attachments (the chip's ×) |
| `console_new_tab` | — | — | — | none | — | excluded: the person's own new-tab button and key in her console (A23); by voice a new tab is her topic_open |
| `assistant_confirm` | — | — | — | none | — | excluded: her own answer_preview tool: the person's own words answering the preview in front, run by the host only within the turn they started (D57 (2)); the person's own yes is confirm_answer |
| `console_state` | — | — | — | none | — | excluded: the console's own report of what it shows (A21.6): the view's plumbing, given to her as context, never an action |
| `news_inject` | — | — | — | none | — | excluded: test plumbing: news from a fake event source for spike P3 and the tests, refused unless the daemon runs with KATNISS_FAKE_EVENTS=1 |
| `listen_start` | — | — | — | none | — | excluded: the talk key going down: opens the mic for the person; she never opens it herself |
| `listen_stop` | — | — | — | none | — | excluded: the talk key going up: the person's words, heard and handed to her as a turn |
| `wake_status` | — | — | — | none | — | excluded: the bar widget's indicator of the always-open mic; turning it on or off is the assistant.wake_word setting |
| `voiceprint_enroll` | — | — | — | none | — | excluded: learning the person's voice from their own recordings: the person's to start, never hers (A17.11) |
| `phone_approve` | — | — | — | none | — | excluded: the laptop's own yes to a phone that is pairing (A33.3, D31): only the person gives it, in the console's confirm card or `katniss phone approve`; the model never confirms |
| `phone_claim` | — | — | — | none | — | excluded: the gateway handing over a code a phone typed (the pairing wire): never an action a person takes or she takes |
| `phone_auth` | — | — | — | none | — | excluded: the gateway asking whether a phone's token is good (the pairing wire): never an action a person takes or she takes |
| `phone_pair_state` | — | — | — | none | — | excluded: the gateway asking how a pairing went (the pairing wire) |
| `phone_subscribe` | — | — | — | none | — | excluded: the gateway following the phone's events (the pairing wire), not an action |
| `phone_info` | — | — | — | none | — | excluded: what the gateway tells a phone before it is paired (the pairing wire) |
| `phone_token` | — | — | — | none | — | excluded: makes the Siri shortcut's token and shows it once, to the person (the terminal's `katniss phone token`, the app's Settings): a secret she never sees; her phone tool's token action only says where to get it |
| `listen_cancel` | — | — | — | none | — | excluded: the person letting go without speaking: the recording is dropped, nothing runs |

### The panel (`katniss-paneld`): 0 voice-ready, 68 op-only, 28 excluded

| Op | Class | Undo | Speakable arguments | MCP tools | Example request | Status |
|---|---|---|---|---|---|---|
| `panel.search` | read | — | what to find in plain words | none | "Find the invoice from March." | op-only |
| `panel.preview` | read | — | the hit, from search | none | "What does that PDF say about the due date?" | op-only |
| `panel.open` | local | none needed: it only opens a window | the hit, from search ("open it", "the second one") | none | "Open it." | op-only |
| `panel.reveal` | local | none needed: it only opens a window | the hit, from search | none | "Show me where that file is." | op-only |
| `panel.copy_path` | local | none needed: the clipboard keeps its history | the hit, from search | none | "Copy that file." | op-only |
| `panel.quick_look` | local | none needed: Esc closes it | the hit, from search | none | "Show it bigger." | op-only |
| `panel.status` | read | — | none | none | "Is Katniss still indexing?" | op-only |
| `panel.config_get` | read | — | none | none | "Which folders does Katniss search?" | op-only |
| `panel.model_status` | read | — | none | none | "Is the search model downloaded?" | op-only |
| `panel.doctor` | read | — | none | none | "Is anything wrong with Katniss?" | op-only |
| `panel.apps_query` | read | — | the app's name as said | none | "Open Firefox." | op-only |
| `panel.app_launch` | local | none needed: closing the app is the person's | the app by name (apps_query first) | none | "Launch Slack." | op-only |
| `panel.app_hide` | local | app_hide with hidden false | the app by name | none | "Hide the Avahi browser from the launcher." | op-only |
| `panel.home_get` | read | — | none | none | "What's pinned on Home?" | op-only |
| `panel.home_pin` | local | home_pin with the previous pinned state and position | the app or command by name; first, last, or a position | none | "Pin Obsidian to Home." | op-only |
| `panel.clip_query` | read | — | words of the entry, its kind (link, image, color), its source app | none | "What was the link I copied from GitHub?" | op-only |
| `panel.clip_get` | read | — | the entry, from clip_query | none | "Read me the second one." | op-only |
| `panel.clip_paste` | local | none needed: Ctrl+Z in the app; the history keeps the entry | the entry, from clip_query; paste, copy or plain | none | "Paste what I copied before lunch." | op-only |
| `panel.clip_pin` | local | clip_pin with the previous state | the entry, from clip_query | none | "Pin the staging URL I copied." | op-only |
| `panel.clip_delete` | system | — | the entry, from clip_query | none | "Delete the password I just copied from the history." | op-only |
| `panel.calc` | read | — | the expression as said (five feet in centimetres) | none | "What's 200 plus 15 percent?" | op-only |
| `panel.calc_history` | read | — | none | none | "What did I calculate last?" | op-only |
| `panel.calc_copy` | local | none needed: the clipboard keeps its history | the result, from calc | none | "Copy the result." | op-only |
| `panel.island_dismiss` | local | none needed: the producer posts it again when it changes | the activity, from island_list | none | "Dismiss the timer." | op-only |
| `panel.island_action` | local | the button's opposite, where it has one | the activity and the button by its label | none | "Unlock the keyboard." | op-only |
| `panel.island_list` | read | — | none | none | "What's running on the Island?" | op-only |
| `panel.proc_subscribe` | read | — | sort by CPU, GPU, memory or disk | none | "What's using all the CPU?" | op-only |
| `panel.proc_detail` | read | — | the process by name (from proc_subscribe's rows) | none | "How much memory is Firefox using?" | op-only |
| `panel.proc_kill` | system | — | the process by name; force in words | none | "Quit Chrome." | op-only |
| `panel.system_commands` | read | — | none | none | "Is Night Light on?" | op-only |
| `panel.system_run{look}` | local | system_run the same toggle again, or the previous theme | the command or theme by name | none | "Turn on Night Light." | op-only |
| `panel.system_run{session}` | system | — | the command by name | none | "Lock the screen." | op-only |
| `panel.system_run{omarchy}` | system | — | the item by its name in Omarchy's menu | none | "Update the system." | op-only |
| `panel.timer_start` | local | timer_cancel | the length or end time in words, and a label | none | "Set a timer for 25 minutes for tea." | op-only |
| `panel.timer_parse` | read | — | the request as said | none | "How long would a timer until four be?" | op-only |
| `panel.timer_list` | read | — | none | none | "How long is left on the tea timer?" | op-only |
| `panel.timer_pause` | local | timer_resume | the timer by its label (timer_list) | none | "Pause the tea timer." | op-only |
| `panel.timer_resume` | local | timer_pause | the timer by its label | none | "Resume the timer." | op-only |
| `panel.timer_add` | local | none: there is no way to take time off (timer_cancel ends it) | the timer by its label; the time in words | none | "Five more minutes on the tea timer." | op-only |
| `panel.timer_cancel` | local | timer_start with the time that was left and the label | the timer by its label | none | "Cancel the tea timer." | op-only |
| `panel.snippet_query` | read | — | the snippet's name or keyword as said | none | "Which snippets do I have for addresses?" | op-only |
| `panel.snippet_get` | read | — | the snippet by name (snippet_query) | none | "What does my signature snippet say?" | op-only |
| `panel.snippet_save` | local | snippet_delete of a new one, or snippet_save with the previous text | the name, keyword and text in words | none | "Save my new address as a snippet called home address." | op-only |
| `panel.snippet_delete` | system | — | the snippet by name | none | "Delete the old signature snippet." | op-only |
| `panel.snippet_paste` | local | none needed: Ctrl+Z in the app | the snippet by name; the blanks' values in words | none | "Paste my signature." | op-only |
| `panel.snippet_import` | local | snippet_delete of each imported snippet | the file by name (search finds it) | none | "Import my Raycast snippets." | op-only |
| `panel.snippet_export` | local | none needed: it only writes the export file | where to (default ~/snippets.json) | none | "Export my snippets." | op-only |
| `panel.ext_list` | read | — | none | none | "Are my work views running?" | op-only |
| `panel.ext_restart` | local | none needed: it comes back as it was | the extension by name | none | "Restart the work views." | op-only |
| `panel.pause` | local | panel.resume | none | none | "Pause indexing while I'm on battery." | op-only |
| `panel.resume` | local | panel.pause | none | none | "Carry on indexing." | op-only |
| `panel.sync` | local | none needed: it only re-reads the folders | code too, in words | none | "Re-index my files." | op-only |
| `panel.config_set` | system | — | the setting by its words; the value in words | none | "Add my Work folder to Katniss." | op-only |
| `panel.estimate` | read | — | folders by name | none | "How long would indexing my Downloads take?" | op-only |
| `panel.model_download` | system | — | start or cancel | none | "Download the search model." | op-only |
| `panel.set_hotkey` | system | — | the keys in words (super D) | none | "Make Katniss's shortcut super space." | op-only |
| `panel.clip_clear` | system | — | keep pinned or not | none | "Clear my clipboard history." | op-only |
| `panel.clip_pause` | local | panel.clip_pause with minutes 0 (resume), or pause again | how long in words | none | "Stop recording my clipboard for ten minutes." | op-only |
| `panel.clip_import` | local | panel.clip_delete of the imported entries | none | none | "Import my old clipboard history." | op-only |
| `panel.island_post` | local | panel.island_dismiss | the text; how long it stays | none | "Put 'call the bank' on the Island for an hour." | op-only |
| `panel.panel_show` | local | none needed: Esc closes it | the view by name; what to type in | none | "Open my todos." | op-only |
| `panel.open_url` | local | none needed: it only opens a window | the link, from the item's op (url, obsidian_url) | none | "Open that PR." | op-only |
| `panel.proc_list` | read | — | the process or app by name; sort in words | none | "What's using all the CPU?" | op-only |
| `panel.keyboard_lock` | local | panel.keyboard_unlock (or Unlock on the Island) | how long in words (up to 30 minutes) | none | "Lock the keyboard for a minute, I'm cleaning it." | op-only |
| `panel.keyboard_unlock` | local | panel.keyboard_lock again | none | none | "Unlock the keyboard." | op-only |
| `panel.keyboard_status` | read | — | none | none | "Is the keyboard still locked?" | op-only |
| `panel.autostart_get` | read | — | none | none | "Does Katniss start when I log in?" | op-only |
| `panel.autostart_set` | system | — | on or off | none | "Start Katniss when I log in." | op-only |
| `panel.hello` | — | — | — | none | — | excluded: the connection's handshake, not an action |
| `panel.panel_opened` | — | — | — | none | — | excluded: the panel's own bookkeeping, not an action |
| `panel.typing` | — | — | — | none | — | excluded: the panel's keystroke hint, not an action |
| `panel.cancel` | — | — | — | none | — | excluded: cancels the panel's own in-flight search |
| `panel.thumbnail` | — | — | — | none | — | excluded: draws a row's picture; nothing for a model to read |
| `panel.text_of_segment` | — | — | — | none | — | excluded: the panel's preview plumbing; preview covers reading a hit |
| `panel.subscribe` | — | — | — | none | — | excluded: an event stream for the panel, not an action |
| `panel.voice_level` | — | — | — | none | — | excluded: the mic's and her voice's loudness for the Island's light, not an action |
| `panel.command_run` | — | — | — | none | — | excluded: records that a command ran (frecency), not an action |
| `panel.clip_ingest` | — | — | — | none | — | excluded: internal: only the panel's own clipboard capture may send it |
| `panel.proc_unsubscribe` | — | — | — | none | — | excluded: ends the stream proc_subscribe opened; the host's plumbing |
| `panel.ext_register` | — | — | — | none | — | excluded: the extension wire: what an extension sends about itself |
| `panel.ext_update` | — | — | — | none | — | excluded: the extension wire |
| `panel.ext_rows` | — | — | — | none | — | excluded: the extension wire |
| `panel.ext_view_rows` | — | — | — | none | — | excluded: the extension wire |
| `panel.ext_preview` | — | — | — | none | — | excluded: the extension wire |
| `panel.ext_text` | — | — | — | none | — | excluded: the extension wire |
| `panel.ext_toast` | — | — | — | none | — | excluded: the extension wire |
| `panel.ext_push` | — | — | — | none | — | excluded: the extension wire |
| `panel.ext_view_detail` | — | — | — | none | — | excluded: the extension wire |
| `panel.ext_view_state` | — | — | — | none | — | excluded: the extension wire |
| `panel.embed_texts` | — | — | — | none | — | excluded: the memory index's plumbing, not an action |
| `panel.ext_query_main` | — | — | — | none | — | excluded: the panel's wire for drawing extension rows |
| `panel.ext_view_open` | — | — | — | none | — | excluded: the panel's wire: opens a view session for a panel that draws it (showing a view to the person needs a panel op: a gap) |
| `panel.ext_view_query` | — | — | — | none | — | excluded: the panel's wire |
| `panel.ext_view_close` | — | — | — | none | — | excluded: the panel's wire |
| `panel.ext_select` | — | — | — | none | — | excluded: the panel's wire |
| `panel.ext_run` | — | — | — | none | — | excluded: the panel's wire for a key pressed in an extension view; the assistant calls the ops behind the buttons, not the buttons |

<!-- registry:end -->
