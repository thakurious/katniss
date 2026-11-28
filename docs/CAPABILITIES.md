# Capabilities: everything a person can do, and how the voice assistant reaches it

The capability inventory of D40 (`docs/VOICE.md` §6), filled by the A17 capability audit (2026-11-27) from the code, not the
docs: `almanacd`'s dispatcher (`crates/almanacd/src/server.rs`), the Trowel extension (`crates/almanac/src/trowel_*.rs`,
`trowel_ext/`), the bar widget (`plugin/`), the `almanac` CLI (`crates/almanac/src/main.rs` and its command files), Trowel's
socket ops (`~/Projects/trowel/crates/trowel-proto/src/ops.rs` at `758d802`) and Trowel's built-in views (`ui/qml/Trowel/`,
`FEATURES.md`, `design/system/05-views-trowel.md`). A16 Change with AI is installed from its branch but not merged; its rows
are marked "A16, unmerged".

Two levels:

- **Actions** (the tables below): one row per thing a person can do in a surface, with the op(s) behind it. Status:
  `voice-ready` (an MCP tool calls the op today and its arguments can be said), `op-only` (the op exists, no tool yet),
  `ui-only` (part of the action lives only in a view or the CLI: a V1 gap), `excluded` (with its reason, `docs/VOICE.md` §4).
- **The registry** (the last section, generated): one row per op of `almanacd` and of Trowel, from
  `crates/almanac-core/src/capabilities.rs`. Its coverage tests fail on an op with neither an entry nor an exclusion
  (`crates/almanacd/src/server.rs` `capability_coverage`, `almanac-core` `capabilities::tests`), and on an op named in the
  tables below that doesn't exist. `UPDATE_CAPABILITIES=1 cargo test -p almanac-core` rewrites the generated section.

Counts at the audit (2026-11-27; the registry's are kept current by its generated section, the action rows by hand):

| | Action rows | voice-ready | op-only | ui-only | excluded |
|---|---|---|---|---|---|
| Almanac (views, Island, bar widget, CLI) | 137 on `main` + 6 A16 | 57 + 1 A16 | 38 + 4 A16 | 20 | 22 + 1 A16 |
| Trowel (built-in views) | 62 | 0 | 45 | 6 | 11 |
| Registry, Almanac (77 ops; variants apart) | 88 | 49 | 27 | — | 12 |
| Registry, Trowel (85 ops; variants apart) | 87 | 0 | 49 | — | 38 |

Op names: plain for `almanacd` (`todo_status`), `trowel.` for Trowel (`trowel.timer_start`), `{…}` for one variant of an op
(`meeting_do{forget}`). The gap ids (G1…) point at §3.

## 1. Almanac

### Trowel: commands, search and Ask

| Surface | Action (as the person sees it) | Op (Almanac or Trowel) | Class | Undo | Speakable arguments | Example request | Status |
|---|---|---|---|---|---|---|---|
| Trowel · commands | Open an Almanac view (Ask, Todos, Jira sprint, Memory, Work log, Meetings, Almanac settings, Compose mail, Inbox) | `trowel.panel_show` (G1 fixed) | local | close it | the view by name | "Open my todos" | op-only |
| Trowel · commands | Close the day | `day_close` | spend | — | a day in words | "Close the day" | op-only |
| Trowel · commands | Copy standup (the latest day that has one) | `days_list`, `trowel.calc_copy` | local | — | none | "Copy my standup" | op-only |
| Trowel · search | From your work: rows in the main search | `search` | read | — | words | "Find my work on the Island" | voice-ready |
| Trowel · Ask | Ask (↵), Ask as a follow-up (Shift ↵), Ask again (Ctrl R) | `ask` | spend | — | the question | "Ask Almanac what we decided" | op-only |
| Trowel · Ask | Earlier questions and their answers | `ask_history` | read | — | how many | "What did I ask yesterday?" | op-only |
| Trowel · Ask / Answer | Copy the answer, Copy as Markdown with sources (Ctrl Shift C) | `trowel.calc_copy` | local | — | none | "Copy that answer" | op-only |
| Trowel · Ask / Answer | Open source N (Ctrl 2–4), Open the first source | `entity_get`, `trowel.open_url` (G2 fixed) | local | — | the source's number | "Open the second source" | op-only |

### Trowel: Memory, an item, search hits

| Surface | Action (as the person sees it) | Op (Almanac or Trowel) | Class | Undo | Speakable arguments | Example request | Status |
|---|---|---|---|---|---|---|---|
| Trowel · Memory | Chips All, Features, Sessions, PRs, Meetings; filter by title or project | `memory_list` | read | — | kind, words | "Show my recent sessions about Trowel" | voice-ready |
| Trowel · Memory | Chip Daybooks | `days_list` | read | — | how many | "Which days are closed?" | voice-ready |
| Trowel · Memory | More (the page rows) | `memory_list` | read | — | — | — | excluded: paging moves through a list (§4) |
| Trowel · Memory / item / hit | Read it (↵) | `entity_get` | read | — | the item, found by search | "Tell me about that session" | voice-ready |
| Trowel · Memory / item | A Daybook in full | `day_get` | read | — | a day in words | "Read me Friday's Daybook" | voice-ready |
| Trowel · Memory / item | A day's timeline | `day_timeline` | read | — | a day in words | "What did I do this morning, in order?" | op-only |
| Trowel · item | Copy the standup of a Daybook | `day_get`, `trowel.calc_copy` | local | — | a day in words | "Copy Friday's standup" | op-only |
| Trowel · Memory / item / hit | Open in Obsidian | `entity_get`, `trowel.open_url` (G2 fixed) | local | — | the item | "Open it in Obsidian" | op-only |
| Trowel · Memory / item / hit | Open the pull request, Open the commit on GitHub | `entity_get`, `trowel.open_url` (G2 fixed) | local | — | the item | "Open that PR" | op-only |
| Trowel · Memory / item / hit | Copy Obsidian link (`obsidian_url` from the op, G3 fixed) | `entity_get`, `trowel.calc_copy` | local | — | the item | "Copy the Obsidian link" | op-only |
| Trowel · Memory / item / hit | Copy the title, Copy the hash | `entity_get`, `trowel.calc_copy` | local | — | the item | "Copy that commit's hash" | op-only |

### Trowel: Todos

| Surface | Action (as the person sees it) | Op (Almanac or Trowel) | Class | Undo | Speakable arguments | Example request | Status |
|---|---|---|---|---|---|---|---|
| Trowel · Todos | Chips Open, Waiting on, Done, Suggested, All; filter | `todo_list` | read | — | status, words, project | "How many tasks are waiting on someone?" | voice-ready |
| Trowel · Todos | A todo's detail | `todo_get` | read | — | the todo by its words | "What are the notes on the invoice task?" | voice-ready |
| Trowel · Todos | + a todo in the field (+ send invoice fri #project @person): the preview of the line | `todo_parse` | read | — | the line as said | "Add send the invoice on Friday" | op-only |
| Trowel · Todos | Add todo (↵ on the + line), New todo form → Add todo | `todo_add` | local | `todo_status` dropped | text, due in words, project, owner, Jira key | "Remind me to send the invoice on Friday" | voice-ready |
| Trowel · Todos | Mark done (↵) | `todo_status` | local | the previous status | the todo by its words | "Mark the authentication task done" | voice-ready |
| Trowel · Todos | Back to open (Ctrl 3), Add to my todos (a suggestion, ↵) | `todo_status` | local | the previous status | the todo | "Put the invoice task back on my list" | voice-ready |
| Trowel · Todos | Waiting on someone else (Ctrl 3), then whom (Edit) | `todo_status`, `todo_update` | local | the previous status and owner | the todo, the person | "I'm waiting on Jazer for the invoice" | voice-ready |
| Trowel · Todos | Drop it (Ctrl Delete) | `todo_status` | local | the previous status | the todo | "Drop the invoice todo" | voice-ready |
| Trowel · Todos | Snooze to tomorrow (Ctrl 1), to next week (Ctrl 2) | `todo_snooze` | local | the previous due date | the todo, the day in words | "Snooze that to next week" | voice-ready |
| Trowel · Todos | Edit (Ctrl E) → Save | `todo_update` | local | the previous values | the todo, the new values in words | "Move the invoice task to Monday" | voice-ready |
| Trowel · Todos | Start the timer (Ctrl T) | `time_start` | local | stop it, delete the entry | the todo | "Start the timer on the invoice task" | voice-ready |
| Trowel · Todos | Log time… (Ctrl L) → Log time | `time_add` | local | `time_delete` | the todo, the length in words, the day | "Log an hour and a half on the invoice task" | voice-ready |
| Trowel · Todos | Stop the timer form → Stop and save | `time_stop` | local | `time_delete` | what was done | "Stop the timer, I reviewed the PR" | voice-ready |
| Trowel · Todos | Undo in the toast (Ctrl Z) | `todo_status`, `todo_update`, `time_add` | local | — | none ("undo that") | "Undo that" | voice-ready |
| Trowel · Todos | Copy the text | `todo_get`, `trowel.calc_copy` | local | — | the todo | "Copy the invoice task's text" | op-only |
| Trowel · Todos | Open the session (Ctrl ↵): the note it came from | `todo_get`, `trowel.open_url` (G2 fixed) | local | — | the todo | "Open where that todo came from" | op-only |
| Trowel · Todos | Change with AI… (Shift ↵) → Propose (A16, unmerged) | `act_info`, `act_plan` | spend | — | the todo, the change in words | "Move this to Friday and log an hour on it" | op-only |
| Trowel · Todos | Make these N changes (↵ on the diff) (A16, unmerged) | `act_apply` | system | per change | — | "Yes, make them" | op-only |
| Trowel · Todos | Propose again (Ctrl R) (A16, unmerged) | `act_plan` | spend | — | the change in words | "Try again, but keep the due date" | op-only |
| Trowel · Todos | Throw the changes away (Ctrl Delete) (A16, unmerged) | `act_discard` | local | propose again | none | "Never mind" | op-only |
| Trowel · Todos | Copy the changes as text (A16, unmerged) | `trowel.calc_copy` | local | — | none | "Copy the proposed changes" | op-only |
| Trowel · Todos | Linked work: commits and PRs on a todo (A16, unmerged) | `todo_get` | read | — | the todo | "Which commits are linked to the invoice task?" | voice-ready |

### Trowel: Jira sprint

| Surface | Action (as the person sees it) | Op (Almanac or Trowel) | Class | Undo | Speakable arguments | Example request | Status |
|---|---|---|---|---|---|---|---|
| Trowel · Jira | Chips All, To do, In progress, Done; filter by key, words, label, status or sprint | `jira_issues` | read | — | words, status, sprint, label | "Which Jira tasks are in progress?" | voice-ready |
| Trowel · Jira | An issue's detail | `jira_issue` | read | — | the key as said | "What's AD-12 about?" | voice-ready |
| Trowel · Jira | Chip Waiting to send | `pending_list` | read | — | none | "What's waiting for me to send?" | voice-ready |
| Trowel · Jira | Mark done, Drop it, Snooze, Waiting, Start the timer, Log time, Edit (a Jira issue's todo, as in Todos) | `todo_status`, `todo_snooze`, `todo_update`, `time_start`, `time_add` | local | as in Todos | the key or words | "Start the timer on AD-12" | voice-ready |
| Trowel · Jira | Edit in Jira… (Ctrl 4) → Prepare the change | `jira_issue_edit` | outside | discard the preview | the key, fields in words | "Set AD-12 to three points" | voice-ready |
| Trowel · Jira | Move to another status… (Ctrl 5) → Prepare the move | `jira_options`, `jira_move` | outside | discard the preview | the key, the status by name | "Move AD-12 to in progress" | voice-ready |
| Trowel · Jira | Comment… (Ctrl 6) → Prepare the comment | `jira_comment` | outside | discard the preview | the key, the text | "Comment on AD-12 that the fix is on staging" | voice-ready |
| Trowel · Jira | Open in Jira (Ctrl 7) | `jira_issue`, `trowel.open_url` (G2 fixed) | local | — | the key | "Open AD-12 in Jira" | op-only |
| Trowel · Jira / Compose mail | Waiting to send: Send (↵) | `pending_confirm` | system | — | the preview by what it is | "Send it" | op-only |
| Trowel · Jira / Compose mail | Waiting to send: Discard (Ctrl Delete) | `pending_discard` | system | — | the preview by what it is | "Throw that preview away" | op-only |

### Trowel: Work log

| Surface | Action (as the person sees it) | Op (Almanac or Trowel) | Class | Undo | Speakable arguments | Example request | Status |
|---|---|---|---|---|---|---|---|
| Trowel · Work log | Chips Today, Yesterday, This week; Pick a day… (date accessory, ext-ui-4) | `time_day` | read | — | a day or range in words | "How much did I log yesterday?" | voice-ready |
| Trowel · Work log | Filter by todo or note (G4 fixed) | `time_day` | read | — | words | "How long did I spend on reviews this week?" | voice-ready |
| Trowel · Work log | Stop the timer (↵ on the running row) | `time_stop` | local | `time_delete` | none | "Stop the timer" | voice-ready |
| Trowel · Work log | Edit (↵) → Save | `time_update` | local | the previous values | the entry by todo and day, new values | "Make that entry two hours" | voice-ready |
| Trowel · Work log | Delete (Ctrl Delete) | `time_delete` | local | `time_add` the same entry | the entry by todo and day | "Delete the last time entry" | voice-ready |

### Trowel: Meetings, a meeting, its review

| Surface | Action (as the person sees it) | Op (Almanac or Trowel) | Class | Undo | Speakable arguments | Example request | Status |
|---|---|---|---|---|---|---|---|
| Trowel · Meetings | The list | `meeting_list` | read | — | how many | "Which calls did I record?" | voice-ready |
| Trowel · Meetings | Chips In progress, Stopped; filter by title or person (G4 fixed) | `meeting_list` | read | — | state, words, a person | "Which meetings failed?" | voice-ready |
| Trowel · Meetings / Meeting | Read the notes (↵), the transcript | `meeting_get` | read | — | the meeting by title or day | "What did we decide in this morning's call?" | voice-ready |
| Trowel · Meetings / Meeting | Open the notes in Obsidian (Ctrl ↵) | `meeting_get`, `trowel.open_url` (G2 fixed) | local | — | the meeting | "Open the call's notes" | op-only |
| Trowel · Meetings / Meeting | Copy the summary (the notes without the transcript) | `meeting_get`, `trowel.calc_copy` | local | — | the meeting | "Copy the planning call's summary" | op-only |
| Trowel · Meetings | Try again (↵ on a stopped one) | `meeting_do{retry}` | local | — | the meeting | "Try the failed meeting again" | op-only |
| Trowel · Meetings | Transcribe now, even on battery | `meeting_do{retry_now}` | local | — | the meeting | "Transcribe it now, even on battery" | op-only |
| Trowel · Meetings / Meeting | Write the notes again (Ctrl 2) | `meeting_do{resummarize}` | spend | — | the meeting | "Write the notes of that call again" | op-only |
| Trowel · Meetings | Delete the recording, keep the notes (Ctrl 3, asks first) | `meeting_do{delete_audio}` | system | — | the meeting | "Delete the audio of that call" | op-only |
| Trowel · Meetings | Forget this meeting (Ctrl Delete, asks first) | `meeting_do{forget}` | system | — | the meeting | "Forget the test call" | op-only |
| Trowel · Meetings / Meeting | Edit names, note and tasks (Ctrl E): opens the review | none (the view's own state) | — | — | — | — | excluded: moving into a sub-view; its actions are the rows below (§4) |
| Trowel · review | Add names and a note → Save (who was there, title, note) | `meeting_do{details}` | local | the previous names and note | the meeting, names as said | "Jazer and Pia were in the planning call" | op-only |
| Trowel · review | The note prefilled with a short summary; "What Speaker N said" excerpts (G5 fixed: `note_suggestion`, `excerpt`) | `meeting_get` | read | — | the meeting, the voice's number | "What did speaker two say?" | voice-ready |
| Trowel · review | Name a voice → Save | `meeting_do{speaker}` | local | the previous name | the meeting, the voice, the name | "Speaker two was Jazer" | op-only |
| Trowel · review | A task: Add to my todos (↵), Edit first (Ctrl E), Not a todo: dismiss | `todo_status`, `todo_update` | local | the previous status | the task by its words | "Add the deploy task from that call" | voice-ready |
| Trowel · review | Add them all (Ctrl 2) | `meeting_do{add_all}` | local | drop each one | the meeting | "Add all the tasks from the planning call" | op-only |
| Trowel · review | Discard them all (Ctrl 3) | `meeting_do{drop_all}` | local | accept each one | the meeting | "None of those tasks are mine" | op-only |
| Trowel · review | Done reviewing | `meeting_do{finish_review}` | local | none yet | the meeting | "I'm done reviewing that call" | op-only |
| Trowel · review | Open in Obsidian | `meeting_get`, `trowel.open_url` (G2 fixed) | local | — | the meeting | "Open its note" | op-only |
| CLI | almanac meeting diarize | `meeting_do{diarize}` | local | — | the meeting | "Split the voices of that call again" | op-only |

### Trowel: Inbox

| Surface | Action (as the person sees it) | Op (Almanac or Trowel) | Class | Undo | Speakable arguments | Example request | Status |
|---|---|---|---|---|---|---|---|
| Trowel · Inbox | Chips Open, Resolved; an item's detail | `inbox_list` | read | — | open or resolved | "Anything in my inbox?" | voice-ready |
| Trowel · Inbox | Filter (G4 fixed) | `inbox_list` | read | — | words | "Any inbox item about Jira?" | voice-ready |
| Trowel · Inbox | Answer an item: Yes, file it there; Make it a new feature; Skip; Keep my edits; Regenerate it; Send it; Throw it away; a dead job's answers | `inbox_resolve` | system | — | the item, the answer's words | "File it under the existing feature" | op-only |

### Trowel: Almanac settings

| Surface | Action (as the person sees it) | Op (Almanac or Trowel) | Class | Undo | Speakable arguments | Example request | Status |
|---|---|---|---|---|---|---|---|
| Trowel · settings | Chips Agents, Integrations, Follow, Meetings and time; read a setting and where its value comes from | `settings_list` | read | — | the setting by name | "Are agents allowed to change my todos?" | op-only |
| Trowel · settings | Chip Usage: calls per day, five-hour use, failures | `usage` | read | — | days | "How much of my Claude limit have I used?" | voice-ready |
| Trowel · settings | Change (↵) → Save; Back to config.toml (Ctrl Delete) | `settings_set` | system | the previous value | the setting and value in words | "Turn off agent writes" | op-only |
| Trowel · settings | Test this agent (Ctrl T, one model call) | `agent_test` | spend | — | primary or backup | "Check that the backup agent works" | op-only |
| Trowel · settings | An integration: Read now (Ctrl R) | `integration_sync` | local | — | jira, slack or gmail | "Refresh Jira" | op-only |
| Trowel · settings | Sign in to Google; Sign in again, allowing compose (Ctrl G) | `gmail_connect` | system | — | with or without compose | "Connect Gmail" | op-only |
| Trowel · settings | Forget what was read (Ctrl Delete, asks first) | `integration_purge` | system | — | jira, slack or gmail | "Forget everything from Slack" | op-only |
| Trowel · settings | Follow chip: what could be followed | `integration_options` | read | — | slack or gmail | "Which Slack channels could you follow?" | op-only |
| Trowel · settings | Follow chip: Follow / unfollow a channel, person or label (↵) | `integration_select` | system | follow or unfollow again | the channel, person or label by name | "Follow the design channel" | op-only |
| Trowel · settings | Filter settings | `settings_list` | read | — | the setting's words | "Which settings are about Slack?" | op-only |

### Trowel: Compose mail

| Surface | Action (as the person sees it) | Op (Almanac or Trowel) | Class | Undo | Speakable arguments | Example request | Status |
|---|---|---|---|---|---|---|---|
| Trowel · mail | Chip Write: recent mail and who the person writes to | `mail_list` | read | — | how many | "Which mails should I answer?" | voice-ready |
| Trowel · mail | Filter recent mail | `mail_search` | read | — | words, a sender | "Find the bank's mail about the invoice" | voice-ready |
| Trowel · mail | New mail → Show the preview | `mail_compose` | outside | discard the preview | recipients, subject, the message | "Draft a mail to Asha about the demo" | voice-ready |
| Trowel · mail | Reply… (↵) → Show the preview | `mail_compose` | outside | discard the preview | the mail it answers, the message | "Reply to the bank that I'll send it Monday" | voice-ready |
| Trowel · mail | Open in Gmail (Ctrl 1) | `mail_list`, `trowel.open_url` (G2 fixed) | local | — | the mail | "Open that mail in Gmail" | op-only |
| Trowel · mail | Chip Waiting to send; Send; Discard | `pending_list`, `pending_confirm`, `pending_discard` | system | — | the preview by what it is | "Send the reply" | op-only |

### Island (Almanac's activities in Trowel's Island)

| Surface | Action (as the person sees it) | Op (Almanac or Trowel) | Class | Undo | Speakable arguments | Example request | Status |
|---|---|---|---|---|---|---|---|
| Island · recording | Stop | `meeting_stop` | local | `meeting_resume` | none | "Stop recording" | voice-ready |
| Island · recording | Mark moment | `meeting_mark` | local | — | none | "Mark this moment" | voice-ready |
| Island · recording | Discard → "Discard this recording?" Discard / Keep | `meeting_stop{discard}` | system | — | none | "Throw this recording away" | voice-ready |
| Island · stopped for silence | Undo (carry on in the same meeting) | `meeting_resume` | local | `meeting_stop` | none | "Keep recording, I'm still on the call" | voice-ready |
| Island · "A call looks to be on" | (no button; says a call is on) | `meeting_live` | read | — | none | "Am I recording?" | voice-ready |
| Island · timer | Stop (the todo timer) | `time_stop` | local | `time_delete` | none | "Stop the timer" | voice-ready |
| Island · Inbox badge, "N due today", "Notes ready to review" | Open (opens the Inbox, Todos or the review) | `trowel.panel_show` (G1 fixed) | local | — | the view | "Show me what's due today" | op-only |

### Bar widget (`plugin/io.github.thakurious.almanac`)

| Surface | Action (as the person sees it) | Op (Almanac or Trowel) | Class | Undo | Speakable arguments | Example request | Status |
|---|---|---|---|---|---|---|---|
| Bar widget | Left click: record a call | `meeting_start` | local | `meeting_stop{discard}` | none | "Record this call" | voice-ready |
| Bar widget | Left click while recording: stop | `meeting_stop` | local | `meeting_resume` | none | "Stop recording" | voice-ready |
| Bar widget | Left click after a stop for silence: carry on | `meeting_resume` | local | `meeting_stop` | none | "Carry on recording" | voice-ready |
| Bar widget | Middle click twice: discard the recording | `meeting_stop{discard}` | system | — | none | "Discard the recording" | voice-ready |
| Bar widget | Right click: open Meetings in Trowel | `trowel.panel_show` (G1 fixed) | local | — | none | "Show my meetings" | op-only |
| Bar widget | Click while Almanac is down: start it | none (systemctl) | system | — | — | — | excluded: the assistant runs inside almanacd |
| Bar widget | State, level meters, tooltip (drawn from the `subscribe` stream) | `meeting_live` | read | — | none | "Is the call being recorded?" | voice-ready |

### CLI (`almanac …`)

| Surface | Action (as the person sees it) | Op (Almanac or Trowel) | Class | Undo | Speakable arguments | Example request | Status |
|---|---|---|---|---|---|---|---|
| CLI | almanac status | `status` | read | — | none | "Is Almanac working?" | voice-ready |
| CLI | almanac doctor (G6 fixed) | `doctor` | read | — | none | "Is anything broken in Almanac?" | voice-ready |
| CLI | almanac todo add / list | `todo_add`, `todo_list` | local | `todo_status` dropped | as in Todos | "Add a task to call the bank" | voice-ready |
| CLI | almanac todo done / reopen / wait / drop / snooze / edit | `todo_status`, `todo_snooze`, `todo_update` | local | the previous values | as in Todos | "Mark the bank task done" | voice-ready |
| CLI | almanac time start / stop / add / log / edit / delete | `time_start`, `time_stop`, `time_add`, `time_day`, `time_update`, `time_delete` | local | as in Work log | as in Work log | "Log 45 minutes on the bank task" | voice-ready |
| CLI | almanac time status | `time_running` | read | — | none | "What am I timing?" | voice-ready |
| CLI | almanac meeting start / stop / discard / mark / status / list / show | `meeting_start`, `meeting_stop`, `meeting_stop{discard}`, `meeting_mark`, `meeting_live`, `meeting_list`, `meeting_get` | local | as on the Island | the meeting by title or day | "Show me yesterday's call" | voice-ready |
| CLI | almanac meeting resume | `meeting_resume` | local | `meeting_stop` | none | "Carry on recording" | voice-ready |
| CLI | almanac meeting retry [--now] / resummarize / delete-audio / forget | `meeting_do{retry}`, `meeting_do{retry_now}`, `meeting_do{resummarize}`, `meeting_do{delete_audio}`, `meeting_do{forget}` | system | — | the meeting | "Forget the test call" | op-only |
| CLI | almanac projects list | `projects_list` | read | — | none | "Which projects do you know?" | voice-ready |
| CLI | almanac projects rename / exclude | `projects_rename`, `projects_exclude` | local | rename back, include again | the project by name | "Stop tracking the scratch project" | op-only |
| CLI | almanac day close | `day_close` | spend | — | a day in words | "Close the day" | op-only |
| CLI | almanac day list, almanac standup | `days_list` | read | — | a day | "What was my last standup?" | voice-ready |
| CLI | almanac features (reads the database so it works while almanacd is down; the op gives the same) | `features_list` | read | — | project, status | "What's active in almanac?" | voice-ready |
| CLI | almanac search (works while almanacd is down, A3.5; the op gives the same) | `search` | read | — | words, project, days | "Search my work for redaction" | voice-ready |
| CLI | almanac usage (G7 fixed: the shared report) | `usage` | read | — | days | "How many model calls did Almanac make this week?" | voice-ready |
| CLI | almanac jobs list / retry / cancel | `jobs_list`, `jobs_retry`, `jobs_cancel` | local | cancel or retry | the job by kind | "Retry the failed job" | op-only |
| CLI | almanac backfill --status | `backfill_status` | read | — | none | "Is the backfill done?" | op-only |
| CLI | almanac backfill (and --dry-run, which estimates in the CLI) | `backfill_start` | spend | — | how many days | "Import the last month" | op-only |
| CLI | almanac integrations status | `integrations_status` | read | — | none | "Is Slack connected?" | voice-ready |
| CLI | almanac integrations sync | `integration_sync` | local | — | which | "Refresh Gmail" | op-only |
| CLI | almanac integrations purge | `integration_purge` | system | — | which | "Forget everything from Gmail" | op-only |
| CLI | almanac pending list | `pending_list` | read | — | none | "What's waiting to send?" | voice-ready |
| CLI | almanac pending confirm / discard | `pending_confirm`, `pending_discard` | system | — | the preview | "Send the AD-12 comment" | op-only |
| CLI | almanac mail compose | `mail_compose` | outside | discard the preview | as in Compose mail | "Mail Asha the notes" | voice-ready |
| CLI | almanac gmail connect | `gmail_connect` | system | — | with or without compose | "Connect Gmail" | op-only |
| CLI | almanac jira comment | `jira_comment` | outside | discard the preview | the key, the text | "Comment on AD-12" | voice-ready |
| CLI | almanac settings list | `settings_list` | read | — | none | "What's my primary agent?" | op-only |
| CLI | almanac settings set / reset | `settings_set` | system | the previous value | the setting and value | "Make opencode the primary agent" | op-only |
| CLI | almanac settings test | `agent_test` | spend | — | primary or backup | "Test the primary agent" | op-only |
| CLI | almanac ask | `ask` | spend | — | the question | "Ask Almanac about the retry decision" | op-only |
| CLI | almanac config check (the doctor's first check) | `doctor` | read | — | none | "Is my Almanac config valid?" | voice-ready |
| CLI | almanac config path; almanac setup trowel / mcp / keys | none | system | — | — | — | excluded: one-time setup at a terminal that edits live config after asking (CLAUDE.md) |
| CLI | almanac mcp, almanac mcp tools, almanac trowel-ext | none | — | — | — | — | excluded: processes other programs start, not actions |

## 2. Trowel

Trowel's own views and keys (`design/system/05-views-trowel.md`, `FEATURES.md`, the QML). None is reachable by voice yet: the
assistant that would call them through Almanac's `almanac-trowel` client (D35) is A17.3, so every row with an op is `op-only`.

| Surface | Action (as the person sees it) | Op (Almanac or Trowel) | Class | Undo | Speakable arguments | Example request | Status |
|---|---|---|---|---|---|---|---|
| Trowel · panel | Open the panel, or a view (Super D, `omarchy-shell trowel clipboard`, `… desk timers`) | `trowel.panel_show` (G1 fixed) | local | close it | the view by name | "Open the clipboard history" | op-only |
| Trowel · search | Search files (scopes All, Files, Images, Screenshots, Documents, Media, Code) | `trowel.search` | read | — | words, a kind | "Find the screenshot of the payment error" | op-only |
| Trowel · search | A hit's preview | `trowel.preview` | read | — | the hit | "What does that PDF say about the due date?" | op-only |
| Trowel · search | Open at the place that matched (↵) | `trowel.open` | local | — | the hit ("the second one") | "Open it" | op-only |
| Trowel · search | Reveal in Files (Ctrl ↵) | `trowel.reveal` | local | — | the hit | "Show me where it is" | op-only |
| Trowel · search | Quick Look (Ctrl Y) | `trowel.quick_look` | local | — | the hit | "Show it bigger" | op-only |
| Trowel · search | Copy path (Ctrl C) | `trowel.copy_path` | local | — | the hit | "Copy that file" | op-only |
| Trowel · search | Search the web (no results) | none | local | — | words | "Search the web for that error" | excluded: not built in Trowel (in the design only) |
| Trowel · search | Weaker matches (fold), Tab between scopes | `trowel.search` | read | — | — | — | excluded: moving through a list (§4) |
| Trowel · search | Applications: find and launch (↵), desktop actions (Ctrl K) | `trowel.apps_query`, `trowel.app_launch` | local | — | the app by name | "Open Firefox" | op-only |
| Trowel · search | Hide from the launcher | `trowel.app_hide` | local | show it again | the app | "Hide the Avahi browser" | op-only |
| Trowel · search | Pin to Home (Ctrl Shift P), reorder pins (Ctrl Shift ↑/↓) | `trowel.home_pin` | local | the previous pin | the app or command | "Pin Obsidian to Home" | op-only |
| Trowel · search | Home: pinned, running timers, recent | `trowel.home_get`, `trowel.timer_list` | read | — | none | "What's pinned?" | op-only |
| Trowel · search | Typed timer ("Start Timer · 25:00 tea") | `trowel.timer_parse`, `trowel.timer_start` | local | `trowel.timer_cancel` | the length and label | "Set a 25 minute tea timer" | op-only |
| Trowel · search | Snippet keyword (;sig) → paste | `trowel.snippet_query`, `trowel.snippet_paste` | local | — | the snippet by name | "Paste my signature" | op-only |
| Trowel · calculator | The card: copy (↵), paste (Ctrl ↵), copy expression and result (Shift ↵) | `trowel.calc`, `trowel.calc_copy` | local | — | the expression as said | "What's 200 plus 15 percent? Copy it" | op-only |
| Trowel · calculator | History | `trowel.calc_history` | read | — | none | "What did I calculate last?" | op-only |
| Trowel · clipboard | Scopes All, Text, Images, Files, Links, Colors; search; an entry's detail | `trowel.clip_query`, `trowel.clip_get` | read | — | words, kind, source app | "What was the link I copied from GitHub?" | op-only |
| Trowel · clipboard | Paste (↵), Copy (Ctrl ↵), Paste as plain text (Shift ↵) | `trowel.clip_paste` | local | — | the entry | "Paste what I copied before lunch" | op-only |
| Trowel · clipboard | Copy one color format (HEX, RGB, HSL) | `trowel.calc_copy` | local | — | the entry, the format | "Copy that color as RGB" | op-only |
| Trowel · clipboard | Pin (Ctrl Shift P) | `trowel.clip_pin` | local | unpin | the entry | "Pin the staging URL" | op-only |
| Trowel · clipboard | Remove (Ctrl Delete) | `trowel.clip_delete` | system | — | the entry | "Delete that from the history" | op-only |
| Trowel · clipboard | Save as snippet (Ctrl K) | `trowel.snippet_save` | local | `trowel.snippet_delete` | the entry, a name | "Save that as a snippet called address" | op-only |
| Trowel · clipboard | Open a link | `trowel.clip_get`, `trowel.open_url` (G10 fixed) | local | — | the entry | "Open the link I copied" | op-only |
| Trowel · clipboard | Clear, Pause capturing (Ctrl K), Import Omarchy's history | `trowel.clip_clear`, `trowel.clip_pause`, `trowel.clip_import` | system | resume, delete the imported | how long | "Stop recording my clipboard for ten minutes" | op-only |
| Trowel · snippets | The list, a snippet's text | `trowel.snippet_query`, `trowel.snippet_get` | read | — | the name or keyword | "What does my signature snippet say?" | op-only |
| Trowel · snippets | Paste (↵), Copy (Ctrl ↵), fill {argument} blanks | `trowel.snippet_paste` | local | — | the snippet, the blanks' values | "Paste the meeting link for Thursday" | op-only |
| Trowel · snippets | New (Ctrl N), Edit (Ctrl E), Duplicate (Ctrl D) | `trowel.snippet_save` | local | delete it, or the previous text | name, keyword, text | "Save a snippet called home address" | op-only |
| Trowel · snippets | Delete (Ctrl Delete) | `trowel.snippet_delete` | system | — | the snippet | "Delete the old signature" | op-only |
| Trowel · snippets | Export to ~/trowel-snippets.json, Import Raycast's | `trowel.snippet_export`, `trowel.snippet_import` | local | delete the imported ones | the file | "Export my snippets" | op-only |
| Trowel · timers | Start (presets 1–60 min, a typed length or time) | `trowel.timer_start` | local | `trowel.timer_cancel` | the length or end time, a label | "Remind me at half past three" | op-only |
| Trowel · timers | Running list, the countdown | `trowel.timer_list` | read | — | the timer by label | "How long is left on the tea timer?" | op-only |
| Trowel · timers | Pause / Resume (↵) | `trowel.timer_pause`, `trowel.timer_resume` | local | the other one | the timer by label | "Pause the tea timer" | op-only |
| Trowel · timers | +1 min (Ctrl 1), +5 min (Ctrl 2) | `trowel.timer_add` | local | none (Trowel can't take time off) | the timer, minutes | "Five more minutes" | op-only |
| Trowel · timers | Cancel (Ctrl Delete) | `trowel.timer_cancel` | local | start it again with the time left | the timer | "Cancel the tea timer" | op-only |
| Trowel · timers / Island | A finished timer: +5 min, Dismiss | `trowel.island_action`, `trowel.island_dismiss` | local | — | the timer | "Dismiss the timer" | op-only |
| Trowel · processes | Apps or processes by CPU, GPU, memory, disk (Tab, Ctrl G) | `trowel.proc_subscribe` | read | — | sort in words | "What's using all the CPU?" | op-only |
| Trowel · processes | A process's detail | `trowel.proc_list`, `trowel.proc_detail` | read | — | the process by name (G8 fixed) | "How much memory is Firefox using?" | op-only |
| Trowel · processes | End… (↵, ↵ again), Force quit (Ctrl K) | `trowel.proc_list`, `trowel.proc_kill` | system | — | the process by name (G8 fixed) | "Quit Chrome" | op-only |
| Trowel · processes | Copy PID | `trowel.calc_copy` | local | — | the process | "Copy Firefox's PID" | op-only |
| Trowel · processes | Open btop (Ctrl K) | `trowel.app_launch` (G10 fixed: btop's desktop entry) | local | — | none | "Open btop" | op-only |
| Trowel · system commands | Toggles (Night Light, Keep Awake, Do Not Disturb, Hide Bar, Touchpad, Suspend in Menu) and their state | `trowel.system_commands`, `trowel.system_run{look}` | local | toggle it again | the toggle by name | "Turn on Night Light" | op-only |
| Trowel · system commands | Restart Wi-Fi, Bluetooth, Audio, Shell; Next Background | `trowel.system_run{look}` | local | — | the command by name | "Restart the Wi-Fi" | op-only |
| Trowel · system commands | Lock Screen, Sleep, Log Out, Restart, Shut Down (the last three ↵ twice) | `trowel.system_run{session}` | system | — | the command by name | "Shut down the laptop" | op-only |
| Trowel · Themes | Apply a theme (grid) | `trowel.system_commands`, `trowel.system_run{look}` | local | the previous theme | the theme by name | "Switch to Tokyo Night" | op-only |
| Trowel · Omarchy menu, Omarchy commands | Run a menu item or an omarchy-* script (installs, removals, updates) | `trowel.system_commands`, `trowel.system_run{omarchy}` | system | — | the item by name | "Update the system" | op-only |
| Trowel · system commands | Pause / Resume Indexing | `trowel.pause`, `trowel.resume` | local | the other one | none | "Pause indexing" | op-only |
| Trowel · system commands | Pause / Resume Clipboard History | `trowel.clip_pause` | local | the other one | how long | "Pause the clipboard history" | op-only |
| Trowel · Lock keyboard | Lock for 15 s … 30 min (or a typed length) | `trowel.keyboard_lock` (G9 fixed) | system | Unlock on the Island | the length in words | "Lock the keyboard for a minute, I'm cleaning it" | op-only |
| Trowel · Lock keyboard / Island | Unlock | `trowel.island_action` | local | — | none | "Unlock the keyboard" | op-only |
| Trowel · Extensions | The list with states | `trowel.ext_list` | read | — | none | "Is the Almanac extension running?" | op-only |
| Trowel · Extensions | Restart (Ctrl R) | `trowel.ext_restart` | local | — | the extension | "Restart Almanac's extension" | op-only |
| Trowel · Extensions | Turn on / off (↵) | `trowel.config_set` | system | turn it back | the extension | "Turn the Almanac extension off" | op-only |
| Trowel · Island | Any activity's buttons; what is on it | `trowel.island_action`, `trowel.island_list` | local | the button's opposite | the activity and button | "What's on the Island?" | op-only |
| Trowel · settings | Folders, code, launcher, clipboard limits and excluded apps, index speed, timer sound, pop to root, reduce motion, panel background | `trowel.config_get`, `trowel.config_set` | system | the previous value | the setting and value in words | "Add my Work folder to Trowel" | op-only |
| Trowel · settings | The shortcut (hotkey recorder) | `trowel.set_hotkey` | system | the previous keys | the keys in words | "Make Trowel's shortcut super space" | op-only |
| Trowel · settings | Start Trowel at login | `trowel.autostart_get`, `trowel.autostart_set` (G11 fixed) | system | turn it back | on or off | "Start Trowel when I log in" | op-only |
| Trowel · settings | Model status, download; health checks; index status | `trowel.model_status`, `trowel.doctor`, `trowel.status` | read | — | none | "Is Trowel healthy?" | op-only |
| Trowel · settings | Download the model, clear the index | `trowel.model_download` | system | — | start or cancel | "Download the search model" | op-only |
| Trowel · settings | Open the index or models folder | `trowel.open` (G10 fixed) | local | — | — | "Open Trowel's index folder" | op-only |
| Trowel · onboarding | Welcome, folders (with estimates), code, shortcut, ready | `trowel.estimate`, `trowel.config_set` | system | — | folders by name | "How long would indexing my Downloads take?" | op-only |
| Trowel · Quick Look | Previous / next result, close | none | — | — | — | — | excluded: moving through a window's list (§4) |

## 3. Gaps, and how each was closed (D41: "fix everything", 2026-11-27)

The audit's gaps, all closed in the same branch (Almanac `a17-capabilities`; Trowel `scriptable-ops`, not merged). Sizes were
S unless said. What stays `op-only` waits only for the assistant's connection (A17.3), which calls every registry entry.

### 3.1 ui-only (logic that lived only in a view, the bar widget or the CLI)

| Id | Gap | Closed by |
|---|---|---|
| G1 | Showing a view (Almanac's views, the Island's Open buttons, the bar's right click, the panel itself) had no op: shell IPC only | Trowel `panel_show {view? \| ext+view_id, params?, query?}` (event to the panels; Panel.qml opens the view) |
| G2 | Opening a link or note (Obsidian, PR, commit, Jira, Gmail, a todo's source, an Ask source): the extension ran `xdg-open` | Trowel `open_url {url}` (http, https, mailto, obsidian only), fed by the URL or `obsidian_url` the read ops return |
| G3 | Copy Obsidian link built the URL in the view | `obsidian_url` in `entity_get`, `meeting_get`, `day_get` (`almanac_core::paths::obsidian_url`); the extension uses it |
| G4 | Filters only in views: Work log, Meetings' chips, Inbox | `text` on `time_day` and `inbox_list`; `state` and `text` (and `counts`) on `meeting_list`; the views and MCP tools use them |
| G5 | The meeting review's prefilled note and "What Speaker N said" were computed in `trowel_meetings.rs` | `meeting_get` returns `note_suggestion` and each voice's `excerpt` (`almanac_core::meeting_text`); the forms only show them |
| G6 | `almanac doctor` only in the CLI (M) | op `doctor` (runs the CLI's checks from outside the daemon, `{checks, failed, warnings, said}`); MCP `almanac_doctor` |
| G7 | CLI `usage` read the database itself | op `usage` over `almanac_llm::report` (the CLI prints the same report); MCP `usage_report`. `almanac search` and `almanac features` keep their offline path by design (A3.5: they work while almanacd is down); their ops `search` and `features_list` give the same |
| G8 | Processes by name: only a stream | Trowel `proc_list {text, sort, group, limit}` |
| G9 | Lock keyboard ran the `trowel keyboard lock` CLI from QML | Trowel `keyboard_lock {seconds}`, `keyboard_unlock`, `keyboard_status` (the CLI's own safety, unchanged); KeyLockView sends the op |
| G10 | Small QML actions: open a copied link, Open btop, open the index or models folder | `open_url`; `app_launch {app_id: "btop"}`; `open {path}`. "Search the web" isn't built in Trowel (design only) |
| G11 | Start Trowel at login ran the `trowel autostart` CLI from QML (found while fixing) | Trowel `autostart_get`, `autostart_set {on}`; Settings uses them |

### 3.2 op-only

| Id | Was | Closed by |
|---|---|---|
| O1 | `meeting_resume` had no tool | MCP `resume_recording` |
| O2 | `current_timer` read `time_day` | `current_timer` → `time_running {peek: true}` (leaves the idle-stop notice for the screen) |
| O3–O8 | Meeting actions, deletes, spend ops, reads, project/job/sync ops, A16's ops | Registry entries with class and undo (and D41's former person-only ops as `system`/`spend`); they become tools on the assistant's connection (A17.3), which the registry generates. A16's entries come with its merge (the coverage test asks for them) |

### 3.3 Across the board

- **V8 `said`:** every successful reply now carries one (`almanacd/src/said.rs`, added by the dispatcher; an op that knows better
  sets its own, as `inbox_resolve`, `doctor`, `usage`, `resolve`); a test runs every capability through it and refuses ids, links
  and markdown in the sentence.
- **V3 `resolve`:** op `resolve {text, kinds?, limit?}` (`almanac_core::resolve`): todos of every state, Jira issues (a spoken key
  like "AD 12" too), people, followed Slack channels and people, projects, features, meetings, ranked with why; names also match by
  sound (Soundex), so "Jusar" finds Jazer. MCP `find_by_name`.
- **V5 confirmation in the daemon:** built. A connection whose `hello` says `scope: "assistant"` may call every registry entry
  (`almanacd/src/assistant.rs`): Almanac's ops directly, Trowel's through `trowel_call {op, params}`. Reads, local changes and
  `outside` previews run (a preview waits in the Inbox anyway); `system` and `spend` calls are held and come back as
  `{held, question, said}`; the person answers with `confirm_answer {held, yes}` (once only, 5 minutes), which an assistant
  connection may not send; `confirm_list` shows what waits. Anything without an entry is refused with its EXCLUDED reason. Trowel's
  `system_run` is split by command: toggles and looks run, the session (lock, sleep, restart, shut down) and Omarchy's scripts are
  held. The UI's own delete confirmations stay in the UI.
- **Parameters:** every capability has a typed parameter spec (`capabilities::PARAMS`, `schema()`), the JSON Schema the
  assistant's tools will take; a test checks that every call the real MCP tools send fits it.
- **V10 steps:** only Ask streams; `day_close`, `meeting_do{resummarize}` and `integration_sync` stream nothing yet (with A17.3's
  `step` events).

## 4. Registry (generated from `crates/almanac-core/src/capabilities.rs`)

<!-- registry:start -->
### Almanac (`almanacd`): 54 voice-ready, 49 op-only, 16 excluded

| Op | Class | Undo | Speakable arguments | MCP tools | Example request | Status |
|---|---|---|---|---|---|---|
| `status` | read | — | none | `almanac_status` | "Is Almanac working?" | voice-ready |
| `integrations_status` | read | — | none | `almanac_status` | "Is Jira connected?" | voice-ready |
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
| `commits_list` | read | — | project by name, words in the message, days in words | `list_commits` | "What did I commit in almanac today?" | voice-ready |
| `prs_list` | read | — | project by name, state (open, merged, closed), words in the title | `list_prs` | "Which pull requests are open?" | voice-ready |
| `entity_get` | read | — | the item, found by search_memory | `get_entity` | "Tell me more about the session where I fixed the skeleton." | voice-ready |
| `memory_list` | read | — | kind, words in the title or project | `list_memory` | "What have I worked on lately?" | voice-ready |
| `features_list` | read | — | project by name, status (active, merged, stale, abandoned) | `list_features` | "What's active in acme platform?" | voice-ready |
| `project_context` | read | — | the repository by name (the assistant turns it into its folder) | `project_context` | "Where does the almanac repo stand?" | voice-ready |
| `activity` | read | — | days in words | `activity_summary` | "Where did my time go today?" | voice-ready |
| `ask_history` | read | — | how many | none | "What did I ask Almanac yesterday?" | op-only |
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
| `remote_read` | read | — | the server; the tool by name; its arguments (names, channels, sprints and dates as the server takes them) | none | "Which sprints does AD have?" | op-only |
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
| `doctor` | read | — | none | `almanac_doctor` | "Is anything broken in Almanac?" | voice-ready |
| `agent_test` | spend | — | primary or backup | none | "Check that the backup agent works." | op-only |
| `integration_sync` | local | none needed: reading again changes nothing the person made | jira, slack or gmail | none | "Refresh Jira." | op-only |
| `integration_options` | read | — | slack or gmail | none | "Which Slack channels could you follow?" | op-only |
| `ask` | spend | — | the question in words | none | "Ask Almanac what we decided about retries." | op-only |
| `ask_cancel` | local | ask again | none | none | "Stop that answer." | op-only |
| `settings_set` | system | — | the setting by its words (agent writes, primary agent, compose mail); the value in words | none | "Turn off agent writes." | op-only |
| `voice_list` | read | — | none | none | "Which voices do you have?" | op-only |
| `voice_preview` | read | — | the voice by name (vera, low and even); optionally the line to say | none | "Let me hear the Vera voice." | op-only |
| `voice_stop` | read | — | none | none | "Stop." | op-only |
| `integration_select` | system | — | slack or gmail; the channel, person or label by name (integration_options) | none | "Follow the design channel." | op-only |
| `integration_purge` | system | — | jira, slack or gmail | none | "Forget everything from Slack." | op-only |
| `gmail_connect` | system | — | with or without compose | none | "Connect Gmail." | op-only |
| `pending_confirm` | system | — | the preview, by what it is (the reply to the bank, the AD-12 move) | none | "Send the reply to the bank." | op-only |
| `pending_discard` | system | — | the preview, by what it is | none | "Throw the AD-12 comment away." | op-only |
| `inbox_resolve` | system | — | the item by what it asks; the answer by its words | none | "Yes, file it under the existing feature." | op-only |
| `backfill_start` | spend | — | how many days back | none | "Import the last two weeks." | op-only |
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
| `trowel_call` | — | — | — | none | — | excluded: the assistant's door to Trowel: each Trowel op has its own entry, which gates it |
| `confirm_list` | — | — | — | none | — | excluded: what the assistant holds for the person: the host's and the Island's to show |
| `confirm_answer` | — | — | — | none | — | excluded: the person's answer to a held action (D31): the host sends it on a spoken yes, never the model |

### Trowel (`troweld`): 0 voice-ready, 68 op-only, 27 excluded

| Op | Class | Undo | Speakable arguments | MCP tools | Example request | Status |
|---|---|---|---|---|---|---|
| `trowel.search` | read | — | what to find in plain words | none | "Find the invoice from March." | op-only |
| `trowel.preview` | read | — | the hit, from search | none | "What does that PDF say about the due date?" | op-only |
| `trowel.open` | local | none needed: it only opens a window | the hit, from search ("open it", "the second one") | none | "Open it." | op-only |
| `trowel.reveal` | local | none needed: it only opens a window | the hit, from search | none | "Show me where that file is." | op-only |
| `trowel.copy_path` | local | none needed: the clipboard keeps its history | the hit, from search | none | "Copy that file." | op-only |
| `trowel.quick_look` | local | none needed: Esc closes it | the hit, from search | none | "Show it bigger." | op-only |
| `trowel.status` | read | — | none | none | "Is Trowel still indexing?" | op-only |
| `trowel.config_get` | read | — | none | none | "Which folders does Trowel search?" | op-only |
| `trowel.model_status` | read | — | none | none | "Is the search model downloaded?" | op-only |
| `trowel.doctor` | read | — | none | none | "Is anything wrong with Trowel?" | op-only |
| `trowel.apps_query` | read | — | the app's name as said | none | "Open Firefox." | op-only |
| `trowel.app_launch` | local | none needed: closing the app is the person's | the app by name (apps_query first) | none | "Launch Slack." | op-only |
| `trowel.app_hide` | local | app_hide with hidden false | the app by name | none | "Hide the Avahi browser from the launcher." | op-only |
| `trowel.home_get` | read | — | none | none | "What's pinned on Home?" | op-only |
| `trowel.home_pin` | local | home_pin with the previous pinned state and position | the app or command by name; first, last, or a position | none | "Pin Obsidian to Home." | op-only |
| `trowel.clip_query` | read | — | words of the entry, its kind (link, image, color), its source app | none | "What was the link I copied from GitHub?" | op-only |
| `trowel.clip_get` | read | — | the entry, from clip_query | none | "Read me the second one." | op-only |
| `trowel.clip_paste` | local | none needed: Ctrl+Z in the app; the history keeps the entry | the entry, from clip_query; paste, copy or plain | none | "Paste what I copied before lunch." | op-only |
| `trowel.clip_pin` | local | clip_pin with the previous state | the entry, from clip_query | none | "Pin the staging URL I copied." | op-only |
| `trowel.clip_delete` | system | — | the entry, from clip_query | none | "Delete the password I just copied from the history." | op-only |
| `trowel.calc` | read | — | the expression as said (five feet in centimetres) | none | "What's 200 plus 15 percent?" | op-only |
| `trowel.calc_history` | read | — | none | none | "What did I calculate last?" | op-only |
| `trowel.calc_copy` | local | none needed: the clipboard keeps its history | the result, from calc | none | "Copy the result." | op-only |
| `trowel.island_dismiss` | local | none needed: the producer posts it again when it changes | the activity, from island_list | none | "Dismiss the timer." | op-only |
| `trowel.island_action` | local | the button's opposite, where it has one | the activity and the button by its label | none | "Unlock the keyboard." | op-only |
| `trowel.island_list` | read | — | none | none | "What's running on the Island?" | op-only |
| `trowel.proc_subscribe` | read | — | sort by CPU, GPU, memory or disk | none | "What's using all the CPU?" | op-only |
| `trowel.proc_detail` | read | — | the process by name (from proc_subscribe's rows) | none | "How much memory is Firefox using?" | op-only |
| `trowel.proc_kill` | system | — | the process by name; force in words | none | "Quit Chrome." | op-only |
| `trowel.system_commands` | read | — | none | none | "Is Night Light on?" | op-only |
| `trowel.system_run{look}` | local | system_run the same toggle again, or the previous theme | the command or theme by name | none | "Turn on Night Light." | op-only |
| `trowel.system_run{session}` | system | — | the command by name | none | "Lock the screen." | op-only |
| `trowel.system_run{omarchy}` | system | — | the item by its name in Omarchy's menu | none | "Update the system." | op-only |
| `trowel.timer_start` | local | timer_cancel | the length or end time in words, and a label | none | "Set a timer for 25 minutes for tea." | op-only |
| `trowel.timer_parse` | read | — | the request as said | none | "How long would a timer until four be?" | op-only |
| `trowel.timer_list` | read | — | none | none | "How long is left on the tea timer?" | op-only |
| `trowel.timer_pause` | local | timer_resume | the timer by its label (timer_list) | none | "Pause the tea timer." | op-only |
| `trowel.timer_resume` | local | timer_pause | the timer by its label | none | "Resume the timer." | op-only |
| `trowel.timer_add` | local | none: Trowel has no way to take time off (timer_cancel ends it) | the timer by its label; the time in words | none | "Five more minutes on the tea timer." | op-only |
| `trowel.timer_cancel` | local | timer_start with the time that was left and the label | the timer by its label | none | "Cancel the tea timer." | op-only |
| `trowel.snippet_query` | read | — | the snippet's name or keyword as said | none | "Which snippets do I have for addresses?" | op-only |
| `trowel.snippet_get` | read | — | the snippet by name (snippet_query) | none | "What does my signature snippet say?" | op-only |
| `trowel.snippet_save` | local | snippet_delete of a new one, or snippet_save with the previous text | the name, keyword and text in words | none | "Save my new address as a snippet called home address." | op-only |
| `trowel.snippet_delete` | system | — | the snippet by name | none | "Delete the old signature snippet." | op-only |
| `trowel.snippet_paste` | local | none needed: Ctrl+Z in the app | the snippet by name; the blanks' values in words | none | "Paste my signature." | op-only |
| `trowel.snippet_import` | local | snippet_delete of each imported snippet | the file by name (Trowel's search finds it) | none | "Import my Raycast snippets." | op-only |
| `trowel.snippet_export` | local | none needed: it only writes the export file | where to (default ~/trowel-snippets.json) | none | "Export my snippets." | op-only |
| `trowel.ext_list` | read | — | none | none | "Is the Almanac extension running?" | op-only |
| `trowel.ext_restart` | local | none needed: it comes back as it was | the extension by name | none | "Restart the Almanac extension." | op-only |
| `trowel.pause` | local | trowel.resume | none | none | "Pause indexing while I'm on battery." | op-only |
| `trowel.resume` | local | trowel.pause | none | none | "Carry on indexing." | op-only |
| `trowel.sync` | local | none needed: it only re-reads the folders | code too, in words | none | "Re-index my files." | op-only |
| `trowel.config_set` | system | — | the setting by its words; the value in words | none | "Add my Work folder to Trowel." | op-only |
| `trowel.estimate` | read | — | folders by name | none | "How long would indexing my Downloads take?" | op-only |
| `trowel.model_download` | system | — | start or cancel | none | "Download the search model." | op-only |
| `trowel.set_hotkey` | system | — | the keys in words (super D) | none | "Make Trowel's shortcut super space." | op-only |
| `trowel.clip_clear` | system | — | keep pinned or not | none | "Clear my clipboard history." | op-only |
| `trowel.clip_pause` | local | trowel.clip_pause with minutes 0 (resume), or pause again | how long in words | none | "Stop recording my clipboard for ten minutes." | op-only |
| `trowel.clip_import` | local | trowel.clip_delete of the imported entries | none | none | "Import my old clipboard history." | op-only |
| `trowel.island_post` | local | trowel.island_dismiss | the text; how long it stays | none | "Put 'call the bank' on the Island for an hour." | op-only |
| `trowel.panel_show` | local | none needed: Esc closes it | the view by name; what to type in | none | "Open my todos." | op-only |
| `trowel.open_url` | local | none needed: it only opens a window | the link, from the item's op (url, obsidian_url) | none | "Open that PR." | op-only |
| `trowel.proc_list` | read | — | the process or app by name; sort in words | none | "What's using all the CPU?" | op-only |
| `trowel.keyboard_lock` | local | trowel.keyboard_unlock (or Unlock on the Island) | how long in words (up to 30 minutes) | none | "Lock the keyboard for a minute, I'm cleaning it." | op-only |
| `trowel.keyboard_unlock` | local | trowel.keyboard_lock again | none | none | "Unlock the keyboard." | op-only |
| `trowel.keyboard_status` | read | — | none | none | "Is the keyboard still locked?" | op-only |
| `trowel.autostart_get` | read | — | none | none | "Does Trowel start when I log in?" | op-only |
| `trowel.autostart_set` | system | — | on or off | none | "Start Trowel when I log in." | op-only |
| `trowel.hello` | — | — | — | none | — | excluded: the connection's handshake, not an action |
| `trowel.panel_opened` | — | — | — | none | — | excluded: the panel's own bookkeeping, not an action |
| `trowel.typing` | — | — | — | none | — | excluded: the panel's keystroke hint, not an action |
| `trowel.cancel` | — | — | — | none | — | excluded: cancels the panel's own in-flight search |
| `trowel.thumbnail` | — | — | — | none | — | excluded: draws a row's picture; nothing for a model to read |
| `trowel.text_of_segment` | — | — | — | none | — | excluded: the panel's preview plumbing; preview covers reading a hit |
| `trowel.subscribe` | — | — | — | none | — | excluded: an event stream for the panel, not an action |
| `trowel.command_run` | — | — | — | none | — | excluded: records that a command ran (frecency), not an action |
| `trowel.clip_ingest` | — | — | — | none | — | excluded: internal: only Trowel's own capture may send it |
| `trowel.proc_unsubscribe` | — | — | — | none | — | excluded: ends the stream proc_subscribe opened; the host's plumbing |
| `trowel.ext_register` | — | — | — | none | — | excluded: the extension wire: what an extension sends about itself |
| `trowel.ext_update` | — | — | — | none | — | excluded: the extension wire |
| `trowel.ext_rows` | — | — | — | none | — | excluded: the extension wire |
| `trowel.ext_view_rows` | — | — | — | none | — | excluded: the extension wire |
| `trowel.ext_preview` | — | — | — | none | — | excluded: the extension wire |
| `trowel.ext_text` | — | — | — | none | — | excluded: the extension wire |
| `trowel.ext_toast` | — | — | — | none | — | excluded: the extension wire |
| `trowel.ext_push` | — | — | — | none | — | excluded: the extension wire |
| `trowel.ext_view_detail` | — | — | — | none | — | excluded: the extension wire |
| `trowel.ext_view_state` | — | — | — | none | — | excluded: the extension wire |
| `trowel.embed_texts` | — | — | — | none | — | excluded: Almanac's indexing plumbing, not an action |
| `trowel.ext_query_main` | — | — | — | none | — | excluded: the panel's wire for drawing extension rows |
| `trowel.ext_view_open` | — | — | — | none | — | excluded: the panel's wire: opens a view session for a panel that draws it (showing a view to the person needs a panel op: a gap) |
| `trowel.ext_view_query` | — | — | — | none | — | excluded: the panel's wire |
| `trowel.ext_view_close` | — | — | — | none | — | excluded: the panel's wire |
| `trowel.ext_select` | — | — | — | none | — | excluded: the panel's wire |
| `trowel.ext_run` | — | — | — | none | — | excluded: the panel's wire for a key pressed in an extension view; the assistant calls Almanac's ops, not Almanac's buttons |

<!-- registry:end -->
