# Katniss views

Katniss draws through the extension protocol (v5, next section). Each view below is specified the same way as Katniss's. Dates follow the content rules ("Today", "Fri", "27 Nov"); never ISO in rows.

## Commands in search

Ask Katniss (sparkles), Todos (circle-check), Jira sprint (ticket), Work log (timer), Meetings (audio), Memory (book), Inbox (inbox), Compose mail (mail), Posts (send), Agents and integrations (settings), Close the day (book-check), Copy standup (clipboard-copy). Each icon is distinct (today Todos and Jira share one, and Close the day shares "text" with Compose mail). Commands show the inline subtitle; no "Command" tag.

**Close the day** runs with a progress toast ("Writing today's Daybook…" → "Daybook written · Open it ↵"), then ↵ on the toast opens the Daybook in the Memory `detail` view. **Copy standup** toasts "Standup copied" with "Show" (opens it in a `detail` view).

**From your work** (global search source): up to 3 rows under their own section. Row: kind icon · title · "Commit · katniss" inline · Acc. date. Every kind has ↵: session / feature / todo / meeting → open in Katniss (Memory detail, Todos, Meetings); commit / PR → open the PR or commit on GitHub (secondary: Copy the hash). No row is inert.

## Ask Katniss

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

## Assistant (her screen, A17.5)

> **Superseded by her console (A21, D55):** `components/Console`. This view retires when the console is installed; its
> "Talk to Katniss" command will open the console (`console_open`).

- **Command** "Talk to Katniss" (audio-lines). **Views** `assistant` (`list-preview`) and `conversation` (`detail`), both
  with `presence: "voice"`: the search bar's hairline is her filament (the Island's light: your voice as a ribbon in
  `textSecondary`, a comet of `accent` while she works, her `accent` ribbon while she speaks, a still `accent` line while
  she waits for an answer or a yes). Placeholder "Ask Katniss, or hold the Copilot key and talk" / "Say or type a follow-up".
- **List** Typing makes the first row, group "Ask Katniss": sparkles · the request; ↵ pushes the conversation and sends
  it. Below, this week's conversations: mic (spoken) or message-square (typed) · her first request · Acc. "2 turns" ·
  the day in words; groups Today / This week. Preview: the conversation whole.
- **Conversation** one reading surface: each turn = the person's words as a `turn` heading, *Heard “Jazair” → Jazer* when
  the cleanup changed a word, her steps as a `timeline` ("Looked at the Daybook, Slack" closes it), what she said as prose,
  her question's choices as a list with their keys, what waits for a yes as an `info` callout (title = where it goes,
  body = the message whole), what she changed as a `success` callout ("Ctrl+Z undoes it"), a failure as `warning`.
- **Actions** with text in the field: ↵ Say it (continues the conversation; "yes", "the second one" and "yes but say
  it's on staging" are answers). Empty field: confirm ↵ Send · Ctrl Delete Don't send; asking Ctrl 1–3 the choices (labelled
  by the choice); done Ctrl Z Undo; working Stop her; always Ctrl C Copy what she said. Every one is the op the Island,
  the keys and her voice use (D40).
- **Status** "Katniss · waiting for your yes · 4.1 s · 3 model requests" (the state in words, then the turn's time and requests).
- **Empty** "Ask her anything" · "Type a request and press ↵, or hold the Copilot key and say it."
- **Live** it redraws as she works, whoever started the turn (the talk key, her name, the Island, the CLI).

## Todos

- **Layout** `list-detail`. **Scopes** Open · Waiting · Done · Suggested · All, with counts. Default Open.
- **Quick add:** typing `+ text…` turns the first row into the add row: ring (dashed) · the parsed text (the words that became fields are removed from the title) · Acc. the parsed date. Detail: Properties showing every parsed field as it will be saved (Due, Project, Waiting on, Jira) and the syntax help under them. ↵ adds and clears the query; the new row animates in and stays selected.
- **"New todo…"** is an action (Ctrl Shift N), not a permanent first row. It pushes the `form` layout.
- **Sections** Overdue (`warning` header), Today, This week, Later, No date, Waiting on others (All), Done, Suggested from sessions, Suggested from meetings.
- **Row** status glyph (empty ring to do, half `info` ring in progress, `warning` ring overdue, dashed suggested, `success` tick done; a Jira-linked todo takes its glyph from Jira's status category) · todo text · project inline (drops first) · Acc. one tag: the running timer "● 12:34" (`accent`), else the due date (`warning` overdue, `accent` today, neutral otherwise), else a state the glyph cannot say ("Blocked" `warning`). Nothing else: no "N SP", "5 h logged", key, Jira status name or labels in the row.
- **Detail** title = todo text (no Jira key prefix; the key is a tag in the subtitle line), subtitle line: tags for Jira key (`info`), project, source; then Properties: Status, Due ("Sat 21 Nov · 4 days overdue"), Waiting on, Time ("5 h in all · 4 h today"), From (a link to the session, meeting, Slack message or mail); for Jira-linked: Sprint, Story points, Estimate / Remaining / Logged, Priority, Labels; then Notes (Prose); then "Linked work" (commits and PRs linked to the todo) and "Also mentioned in", each a `sources` block.
- **Actions (open)** ↵ Mark done · Ctrl ↵ Open the source · Ctrl E Edit… · Ctrl T Start timer / Stop timer… · Ctrl L Log time… · Ctrl 1 Snooze to tomorrow · Ctrl 2 Snooze to next week · Ctrl 3 Waiting on someone… · Ctrl C Copy text · Shift ↵ Change with AI… · Ctrl Delete Drop (undoable). Jira-linked add Ctrl 4 Edit in Jira… · Ctrl 5 Move… · Ctrl 6 Comment… · Ctrl 7 Open in Jira.
- **Actions (suggested)** ↵ Add to my todos · Ctrl E Edit, then add… · Ctrl ↵ Open the session / meeting / message (label names the real source) · Ctrl Delete Not a todo (undoable).
- **Actions (done)** ↵ Reopen · Ctrl C Copy text.
- **Forms** Edit (pushed `form`): Todo (text), Due (date), Waiting on (tags over people, optional), Project (dropdown), Jira key (text, optional, validated `ABC-123`), Notes (multi-line). Log time (detail card): How long (duration), Day (date), What did you do (multi-line, optional). Stop timer (detail card): What did you do (optional).
- **Status** "8 open · 1 overdue · + adds one".
- **Empty** Open: "Nothing open" · "Type + and a todo to add one, like + send invoice fri #katniss". Suggested: "No suggestions" · "Follow-ups from your sessions, meetings and Slack appear here." Each scope has its own empty text.

## Change with AI (a pattern any Katniss view can offer)

Say in your own words what should change on one item; the model proposes the exact changes; one ↵ makes them. Todos (Katniss-only and Jira-linked) have it first. Any other kind of item (a Jira issue, a meeting, a feature, a mail) gets it later by the same rules, with the same key and the same view: only what the item allows changes.

- **Entry** `Shift ↵` **Change with AI…** (sparkles icon), the selection's tertiary action, on every row that offers it, and in the action panel. It pushes the `detail` view **Change with AI** (crumb "Todos › Change with AI"); Esc pops back to the same row. The key is the same in every view; a view never puts the pattern on another key.
- **Search bar** is the request box. Placeholder names the kind with an example: "Say what should change, like log 1h 30m today". No scopes.
- **Detail**
  - Head: title = the item's title, subtitle tags as in the item's own detail (Jira key `info`, project).
  - Before the first request: a `callout` info "Say what should change. Claude proposes it here, and nothing changes until you press ↵. One request is one call on your Claude subscription." Then **It can** and **It reads**, each a short Prose list taken from the item's allowed changes and context ("Due date, notes, status, time entries, linked commits and PRs"; "This todo, its time, the project's commits and PRs from the last 14 days"). For a Jira-linked item the Jira changes are listed too, or a `callout` warning says "Jira write-back is off in Settings, so only Katniss changes are proposed".
  - Each request is a turn: the request as a `turn`, then `Thinking` ("Reading the todo, 3 time entries, 12 commits") while the model works, then:
    - the model's reply, one or two sentences of Prose;
    - **Changes** as a `diff` block, one row per change. `label` names the place ("Due", "Notes", "Time · Today", "Linked commit", "Jira · Status", "Jira · Comment", "Jira · Worklog"), `old` is the current value (left out for something new), `new` is what it becomes. Katniss rows come first, then the Jira rows (their labels start with "Jira · ");
    - anything the model asked for that the item doesn't allow (an unknown commit, a status Jira doesn't offer from here) as a `callout` warning "Not proposed: …". It is never applied;
    - `actions_hint`: "↵ makes these 3 changes · 2 are sent to Jira · Ctrl Delete throws them away" (without Jira changes the middle part is left out).
  - A request that changes nothing gets a neutral `callout` with the reply ("Nothing to change: the due date is already Fri 27 Nov").
  - Only the latest turn's changes can be made. Typing another request refines them (the model sees the earlier requests of the conversation); the earlier turn's diff stays, with the caption "Replaced by the next request" in `text-secondary`.
  - After ↵: progress toast "Making 3 changes…" → success "3 changes made · 2 sent to Jira". The turn keeps its diff with one line under it, "Made · 2 sent to Jira" (the diff already says what changed, so it isn't listed again). If Jira refuses, a failure toast, the line "Made 2 changes", and a `danger` callout per refusal "Not sent to Jira: <reason>. It waits in Jira › Waiting to send." The Katniss changes stay made.
- **Actions** ↵ Propose (the query has text) / Make these changes (empty query and changes to make; the action bar says which) · Ctrl R Propose again (the last request) · Ctrl Delete Throw the changes away · Ctrl C Copy the changes as text.
- **Status** "Proposing…" / "3 changes in 4.1 s · claude sonnet" / "Made 3 changes" / "Couldn't propose: Claude is rate limited until 15:40". While proposing, `Thinking` says what is read ("Reading the todo, 1 time entry, 12 commits").
- **Changed meanwhile** if the item changed after the proposal (another view, the Jira sync), ↵ makes nothing and toasts "This todo changed since · Ctrl R proposes again".
- **Empty** (the item is gone) "This todo is gone" · "It was finished elsewhere, merged or forgotten."
- **Rules for every item kind:** the model sees only what *It reads* lists, after redaction; every proposed change is checked against the item's allowed list before it is shown; nothing is changed, logged or sent without ↵ on the exact diff (time entries included); one model call per request; the model is the Settings row **Model for Change with AI** (Agents scope, default Sonnet), with the backup agent behind it as for every call.

## Jira sprint

- **Layout** `list-detail`. **Scopes** All · To do · In progress · Done · Waiting to send, **with counts**.
- **Sections** one per active sprint: "AD Sprint 9" with the dates as the section's right text ("16–30 Nov · 17"), then "Not in a sprint".
- **Row** status glyph from Jira's status category (empty to do, half `info` in progress, `success` tick done) · summary · key inline in `text-secondary` (drops first) · Acc. one tag: "N waiting" (`accent`) when changes wait to be sent, else a blocking status by name ("Blocked" `warning`), else the due date. The exact Jira status name, story points, estimates and labels live in the detail.
- **Detail** title = summary; subtitle tags: key (`info`), type, priority (only High/Highest, `warning`); Properties: Status, Sprint, Story points, Estimate · Remaining · Logged (one row: "16 h · 12 h left · 4 h logged"), Due, Labels, Parent; **Description** rendered with Prose (today it is never shown); latest 3 comments; "Waiting to send" as a `diff` block when changes are queued.
- **Actions** ↵ Mark done (prepares the move to Done) · Ctrl E Edit in Jira… (pushed `form`; loads with a skeleton, never a blank pane) · Ctrl 5 Move… · Ctrl 6 Comment… · Ctrl T Start timer · Ctrl L Log time… · Ctrl 7 Open in Jira.
- **Edit form** Summary · Status (dropdown, current value selected, duplicates removed) · Priority (segmented: Highest … Lowest, current selected) · Story points (number) · Original estimate · Remaining (durations) · Due (date) · Labels (tags) · Description (multi-line, Markdown) · submit "Prepare the change" → toast "1 change for AD-2320 waits for you · Review ↵" which opens the Waiting to send scope.
- **Waiting to send scope** rows: send icon · "AD-2320: status → Done, points 5 → 3" · Acc. "not sent" `warning`. Detail: `diff` block, then `actions_hint`. ↵ Send to Jira (progress toast → "Sent to Jira") · Ctrl Delete Discard (undoable).
- **Empty** per scope; Waiting: "Nothing waiting" · "Edits, moves and comments you prepare wait here until you press ↵." Jira off: "Jira is off" · ↵ Open Agents and integrations.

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
- **Empty** "Nothing needs you" · "Katniss asks here when it isn't sure." The Island badge "Katniss · 3" opens this view.

## Compose mail

- **Layout** `list-detail`; Write and Reply push the `form` layout; ↵ on the form shows the `mail` preview in the detail card before anything is sent.
- **Scopes** Inbox · Waiting to send, with counts.
- **Row (Inbox)** mail icon (dot `accent` when important) · subject · sender inline · Acc. age.
- **Detail** the mail itself: `mail` block (From, To, Date, Subject, body as Prose), the thread's earlier messages collapsed above.
- **Actions** ↵ Reply… · Ctrl ↵ Reply all… · Ctrl Shift N New mail… · Ctrl 1 Open in Gmail.
- **Form** To (tags over recent addresses, with completion), Cc (tags, optional), Subject, Message (multi-line), When ↵ is pressed on the preview (segmented: Send · Save as draft). The thread id is never shown. Submit "Show the preview" → the `mail` preview in the detail with `actions_hint` "↵ sends exactly this".
- **Waiting to send** lists mail actions only (Jira actions live in Jira's scope; a combined list lives in Inbox under "Waiting to send").

## Agents and integrations

- **Layout** `list-detail`. **Scopes** Agents · Integrations · Following · Meetings and time · Usage · She remembers · What she's learned.
- **Row** setting icon · label · Acc. (1) value tag (`accent` "On", neutral text), (2) `warning` "After restart" or `outline` "config.toml". Every row has a label (today the Claude account directory row has none).
- **Detail** title, Properties (Value, From, Applies), help as Prose (keys shown as `code`, never raw `snake_case` in sentences), the readiness state as a callout (`success` Ready · `warning` Not ready), then the editor inline: toggle, segmented, dropdown, text — saving with ↵.
- **Integrations** rows Jira / Slack / Gmail: brand-neutral icons, Acc. state tag (`success` On, neutral Off, `warning` Needs setup, `danger` Problem) and "Read 8 min ago" in the detail. Actions ↵ Read now · Ctrl 1 Sign in again… · Ctrl Delete Forget what was read… (ConfirmSheet).
- **LinkedIn** card in Integrations, after Gmail (brand-neutral icon): Acc. state tag (`success` On, `warning` Needs setup, `warning` "Sign in again" from 7 days before the sign-in ends, `danger` Problem). Detail Properties: Signed in as, Sign-in lasts ("Fri 22 Jan · 52 days left"; LinkedIn gives 60 days and only the browser renews it), Posts ("3 posted · 1 waiting"), Public projects (count); the readiness callout; help as Prose ("Katniss posts to your own profile, only when you press ↵. The app's Client ID and secret stay in the keyring; to change them run `katniss social setup` in a terminal, where the secret is typed unseen"). The secret is never a form field. Actions ↵ Sign in / Sign in again · Ctrl R Check the sign-in · Ctrl Delete Disconnect… (ConfirmSheet: "Disconnect LinkedIn?" · "Katniss forgets the sign-in; your posts stay on LinkedIn. Remove the app on LinkedIn's Permitted services page too." · Disconnect ↵ / Cancel Esc).
- **Public projects** (Integrations, own section "Projects posts may use", after the cards): folder icon · project · Acc. `success` "Public" or nothing. Detail: Properties Last worked on; Prose "Posts about your work use only public projects; the names of the others are flagged before you post." ↵ Make public / Keep private (undoable).
- **Following** rows: channel / person / label icon · name · Acc. `success` check "Following". ↵ Follow / Stop following (undoable). A loading skeleton while the list is fetched.
- **Agents** include **Model for Change with AI** (`llm.models.act`, default `sonnet`), next to the bulk and synthesis models.
- **Usage** a `metrics` block on top (Claude subscription %, calls today, failures), then rows per day and provider with tokens in `numeric`.
- **She remembers** (A22.7) what the person told her to keep: bookmark icon · the sentence · Acc. neutral "Name", "Preference" or "Fact". Ctrl Delete Forget this (undoable from the toast). Empty: "Nothing remembered yet".
- **What she's learned** (D73, `docs/LEARNING.md` §5; the chip after She remembers). Every action is the daemon's `learn` op (D40);
  nothing is worked out in the panel. Rows, in order, by `group`: **Learning** (one row: `dot` `success` "She learns from how you work",
  or a `warning` ring "She isn't learning right now" with Acc. `warn` "Paused"; ↵ Pause learning / Start learning again, undoable);
  **Waiting for your yes** (`warn` header; what she proposes and needs the person's yes for: a `dashed` glyph · the sentence · one
  accessory); **In use** (a `tick` `success` for what she was told, a `half` `info` for what she noticed, a `dot` `accent` for what she
  worked out in her daily look-back · the sentence · one accessory). The glyph says the state and the source, so no row carries a status
  word. **One accessory at most**, so the sentence keeps most of the line (titles are the person's own long sentences): a waiting
  suggestion only the person can turn on says what it is ("Skill", "Standing approval"); otherwise where it applies when that isn't
  everything (a person, a project, or a capability in words, "Jira tickets"); an active lesson with no scope says "12 uses" when used.
  Typing filters by the words, kind and scope; the Learning row stays only for words about learning.
  - **Actions** a waiting lesson: ↵ Keep (a skill suggestion says "Keep (saves it as a skill)") · Ctrl E Edit first… (opens the form) ·
    Ctrl 1 Why this one · Ctrl Delete No, forget it. A suggestion only the person can turn on (a standing approval, a change to her own
    code) has no Keep: ↵ is "Why she suggests it" and the detail says where it is turned on (a routine's card, the self-change path).
    An active one: ↵ Why this one · Ctrl E Edit… · Ctrl Delete Forget this. Forget, an edit and a pause are undoable from the toast
    (Ctrl Z); Keep says "Kept. She'll use it from now on".
  - **Detail** (`markdown` with Properties; its title is the kind of lesson) says each thing once: the sentence, then where it came from
    ("You told her." / "She noticed it, from 4 things you did." / "She worked it out when she looked back over your work, from 3 things you
    did."); Properties From, Applies to ("Everything" or the scope), and for one in use Used ("12 times") and Corrected (`warn`, only when it
    was). What waits is said by its group, not repeated. "Why this one" adds **What she saw**: up to eight events a line (time in words ·
    what kind · what happened), "and N more"; events older than 90 days are said to be dropped. The Learning row's detail: the last look-back
    in words ("She looked back yesterday: 2 new lessons."), **How she is doing** one line per capability in words ("Jira tickets: corrected
    3 of 12 times", never a chart), and the promise that a lesson never gives her more permission.
  - **Edit form** one field, "In your words", the sentence; Ctrl ↵ saves; Undo puts the old words back.
  - **Status** "3 in use · 2 waiting for your yes · ↵ on a waiting one keeps it". **Empty** (a filter that matches nothing) "Nothing she's
    learned matches" · "Clear the filter, or tell her “from now on…” and she keeps it."; nothing learned yet is said in the Learning row's
    detail ("Nothing learned yet. Correct me, undo something, change a draft before you send it, or say “from now on…”").

## Posts (LinkedIn first)

Write a post, see exactly what LinkedIn will show, and press ↵ to post it. Nothing is posted without ↵ on the exact preview (LinkedIn's API terms forbid automated posting): an agent or the voice assistant can only prepare a post, which then waits here. LinkedIn is the only platform for now; X and others join as more platforms on the same post, never as another view.

- **Command** Posts (send), subtitle "Write a LinkedIn post and see it whole before it goes out".
- **Layout** `list-detail`. **Scopes** Write · Waiting · Sent · Problems, with counts. Default Write.
- **Write** rows: **New post** (pencil) whose detail is the composer form. When LinkedIn isn't signed in, the first row is **Sign in to LinkedIn** (`warning` ring) with ↵ Sign in (the browser opens LinkedIn; it skips the consent screen while you are signed in there), or **Set up LinkedIn** with ↵ Copy the setup command (`katniss social setup`, run once in a terminal) when the app's keys aren't stored; a post can still be written and waits.
- **Composer** (`form`, inline, `dirty_guard`), title "New LinkedIn post", description "Nothing goes to LinkedIn until you press ↵ on the preview."
  - *Text* (multi-line, placeholder "What did you build?", help "Posted exactly as typed. Up to 3,000 characters.").
  - *Media* (tags, optional): options are the newest images and videos in the media folders (default Pictures and Videos), labelled by file name, newest first; a full path can be typed. Help "Images (JPG, PNG, GIF; up to 20) or one video (MP4, 3 s to 15 min)".
  - *Alt text* (multi-line, optional, help "One line per image, in order: what it shows").
  - *Who sees it* (segmented: Anyone · Connections; the default from Settings).
  - Submit **Show the preview** (Ctrl ↵). The post is created waiting, the scope moves to Waiting with it selected, toast "This is exactly what goes to LinkedIn · ↵ posts it". A file that isn't an image or video LinkedIn takes puts the reason under *Media* (`error`) and nothing is created.
  - The AI ways of writing (How: As written · Polish in my voice · From a prompt · About a feature) join this form as one segmented field when they are built; nothing is drawn for them before.
- **Rows**
  - Waiting: `dot` `accent` · the post's first line · Acc. (1) what it carries ("2 images", "Video"; nothing for text only), (2) the day it was written. A post something blocks gets `danger` "Can't post" as its first accessory.
  - Sent: `tick` `success` posted · `spinner` while it goes out, with "Uploading the video" / "LinkedIn is processing the video" / "Posting" as the first accessory · `dot` neutral for one deleted from LinkedIn ("Deleted"). Acc. (2) the day it was posted.
  - Problems: `ring` `danger` "Not posted" (LinkedIn refused it) · `ring` `warning` "Did it post?" (the connection ended while it was being posted, so it may be there). Acc. (2) the day.
  - A post an agent prepared has "From an agent" in the detail's tags, never in the row.
- **Detail (Waiting): the preview, exactly as LinkedIn will show it.** Title "LinkedIn post"; subtitle tags: who sees it ("Anyone" / "Connections only"), "as <your name>", and `info` "From an agent" when an agent prepared it. Then:
  - the text as paragraphs, literally: line breaks kept, nothing read as Markdown (`*`, `#`, `_` show as typed);
  - each image as an `image` block (max height 240) with its alt text as the caption; a video as an `image` block of one frame with the caption "Video · 0:42 · 1280×720 · 18 MB";
  - each check as a callout: `danger` "Can't post: …" for what blocks it (a secret, an empty or too long text, media LinkedIn refuses), `warning` for what you should look at ("Names ledger, a project you haven't made public", "Mentions Jazer, a person from your meetings", "Has an email address");
  - `actions_hint` "↵ posts exactly this to LinkedIn · Ctrl E changes it · Ctrl Delete throws it away" (blocked: "Ctrl E fixes what blocks it").
- **Actions (Waiting)** ↵ Post to LinkedIn (not offered while something blocks; Edit is then ↵) · Ctrl E Edit… (the composer filled in, in the detail card; submit "Update the preview") · Ctrl 2 Add from recent media… (pushes **Recent media**) · Ctrl C Copy the text · Ctrl Delete Throw away (red, no question: it was never posted, like any action still waiting to send; your files stay where they are).
- **After ↵** progress toast "Posting to LinkedIn…" → success "Posted to LinkedIn" with Open (↵ on the toast opens the post). The post moves to Sent with its spinner while it goes out, and the Island shows it (below). A file that changed since the preview posts nothing: failure toast "shot.png changed since the preview · Ctrl E shows it again".
- **Detail (Sent)** title "LinkedIn post", tags who sees it; Properties: Posted ("Today · 14:05"), Link (the short link, plain text, with the note "↵ opens it"); the text and media as in the preview. Deleted: Properties add Deleted (the day).
- **Actions (Sent)** ↵ Open on LinkedIn · Ctrl C Copy the text · Ctrl Shift C Copy the link · Ctrl Delete Delete from LinkedIn… (ConfirmSheet: "Delete this post from LinkedIn?" · "It disappears from LinkedIn for everyone. Katniss keeps its text here." · Delete ↵ / Cancel Esc).
- **Detail (Problems)** a `danger` callout "Not posted: <the reason, in words>" or a `warning` callout "LinkedIn didn't answer while this was being posted, so it may be on your profile. Look before sending it again."; then the text and media.
- **Actions (Problems)** Not posted: ↵ Try again · Ctrl C Copy the text. Did it post?: ↵ It posted · Ctrl 2 Send it again · Ctrl 3 Open my LinkedIn activity. The same questions are Inbox items; answering one answers both.
- **Recent media** (pushed, `grid`, crumb "Posts › Recent media", placeholder "Filter by file name, or type a path"): the newest 48 images and videos of the media folders, newest first; a tile is the image (a video: its frame) · file name · the day in words. A typed path that exists is the first tile ("Add demo.mp4"). ↵ adds the file to the post the view was pushed from (toast "Added shot.png · Esc goes back"); Ctrl → shows its preview: the `image` block and Properties (Size, Folder, When). Empty "No images or videos yet" · "Katniss looks in Pictures and Videos; the folders are in Settings."
- **Status** "1 waiting · 3 sent · LinkedIn sign-in lasts 52 more days", problems first when there are any ("1 problem · 1 waiting · 3 sent · …"); while a waiting post is selected, its length and media instead ("1,240 of 3,000 characters · 2 images").
- **Empty** Waiting "Nothing waiting" · "A post waits here until you press ↵ on its preview. Agents can prepare posts; only you post them." Sent "Nothing posted yet" · "Posts you send appear here with their link." Problems "No problems" · "A post LinkedIn refused, or one that may not have gone out, waits here for you."
- **Rules** what was previewed is what is posted (the text is frozen and each file is checked again, byte for byte, when ↵ is pressed); a post is never sent twice by itself (an unclear ending asks); every action here is a Katniss op, so the CLI (`katniss post …`) does the same.

## Routines (A26, D62)

Designed on the canvas "Katniss routines" (a private Claude Design canvas, 3A–3D).

- **Layout** `list-detail`. **Scopes** All · Needs you · Running · Paused · Drafts, with counts. Default All. Opened by
  its command ("Routines", `refresh-cw`), "show my routines", `/routines` or her `panel_show`.
- **Sections** Needs you (`warn` header: something waits, it holds at its limit), Running, Paused, Ended (its end time
  came: a `success` tick, Acc. "Ended", ↵ "Run it again…" to her console for a new end), Drafts. A live one with an end
  says "Ends today 20:00" in place of its trigger; the detail has Ends / Ended.
- **Row** glyph (a `warning` ring when it needs you, a `success` half ring live, an `info` half ring while checked, an
  empty ring paused, dashed for a draft) · its name · Acc. (1) "N waiting" (`warn`) or "Holding", (2) its trigger in words
  ("Weekdays 09:30", "Slack, every 2 min") or its state. The purpose is in `keywords`.
- **Detail** title = name, tag "version N"; Properties: Status, Watches or When, Next, Holding or Why, Asks / Draft (each
  thing waiting, `warn`), Today ("7 done · 1 question"), On its own, Asks first, Never, Runs, Costs, Check (problems,
  `warn`); then its purpose, "Rules" numbered and "Recent" (five lines, times in words).
- **Actions** ↵ the likeliest: Answer in her console… (something waits), Resume (paused), Start (checks it first) (a
  draft), else Open the log · Ctrl ↵ Open the log (pushes it) · Shift ↵ Change with Katniss… (a typed request to her) ·
  Ctrl 1 Pause / Resume · Ctrl 2 Run now (live) · then Check it now · Rehearse on yesterday · Ctrl Delete Remove (undoable
  from the toast for 30 days; so is Pause). Every action is the daemon's `routine` op.
- **Its log** (pushed, `list-detail`; scopes All · Waiting · Done · Asked · Let pass · Errors): a row per thing it saw or
  did (glyph: tick done, ring waiting, dashed let pass, `danger` ring a failure) · its words as the person reads them ·
  Acc. the time in words or "Waiting". Detail: What, When, Why, Context, Would, About, Rule, You said; what it sent or
  drafted as text.
- **Status** "5 routines · 2 need you". **Empty** "No routines yet" · "Ask Katniss to keep doing something for you, like
  “every weekday at 9:30 tell me what's due”, or type /routine in her console".
- **Its rules** (pushed, `list-detail`; scopes Rules · History): a rule a row, numbered ("2. Anything else: ask the
  person."), ↵ changes it with Katniss (a typed request to her); History: a version a row ("Version 4 · a rule from your
  answer", a `success` tick on the one started, the time), its detail "What changed" as a `diff` block of + / - / ~ lines
  from the daemon (`routine versions`). Opened by the last numbered action, "Rules and history".
- **Settings → Agents**: "Pause every routine", "Model requests a day for routines", and last, **Your routines** (Acc.
  "N need you" `warn`, the count; ↵ opens the manager).
- **The bar widget** (A30, the canvas "Katniss console: deck and minimized", 5A/5B): her mark (her face's iris: three 88°
  arcs, 32° gaps, a dot; drawn as a vector in a 21 px clipped box so the bar measures fixed bounds) replaces the
  microphone, beside the clock (the bar's `centerBegin`, last, so it grows away from the clock). At rest the bar's text
  colour; a routine live: the dot in `accent`; a routine working (`routines.running` on the meeting events): arcs and
  dot in `accent`, the arcs turning (`Style.duration(1600)` a turn, render thread), the tooltip naming it; something
  waiting for the person: the dot `urgent` and the count; recording: `urgent`, the time, then the meters (their own room
  right of the button); processing: the step in `accent`, the arcs turning; unreachable: dimmed. Colours as
  `Commons.Color`, as Omarchy's widgets reach them. (The old 1 px ring did show, live; it only ever meant "a routine is
  live", never "working", and was easy to miss.)

## Island activities (Katniss)

| Activity | Pill | Expanded | Buttons |
| --- | --- | --- | --- |
| Recording | red pulsing dot · "Weekly sync" · `numeric` 12:41 | subtitle "Recording · started because a call began", two level meters | Stop · Mark moment · Discard (danger, asks again in the Island) |
| Call detected | mic icon · "A call is on" | "Katniss isn't recording" | Record |
| Timer | timer ring · todo text · 12:34 | "Stop logs it to today's work log" | Stop |
| Timer logged | check · "1 h 5 min logged" | todo text | Add a note (opens Work log at the entry) |
| Review ready | file-check icon · "Notes ready" | "Orbit royalty · 1 task for you" | Review (opens the Review flow) |
| Inbox | inbox icon · "Katniss · 3" | "3 questions need you" | Open (opens Inbox) |
| Todos due | circle-check · "3 due today" | "Still open after 16:00" | Open (opens Todos, Today) |
| Posting | send icon · "Posting to LinkedIn" | the step: "Uploading the video" · "LinkedIn is processing the video" · "Posting" | — |
| Posted | check · "Posted to LinkedIn" | the post's first line | Open (opens the post) |
| Not posted | triangle-alert · "Not posted" | the reason, or "It may have posted" | Open (opens Posts, Problems) |
| Her face (`katniss.voice`) | the VoiceIsland component (components/VoiceIsland): listening, heard, working, speaking, asking, confirm, done, can't | — (the pill grows to fit; a click opens the Assistant view) | Stop · Send · Show · Cancel · Undo · the choices: each an op |
