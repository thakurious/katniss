# Decisions

Approved decisions are `D<n>`. Proposals waiting for the human are `P-D<n>`; an agent must not build on a
P-D until it is approved (then rename it D<n> with the date and "(human, YYYY-MM-DD)").

## D1. Separate repo and daemon, Katniss stays standalone (human, 2026-11-18)
Katniss is its own project. It talks to Katniss only through Katniss's public socket protocol (v4
extensions, Katniss PHASE11-PLAN §Phase 12). Katniss never names Katniss.

## D2. Projects are the only partition (human, 2026-11-18)
No work/personal split. Project = normalized git remote URL, else `local:<path>` (PLAN §1.5).

## D3. Nothing depends on the night (human, 2026-11-18)
Days close on wake/login/unlock after the day boundary, with evening-idle drafts and manual close
(PLAN §1.3). No cron-style night jobs.

## D4. Local transcription, model unloaded after use (human, 2026-11-18)
Speech recognition runs in a process spawned per job that exits when done (PLAN A6.5).

## D5. Claude subscription as the backbone, LiteLLM Grok as fallback (human, 2026-11-18)
No API key. Sonnet for synthesis, Haiku for bulk, run through `claude -p` on the user's subscription.
Fallback: Grok 4.7 on Acme LiteLLM (config and key read live from opencode's config), only when
Claude usage has < 10 % left or Claude is unavailable. Bulk work also pauses above 60 % so Katniss
doesn't starve interactive use (PLAN §1.7).

## D11. Maestro Daybook and meetnotes are reference only (human, 2026-11-18)
Both are outdated and may have bugs; the Maestro Daybook was too short. Katniss doesn't port their
code; it retires them after its own replacements pass (PLAN A4.6, A6.11) and follows the Daybook
depth rules (PLAN A4.3).

## D6. Rust daemon + CLI (agent, 2026-11-18; matches Katniss)
`katnissd` and `katniss` in Rust; the bar widget in QML (omarchy-shell plugin).

## D7. Git activity from reflogs, not hooks (agent, 2026-11-18)
A global `core.hooksPath` would disable repo hooks and is overridden by husky-style repos. Reflogs +
inotify + periodic sweeps see everything (PLAN A2.1).

## D8. Obsidian is a generated view; the DB is the source of truth (agent, 2026-11-18)
Katniss writes only inside marked regions; user text is never touched (PLAN §1.9).

## D9. Katniss replaces the Maestro Daybook (agent, 2026-11-18)
Same file path (`Daybook/YYYY/YYYY-MM-DD.md`); existing Maestro regions are preserved.

## D10. Embeddings come from Katniss's `embed_texts` (agent, 2026-11-18)
One embedding model in RAM (EmbeddingGemma 2, multilingual, on the GPU). Without Katniss, search is
keyword-only (PLAN §1.8).

## D17. Claude account, backfill depth, name (human, 2026-11-19)
Katniss uses the omarchy `personal` Claude Code account (`~/.local/state/omarchy/agents/accounts/claude/personal`,
plan Pro) with LiteLLM Grok 4.7 as the fallback, thresholds as in D5. Backfill defaults to **120 days** (estimate
shown before anything is spent). The name "Katniss" stays.

## D19. Connectors: Jira, Slack and Gmail feed and update the task list; Katniss is the one place to manage it (human, 2026-11-23)
Product goal: (1) a log of everything done, fully searchable from Katniss; (2) Jira, Slack and Gmail connected so
tasks arrive in the Todos list automatically and can be managed, and written back, from Katniss. This **widens A11**
(read-only Daybook evidence) into a new phase **A12 Connectors**, built after A7 Todos (each todo records its
source from A7 on). Order: Jira (credentials exist), then Slack, then Gmail (Google sign-in; most sensitive text).
Rules: only the Jira projects, Slack channels and Gmail labels the human selects are read, nothing by default;
only clear assignments to the user become todos, the rest are Inbox candidates for approval; **every write
back to an outside service (transition, comment, Slack reply, mail) waits for the human's confirmation in
Katniss**; redaction applies before any LLM call or index write; all Katniss-facing actions are Katniss extension
views (Katniss stays free of Katniss code). A11 keeps Soak and Packaging; its Jira/Slack evidence for the Daybook
moves into A12.

**Amendment (human, 2026-11-23): Katniss's own task tracker is primary.** Every todo and feature has a Katniss id and a
title in the human's words; a Jira key is an alias field (`jira: AD-2404` plus its URL) that search, Katniss and the
vault find by number, never the primary identifier or a note title. A Jira ticket that arrives (A12) creates or links a
todo with `source = jira`; it does not replace it. Closing a ticket in Jira proposes closing the todo, and write-back stays confirm-first.

## D18. Stopgap call recorder before A6 (agent, 2026-11-19, at the human's request)
The human asked for a bar button to record today's calls for analysis. `scripts/katniss-rec` (bash + `pw-record` +
`ffmpeg`) and the bar plugin `plugin/io.github.thakurious.katniss-bar` provide it now; A6 replaces both with the daemon's
capture. Recordings are local, un-transcribed, and kept until deleted (A6's 14-day retention is not enforced yet).

## D20. A6 is built in two steps; what the first step changes (agent, 2026-11-24, for the human to review)
**Step 1 (branch `a6-meetings`) is the processing pipeline**, working on the folders the stopgap recorder (D18) leaves: the
daemon adopts a finished folder as a meeting, transcribes both tracks with whisper.cpp (D13), writes notes, todos, a vault note
and search chunks, and Katniss's Meetings view shows and drives all of it. **Step 2 (done, D21) is capture inside the daemon**
(A6.3), the bar widget talking to it (A6.2), the Island mirror, "Mark moment", auto-stop and the calendar (A6.10): they need a real
call on a headset to verify (D12), and the recorder script keeps working meanwhile.
Deviations from the A6 text, each easy to reverse:
- **No cleanup pass for English** (A6.6): when whisper says the meeting is English, the Haiku clean-up is skipped (it would only
  fix glossary spellings) and the glossary goes to the Sonnet notes call instead. Hindi and Hinglish meetings are cleaned (at most
  30 Haiku calls a meeting; an answer whose ids don't match is asked once more, then the spoken words are kept).
- **Audio is never deleted by Katniss on its own.** `meetings.keep_audio_days` is read but not enforced, because deleting the
  user's recordings is the user's call; "Delete the recording, keep the notes" in Katniss does it per meeting.
- **No speaker names yet** (P-D14 not decided): `me` is "Me", `them` is "Them".
- **whisper.cpp lives in `~/.local/share/katniss/whisper/`** (built from `cb4da34` with Vulkan; the build tree is
  `~/.cache/katniss-build/whisper.cpp`); its path is `meetings.whisper_bin`. The daemon sets `LD_LIBRARY_PATH` to that folder
  when it starts the child.
- **Transcription waits for AC or a battery of at least 50 %** (§1.4); "Transcribe now" in Katniss (or `katniss meeting retry
  --now`) skips that for one meeting.
- **Calls are detected by themselves and recorded without a calendar match** (the human asked for it, 2026-11-24; A9.3 said
  "never auto-record without a calendar match", which needs the calendar of A6.10 that doesn't exist yet). `meetings.auto_detect =
  "auto"` (set in `~/.config/katniss/config.toml`, backup `config.toml.bak.almanac-*`): when a browser, Slack, Zoom, Teams or Discord
  holds a *running microphone stream* in PipeWire for 6 s, the daemon starts the bar recorder; it stops it 30 seconds after the stream
  is gone (first 2 minutes, which was too slow in the first real call), and only if it started it itself. Stopping by hand is respected until the call ends. The Island says "● Recording …" while
  it runs. A browser microphone stream for something that isn't a call (dictation) records too, until 30 seconds after it ends;
  recordings under 45 s are dropped. **This records other people's voices without asking them: use a headset, and say so on calls
  where that matters.** `ask` (the default for everyone else) only shows "A call looks to be on". Turn it off with `auto_detect =
  "off"`. The app list is `meetings.detect_apps`.
- **After a meeting the person reviews it; Katniss never names people and only proposes tasks for the person** (human, 2026-11-24,
  after the first real notes named a person that doesn't exist). The notes prompt may not write a name unless the person typed it;
  tasks are for "Me" only, need a quote from the transcript that shows the commitment ("I will…"), are capped at 8 and are stored as
  **suggested** todos: nothing reaches the todo list until the person adds it. When the notes are ready an Island notice "Meeting
  notes ready to review" appears (for a week); its button opens Katniss's Meetings view in review mode: a form for who was there (typed
  names, split on commas) and a note, the notes, each proposed task (↵ adds it, Ctrl+⌫ discards, Ctrl+E edits), "Add all" and
  "Discard all", and "Done reviewing". The names and the note go into the meeting's search text ("Meeting with Sasha, Mara.
  Description: …") and the vault note, so "what did we discuss with Sasha on 21st November 2026" finds it (tested without a model).
  Typed names also join `people`, so later transcripts spell them the same way. The names are picked in a `tags` field (Katniss
  Phase 15): chosen names are capsules, typing searches the saved list (most used first), a name that isn't saved is offered as
  "Add …" and is saved when the form is. **The review completes by itself** once the form has been saved (even empty) and no
  proposed task waits for a yes or a no (also after the last task is added or discarded); "Done reviewing" does it earlier. Then
  the list shows the meeting without "Needs review" and the Island lets go. Needs Katniss Phase 15 (P-D43: an Island button can
  open an extension view).
- A silent window (peak below −50 dBFS) is never sent to whisper; a recording with no speech at all stops at "transcribing" with
  the reason, instead of producing empty notes.

## D21. A6 step 2: capture in the daemon, the calendar, speaker names (agent, 2026-11-24; sherpa-onnx approved by the human)
- **Capture is the daemon's** (`katnissd/src/capture.rs`, `katniss-audio::capture`): one `pw-record` per track, 30 s WAV segments, restart on a
  device change or a dying recorder, pause on sleep (a sleep over 15 minutes ends the meeting), 8 s proof that audio arrives, less than
  1 GB free refuses and 300 MB stops, both tracks quiet for 10 minutes stops with an undo for 5 minutes, a killed daemon's recording is
  saved from the audio on disk at the next start, "Mark moment". It replaces `scripts/katniss-rec` (D18), which is kept as a file but no longer used.
- **The bar widget follows the daemon** over its socket (`subscribe`): level meters, elapsed time, the processing step, grey when
  katnissd is down. **Deviation:** middle click discards after pressing it twice within 4 s (the Island's "Discard this recording?" is
  the other way to do it) and the right click opens Katniss's Meetings instead of a menu. The Island shows `● 12:41 title` with Stop /
  Mark moment / Discard and an Undo after a silence stop. `katniss setup keys` binds SUPER+ALT+R and SUPER+ALT+M (the human said yes; it backs
  up `bindings.lua` and adds one `require`).
- **Google Calendar** (A6.10): desktop OAuth client copied from Meetnotes' `client_secret.json` to `~/.config/katniss/google_client.json`,
  loopback redirect with PKCE, refresh token in the keyring (`secret-tool`), `calendar.readonly`. A meeting that starts inside an event
  (±10 min) takes its title. **The guests' display names are offered in the names field, never saved or put in the notes by themselves**
  (the human's rule: names are typed by the person). `auto_detect = "auto-calendar"` records only while an event is on.
- **Speaker names** (P-D14 → approved): `native/katniss-diarize.c`, built by `native/build.sh` against the sherpa-onnx C API (release
  v2.0.3, Apache 2.0) with the pyannote segmentation 3.0 model and a 3D-Speaker CAM++ embedding model (about 65 MB in
  `~/.local/share/katniss/sherpa/`). It is a child process per 10-minute window of the `them` track; voices are joined across windows by
  cosine similarity (0.60), ordered by speaking time, and the lines are labelled "Speaker N". The person names a voice in the review
  (a `tags` field over the saved names); the name goes on its lines and the voice joins that person's voiceprint (averaged), and a later
  meeting names a voice by itself at cosine 0.75. Not a Cargo dependency, so nothing in `Cargo.toml` changed.
- **Daybook**: a `## Meetings` section (time, title, the typed names, summary, decisions, link) is written from the database, not by the model;
  a day with meetings gets a new evidence hash, so it is amended once (one Sonnet call per such day within the 7-day amend window).
- **Retention**: `meetings.delete_old_audio = true` deletes the recording of a done and reviewed meeting after `keep_audio_days`; off by default.

## D22. Time and a daily work log on todos (human, 2026-11-25; the agent built it before A8 at the human's request)
The human asked for daily work logging and time tracking on todos, to be filled from Jira later (A12) and available for todos
made by hand. Chosen: (1) **both a timer and typed entries**: start/stop a timer on a todo (Katniss `Ctrl+T`, the Island Stop
button, `katniss time`) and add or edit entries by hand (`1h 30m`, `45m`, on any day); (2) **entries are per day, on a todo,
with a note** (what was done); a *Work log* view lists a day with its total; (3) built **before A8**.
Rules: one timer at a time (starting another stops the first); only open or waiting todos can be timed; finishing or dropping a
todo stops its timer; a timer under 30 s is dropped; an entry is 1 min to 16 h; a timer stops at the last input after
`worklog.idle_stop_minutes` (default 15, 0 = never) of idleness, unless a call is being recorded, and when the laptop goes to
sleep, and the person is told once ("Timer stopped because you were away") with a button to add a note; notes are redacted like
every stored text; nothing is logged by a model or without the person. Entries have `source` (`timer`, `manual`, later `jira`)
and `external_id` so a Jira worklog is the same row and is never sent or fetched twice. Table `time_entries` (migration 11).
**Not built, on purpose:** the *suggested entries* (Katniss drafting "you worked 2 h in ledger today" from sessions, commits and
meetings for the person to confirm) wait for A9.4's time per project, which they need to be right; Jira worklog sync is A12;
the Daybook does not show time yet.

## D23. No Google Calendar (human, 2026-11-25)
The human does not want Google Calendar in Katniss: Katniss records the calls itself and names them (`Call HH:MM`, or the title the
person gives), so a calendar adds nothing. **Removed:** A6.10 (OAuth, keyring token, `calendar_events`, the 10-minute job, `katniss
calendar`), meeting titles and guest names from events, the `meetings.auto_detect = "auto-calendar"` mode (now `ask | auto | off`),
`sources.calendar`, A9.3's "calendar match" confidence (a call is detected from the microphone stream alone) and the Today view's
calendar list. Migration 12 drops the table, `meetings.calendar_event_id` and the job. **Gmail** will be built later as its own
integration (Google sign-in then, with its own client), not through this code. `~/Projects/meetnotes` and its data and config were
deleted at the human's request (that included an old Google token and client file).

## D24. A12 comes before A8: integrations without an agent, and a Settings page (human, 2026-11-25)
The human wants the next phase to be **Jira, Slack and Gmail integrations that do not depend on any agent, plus a Katniss Settings page**
that sets the primary and backup agents and manages the integrations, **before the MCP server (A8)**. Chosen: all three integrations in
this phase (Gmail included); selectable agents are **Claude Code and opencode**; for Slack the human asked to use "the Slack MCP the agents
use". Recorded as: (1) *agent independent* = each integration calls its service itself, and the model only classifies, with any agent
as primary or backup; (2) Settings is a Katniss view that writes an overlay `settings.toml`, not the hand-edited `config.toml`;
(3) **Slack goes through an MCP client inside Katniss to the human's existing `slack-mcp` (Slack Desktop session), read tools only**, which
**reverses the earlier "never Slack Desktop cookies" rule for this one tool**: the plan marks it for the human's confirmation at the start of
A12.3 (the alternative is a Slack internal app, which needs workspace-admin approval); (4) Gmail uses the existing Google OAuth client of
project `acme` after the human agrees to its copy, scope `gmail.readonly`; (5) Jira uses REST with the existing `jira-mcp` credentials.
Write-back to any service stays confirm-first (D19). A12 in `docs/PLAN.md` has the tasks and acceptance.

## D24 amendment (human, 2026-11-25): Slack tracking in the Daybook, and a Slack MCP for any agent
The human asked for (1) constant daily tracking of chosen Slack channels and people, logged into the Daybook by the end of the day, and (2) a
Slack MCP on this machine usable by any agent. Both are in A12.3b. Claude's own Slack connector cannot be used by Katniss (it is Claude's
sign-in); the transport question of D24 point 3 stays open until the start of A12.3 because tracking needs more than the existing
`slack-mcp` offers (since-timestamp reads, threads).

## D24 amendment 2 (human, 2026-11-25): primary is Claude; no MCP is attached to opencode; Katniss's MCP is the agent-agnostic one
(1) The human's own `slack-mcp` is a **reference** for building Katniss's agent-agnostic MCP (A8, with Slack tools that read Katniss's
local store), usable from any model. **Nothing is attached to opencode** (or to any agent's config) by Katniss: `opencode.json` is not
edited, and `SLACK_MCP_READONLY=1` was not added there. (2) The primary agent is **Claude Code**; opencode (provider/model such as
`acme-litellm/grok-4.7`) is the **backup**, and both can be changed in Settings later. (3) opencode is called directly for an
OpenAI-compatible provider, otherwise as `opencode run --standalone` with a private database (`docs/API-NOTES.md` §4); never through
opencode's background service, which would write Katniss's calls into the human's own opencode sessions. (4) A failing primary hands the
call to the backup (PLAN A12.1); before this phase only a rate limit or high usage did.

## D13. Speech engine: whisper.cpp large-v3-turbo q5_0 on Vulkan, Silero VAD (human, 2026-11-19)
The human chose speed now and tuning later over finishing the accuracy tests. Engine: whisper.cpp built with
`-DGGML_VULKAN=1` (spike used commit `cb4da34`), model `ggml-large-v3-turbo-q5_0.bin` (574 MB), Silero v5.1.2 VAD
(`ggml-silero-v5.1.2.bin`, `--vad`), language `auto`, 4 threads, each track (`me`, `them`) transcribed separately (A6.5).
Measured (A0.3, 10-min English call clip, machine under load): RTF 0.23, 234 MB CPU-side RSS. Rejected for now:
large-v3 (RTF 0.68), CPU-only turbo (RTF 0.89). **Deferred by the human:** WER/CER on Hindi and Hinglish, faster-whisper,
a Hinglish fine-tune, OpenVINO on the NPU. Revisit if real meeting notes come out poor; the model path is config
(`meetings.model`), so swapping it needs no code change.

## D12. Capture: two `pw-record` streams, restart-and-stitch, no echo-cancel (human, 2026-11-19)
Mic = default source, speakers = default sink monitor, each a `pw-record` stream; when the default device changes or a
recorder dies, that track is restarted and its segments stitched by wall-clock name (what `scripts/katniss-rec`, D18, does).
No `libpipewire-module-echo-cancel`; a headset is recommended for clean tracks, and A6.5's echo removal drops `me` copies of
remote speech. Still to verify on a real call: Bluetooth A2DP→HFP switch and suspend mid-recording (gap measured and logged
in PROGRESS the first time it happens; no separate spike).

## D15. Idle detection via Wayland `ext-idle-notify-v1` (human, 2026-11-19)
New dependencies approved for this: `wayland-client`, and `wayland-protocols` (feature `staging`), which carries the
generated `ext-idle-notify-v1` bindings that `wayland-client` alone lacks. A helper thread in `katnissd` reports
`IdleStart`/`IdleEnd` (A1.3); logind's `IdleHint` isn't used (Hyprland doesn't set it without hypridle).

## Proposed

- **P-D14 Speaker diarization with sherpa-onnx** (new dependency).
- **P-D16 Default output script for Hinglish**: romanized (recommended) vs Devanagari vs as-spoken.


## D25. One agent-agnostic MCP with everything in it; agents can ask, never send (human, 2026-11-25)
The human asked for the MCP to be built fully and merged: every capability and everything Katniss has access to reachable by any
agent, provider- and model-agnostic ("point any model to its MCP"). Recorded as: (1) `katniss mcp`, stdio, tools only, a thin client of
`katnissd` (`docs/MCP.md`); (2) reading is unrestricted (the stores of Slack, Gmail and Jira only hold what the person chose to
follow); (3) agents may change Katniss's own data (switch `mcp.allow_writes`, default on) and may start recordings only if the person
allows it (`mcp.allow_recording`, default off); (4) **an agent can only create previews: mail and Jira writes (D19, D24) are sent by the
person's ↵, and the daemon refuses confirm, discard, settings, sign-in, purge and Inbox resolution on any agent connection**;
(5) results are redacted again and capped at 20 KB; (6) registering the server in an agent's config is opt-in per agent
(`katniss setup mcp --agent X --apply`), never done by Katniss on its own.

## D29. Change with AI: say what should change, one ↵ makes the diff (human, 2026-11-26)
The human asked for an AI way to control each task from inside Katniss, Katniss-only or Jira-synced: type what they want ("add this
time log", "add this commit from the project") and the model (Sonnet 5.5, changeable in Settings) updates the task in Katniss and, for a
Jira task, in Jira too. They said this "use AI to control" pattern will be repeated for other things. Chosen by the human: (1) every
proposed change, Katniss's and Jira's, is shown as a diff first and **one ↵ makes all of it** (D22 and D25 stand: nothing is logged or
sent without the person); (2) the key is **Shift ↵** (Katniss's global tertiary slot) on every view that offers it; (3) **one structured
call** with the context Katniss gathers, no tools, so the backup agent works too; (4) the pattern is specified in **Katniss's design
system** (docs only, Katniss branch `ds-change-with-ai`). Recorded as PLAN A16: a generic engine in the daemon (adapters per kind,
todos first), `llm.models.act` (default `sonnet`), migration 15 `todo_links`, and no `act_*` op for agents (it spends the subscription
and its ↵ sends to Jira).

## D26. Social publishing, LinkedIn and X first (human, 2026-11-26)
The human wants Katniss to post what they build in public, in a persona of their own, so they don't handle social media by hand. The
first three steps, in their order: (1) connect **LinkedIn and X** (X is paid, so it is an option ticked per post); (2) post text
**written by the human or AI-assisted**, with **images or a video the human picks** (no AI-made media for now); (3) build the human's
**persona** (profiles; the default is `dev`). Instagram and YouTube come later; GitHub is not treated as a social platform. Recorded
as PLAN A15. Every post is sent by the human's ↵ (LinkedIn's API Terms §3.1 forbid automated posting; X treats unapproved posting as
an automated account); agents can only draft (D25). See D27, D28.

## D26 amendment (human, 2026-11-26): no past posts; a new X account
The human is making a **new X account** for this, and their LinkedIn account has a profile description but **no posts**. So there is no
archive to learn the voice from: the persona (A15.3) is built from the LinkedIn profile text, the human's public writing (READMEs and PR
descriptions of public projects), a few posts by others pasted as references (never copied), the interview with two or three quick posts
the human writes, and two calibration rounds; the human's edits to sent posts carry it from there. The X developer app is created under
the new account so it owns the app it posts with.

## D26 amendment 2 (human, 2026-11-27): LinkedIn only for now
"Let's build the system with LinkedIn only for now, can add other stuff later." A15 is built for **LinkedIn alone**: connection,
posting (text, images, video), the AI modes and the persona. X moves to A15.5 (later) with Instagram and YouTube; its setup steps, API
notes (§6) and D28 stay written for when it comes back. The code keeps the platform as a column and a parameter (posts, targets,
accounts), so adding X later is a new connector and a new target, not a new design. Nothing about X is built, tested or shown until
then.

## D27. Posts made from Katniss's data use public projects only; chosen during onboarding (human, 2026-11-26)
A per-project switch `projects.public`, default off. The human picks the public projects in the social onboarding (A15.1), and can change
them later in Settings or with `katniss projects public <project> on|off`. "About a feature" and the persona's material use only public
projects; the leak check warns when a post names a project that isn't public. D2 stands: projects stay the only partition; this is a
property of a project, not a work/personal split.

## D28. Katniss's own X spending cap, $5 a month (human, 2026-11-26)
`social.x.monthly_cap_usd = 5` (about ₹470) by default, plus the spending limit in X's console as a backstop (reported as not always
enforced). A send that would cross the cap is refused with the reason; the human raises it if they want.

## D30. Voice assistant: speech-to-text is chosen by a real-time benchmark (human, 2026-11-27)
The human doubted that large whisper is fast enough for spoken requests and asked for real-time benchmarks. The first numbers
(PLAN A17.4) agree with them: large-v3-turbo as the meetings run it takes 4.6 to 8.4 s for a 3 to 13 s request, because whisper always
encodes a 30 s window. The engine is chosen from measured latency *and* accuracy on the human's own recorded requests (spike S1, PLAN
A17.7). Hindi and Hinglish must work, which Parakeet v3 alone cannot do.

## D31. Who confirms: the person, by ↵, a click, or a spoken yes (human, 2026-11-27)
The model never confirms. The person confirms a preview with ↵, a click on the Island, or a spoken yes ("yes", "send it", "haan") that
the host matches itself while the preview is on screen. A spoken yes counts for local, system and outside actions (Slack, mail, Jira);
social posts (D26) stay ↵ in Katniss only. **Amended by D57 (2) (2026-11-30)** for the director: she may answer the preview in
front from the person's own words in any wording, only within the turn those words started.

## D32. Katniss gets full access to Slack (human, 2026-11-27)
The human: "Give katniss full access to slack." Recorded as: the assistant may read any conversation live (not only the followed ones),
search all of Slack, and send, reply in a thread, DM and upload as the human, with every send shown as a preview first (D31: a spoken
yes is enough). What is *stored* and written into the Daybook stays the followed list (A12.3b). The transport stays the human's
`slack-mcp` on the Slack Desktop session (D24): the reading instance keeps `SLACK_MCP_READONLY=1`, and a second instance with the write
tools is started only to send a confirmed action. Reactions and edits need new tools in `slack-mcp` (the human's own tool); they are
covered by this decision and added at build time with a backup.

## D33. Katniss's search results go to the AI (human, 2026-11-27)
The human: "Whatever katniss-panel searches results should be given to me via AI." The assistant may pass the results of Katniss's searches
(files with their matched passages, apps, snippets, the calculator, system commands) to Claude, which answers from them. Redaction
(§1.6) runs first, and files with secret names (`.env*`, `*.pem`, `*.key`, `id_*`, `credentials*.json`, `secrets.*`) go by name only.
**Clipboard history stayed out** here (a §1.10 non-negotiable); the human then allowed it explicitly: D38.

## D34. Spoken replies (human, 2026-11-27)
The assistant speaks its replies, generated on this machine. The engine is chosen by the same kind of benchmark as D30 (time to first
sound, quality in English and Hindi). The recommended runtime is sherpa-onnx (already approved in D21), which runs Kokoro and Piper
voices, so there is no new library. The rules are in PLAN A17.5.
**Amended by measurement (2026-11-27, spike S1b):** sherpa-onnx ≥ 2.0 no longer contains espeak-ng, so its Kokoro speaks only words in
its English lexicon and its Hindi voices produce noise, and Kokoro runs at about real time on this CPU (≈ 2 s before the first sound).
Piper's standalone binary speaks English and Hindi correctly with the first sound in 0.12–0.39 s. Proposed as P-D37.

## D35. Katniss's tools are reached through Katniss (agent, 2026-11-27, the human said "as you see fit")
Katniss calls Katniss's socket for the assistant. There is no Katniss change, and Katniss stays free of Katniss code. A generic
`katniss-panel mcp` for any agent stays a possible later Katniss decision.

## D36. Push-to-talk now, a wake word later; conversations kept 7 days (human, 2026-11-27)
Hold Super+Alt+Space to talk (written to `~/.config/hypr/katniss.lua` after asking). Conversations are kept redacted for 7 days and
never go into the vault or the index. **Later the human wants a wake word** ("hey …", like "Hey Siri"): PLAN A17.9 plans it, and the
capture layer is built from the start to take either trigger.

## D37. Spoken replies with Piper's standalone binary, English only (human approved, 2026-11-27)
Piper 2023.11.14-2 (rhasspy/piper, MIT; it bundles espeak-ng, GPL-3, and onnxruntime 1.14) runs as a child process of the voice
helper, not linked. One voice: **`en_US-lessac-medium`** from rhasspy/piper-voices v1.0.0 (about 63 MB, in
`~/.local/share/katniss/models/piper/`); the human wants **only English for the speaker**, so replies are spoken in English whatever
language the request was in, and no Hindi voice is installed. Measured: first sound 0.12–0.35 s with the voice loaded, 0.48–0.61 s
cold (PLAN A17.5). Upstream is archived (its successor, OHF-Voice/piper1-gpl, is GPL and Python-first), so the binary is pinned and
kept as it is. Not chosen: sherpa-onnx 2.0.3 with an external phonemizer (a system `espeak-ng` package and more code), and Kokoro
(about real time on this CPU). The same day the human also approved a Haiku run of spike S2: the assistant stays on Sonnet (A17.3).

## D38. The voice assistant may read the clipboard history (human, 2026-11-27)
Asked whether clipboard history should go to the AI too (D33 kept it out), the human said: "Allow it." This changes a non-negotiable
(CLAUDE.md, PLAN §1.10) for **the voice assistant only**: when a request is about the clipboard, the assistant may fetch matching
entries from Katniss (`clip_query`, ≤ 20 entries, text ≤ 2 KB each, redacted again by §1.6; images and files by kind, source app and
name only) and pass them to Claude, and may paste, copy or pin an entry; deleting one is confirmed first, and clearing, pausing and
importing stay the person's. Katniss's own capture rules still apply (password managers' copies, card numbers, keys and tokens are
never stored; one-time codes expire after 2 minutes). Clipboard text is never indexed or written to the vault; the conversation log
keeps it redacted for 7 days like any reply. Agents on Katniss's MCP still get no clipboard tool, and window titles still never leave
the machine.

## D39. Spoken requests are English only for now; names and keywords must come out right (human, 2026-11-27)
After S1's accuracy half (21 requests the human recorded: 10 English, 8 Hinglish, 2 Hindi, 1 of their own), every engine got English
right and none got Hinglish or Hindi right (forced English translated or made up words, auto and forced Hindi wrote Devanagari that
garbled English words, Parakeet returned nothing). The human: English only for now, Hindi can wait, but names and other keywords must
work. Recorded as: (1) the assistant listens for English; Hinglish and Hindi are not supported in this phase, and a request that comes
out as nonsense gets "I didn't catch that" with the transcript on the Island, not a guess; (2) names and keywords get three layers:
whisper's vocabulary prompt where it doesn't loop (PLAN A17.4), a deterministic cleanup before Claude (repeated sentences and words
dropped; near-misses snapped to a known word, by spelling or by sound, only for words whisper took for names; a number that belongs to
exactly one known Jira key becomes that key), and Claude given the same vocabulary plus `resolve` (**(2) amended by D56**: the deterministic snapping of near-misses is retired;
the model fixes names from a knowledge reference it wrote itself; the ears keep only the non-semantic cleanup: repeats dropped,
noise rejected); (3) Parakeet is dropped and its
model deleted. Hindi comes back later with a model trained on Hinglish (to be measured then), not with these. This replaces D30's open
engine question; D30's rule (chosen by measurement) stands.

## D40. Every feature is built to be voice-controlled (human, 2026-11-27)
The human: "every new feature building going forward should be written in a way that it could be voice controlled", and next, a
capability check of everything, so that whatever can be done through the UI in Katniss and Katniss can be done by voice. Recorded as:
(1) the rules V1–V12 in `docs/VOICE.md` (an op behind every action, a capability entry or a reasoned exclusion, speakable arguments,
"this" as context, classes with person-confirmed previews for `outside`/`system`, undo, safe repeats, a spoken `said` reply, filtering
lists, progress in words, privacy by class, fake-model tests), binding through `CLAUDE.md` and PLAN §1.11; (2) the inventory
`docs/CAPABILITIES.md`, filled by the capability audit and kept current with every feature; (3) Katniss's half, generic and AI-free
(every user-facing action is a socket op), added to Katniss's own `CLAUDE.md` in Katniss's repo; (4) what stays `person-only` (D25, D26)
and mouse-only actions are listed with their reason, never left as silent gaps.

## D41. Nothing is off limits by voice (human, 2026-11-27)
After the capability audit (`docs/CAPABILITIES.md`), the human: "lets just fix everything, my main goal is complete control over
katniss-panel and katniss using voice so nothing is really off limits." Recorded as: (1) **every** user-facing action in Katniss and Katniss
becomes a capability of the voice assistant, including what D25 and D38 kept as the person's: settings, sign-ins, purging,
confirming and discarding previews, Inbox answers, backfills, clipboard clear/pause/import, Katniss's settings, hotkey, index control and
model download. Only what is not an action stays excluded (handshakes, event streams, the extension and panel wire, paging); (2) the
model still never confirms alone (D31 stands): `outside`, `system` and `spend` capabilities, and the former person-only ones, are
previews or questions that the person answers by voice ("yes", "send it"), ↵ or a click, matched by the host; so a spoken yes is all
that is needed and nothing is out of reach, but a misheard sentence alone can't send, delete or change a setting; (3) this is the
**voice assistant's** scope (A17.3's assistant connection); agents on the MCP keep D25 as it is; (4) the gaps of the audit are all
fixed, in Katniss and, for Katniss's ops, in Katniss's own repo under its rules (generic, AI-free). Supersedes, for the assistant only,
D25 (4) and D38's "stay the person's" list. Proposed by the agent and stated to the human with the two choices above: the human may
still ask for confirmations to go too.

## D42. Katniss gets full Slack and Jira control (human, 2026-11-27)
The human: "I want Katniss to have full Slack and Jira control, not just some control. Our MCPs already have this, Katniss should also
have this." Recorded as (PLAN A17.2, A17.10): every tool of the human's `slack-mcp` (13) and `jira-mcp` (37) is a Katniss capability,
reached by Katniss starting those servers itself (no new dependency); reads run, writes are previews the person confirms (D31, D25 kept:
the model never confirms), deletes are `system` class. One request may chain several connections (Slack → Jira → T3) into one combined
preview, answered all at once or per action. The coverage test places every tool those servers list, so a new tool is never a silent gap.
This widens D32 (Slack) and adds Jira create/sprint/link/assign/estimate/version/delete beyond A12.2's sync and write-back.

## D43. T3 Code by voice, built later (human, 2026-11-27)
The human asked whether the voice assistant can drive T3 Code ("open the thread which deals with authentication in acme project",
a one-line status, then "ask it to add MFA feature") and said to add it to the voice plan, to be built later. Recorded as PLAN A17.10:
Katniss calls T3's own `t3` CLI (`thread list/show/start/send`, `app`) as a child process, with no T3 change and no new dependency;
reading threads and opening T3 run at once, and sending or starting a thread is a preview the person confirms (D31). It comes after
A17's core (A17.8 item 8), with spikes T0–T3 first; stopping a run and answering a thread's approvals stay excluded until T2 finds a
way from outside T3.

(Numbered D41 on its branch; renumbered at the merge because D41 "nothing is off limits" landed first.)

**Changed by D50 (2026-11-29):** the transport is T3's outside-agents MCP endpoint, not the `t3` CLI, and the plan is PLAN A19.
Stopping a run and answering a thread's questions are reachable now; approvals still are not.

## D44. The assistant understands from context, hears only the person, and talks like a person (human, 2026-11-28)
The human: "make assistant more intelligent than just transcribing my voice and doing tool calls, it should be able to understand what
I am saying based on context of this system … recognize my voice so that I am in middle of a crowd and say something it acts on my
voice only … its reply and its confirmation of asking me things should be intelligent and human like", then: "when i give a command,
it should behave like a human, that means acknowledgement, constant updates on what it is doing and proper human like conversation."
Recorded as PLAN A17.11: (1) **context**: the model gets the doubt (what was heard, what the cleanup changed, the weak words), a picture
of the last 15 minutes of the person's work gathered while they speak, memory search for older things, and the conversation so far;
corrections ("no, Sasha") are kept as the person's own aliases for the cleanup and `resolve` (**amended by D56**: kept by the model
in its own memory, which the person can see and edit, and folded into the knowledge reference); the speech engine's word list follows
what is on screen and recent, **on this machine only** (window titles may bias recognition locally and are never sent: §1.10 holds);
(2) **only the person's voice**: a speaker check with the D21 models (sherpa-onnx, CAM++; no new dependency) against a voiceprint
enrolled from the person's own `me` tracks of recorded calls; other voices are dropped before transcription; a spoken "yes" and the
wake word pass the same check. A voice match is not a password, so D31's previews stay. Overlapping speech (someone talking over the
person) is a separate model and a separate approval, only if the check falls short; (3) **like a person**: an acknowledgement within
a second, spoken updates while it works, short confirmations that name the content and accept edits ("yes, but say staging"),
specific questions with its best guess. Measured first, on the person's data (spikes S3–S6), like the rest of A17. Proposed by the
agent; the human asked for it to be planned.

## D45. The assistant is Katniss, with a female voice (human, 2026-11-28)
The human: "I need a female voice, the voice assistant will be named 'katniss' inspired from JLaw's character in hunger games, so i am
aiming for that." Recorded as: (1) the assistant's name is **Katniss**: the Island, the Katniss view's title, its replies and the default
wake word (A17.9: "Katniss" or "hey Katniss", measured as A17.9 says before it is turned on); (2) **a female voice with that character**
(calm, low, steady, a little dry), chosen by the human's ear from stock voices in spike S6 (Piper's female English voices first, as
D37's engine, and Kokoro's for comparison). It is not a copy of the actress's voice: no voice is cloned from a real person; (3) the
**manner** is the character's, written as rules for replies (A17.11): direct, few words, honest when unsure, warm without fuss, protective
of the person's time; no lines from the films and no role-play. Supersedes D37's choice of `en_US-lessac-medium` once S6 picks a voice;
D37's engine (Piper's standalone binary), English only and the measured speeds stand unless S6 shows Piper has no fitting voice, in which
case the human decides between a slower voice and a different engine.

## D46. Qwen3-TTS is a native dependency for Katniss's voices; twenty personalities (human, 2026-11-28)
The human: "if qwen can be used for real time voice with reasonable resource consumption we can make it a native dependency.
I want to build a catalog for about 20 voices, each with distinct personality." Measured first (PLAN A17.11, S7): warm, the
0.6B model speaks 45 s of audio in 41 s at half of one CPU core, ~187 MB of process memory plus ~2.3 GB of shared GPU memory
while loaded, 0 % CPU idle; it loads on demand and exits after five minutes without a line (D4's rule), so that was judged
reasonable and the dependency taken: predict-woo/qwen3-tts.cpp (MIT) at a pinned commit with `native/qwen3-tts.patch`
(streaming for a cached speaker), the warm driver `native/katniss-tts.cpp`, GGML with Vulkan, built and installed by
`native/qwen-tts.sh` like `katniss-diarize` (no Cargo dependency); model Qwen3-TTS-12Hz-0.6B-Base Q8_0 (Apache-2.0). The
twenty voices are designed from descriptions in words with the 1.7B VoiceDesign model (offline, converted once with a
PyTorch venv in the build cache) and never cloned from a real person; they join `assistant.voice` beside Supertonic and
Pocket, which stay as the light, GPU-free choices. The default stays Supertonic (works without the GPU install).

## D47. One project named Katniss: Almanac and Trowel join it (human, 2026-11-28)

**Decision.** Almanac, Trowel and the voice assistant are one project and one repository, `katniss`, so every next step is
built with the whole system in view. Katniss is the project's name and the assistant's. Almanac becomes Katniss's memory
(`katnissd`, `katniss`, `katniss-*` crates, `~/.local/share/katniss`, `~/.config/katniss`); Trowel becomes Katniss's panel
(`katniss-paneld`, `katniss-panel`, `katniss-worker`, `katniss-panel-*` crates, `~/.local/share/katniss-panel`, QML module
`Katniss`, shell plugins `io.github.thakurious.katniss` and `katniss-bar`). Both histories are kept (Trowel joined by an
unrelated-history merge after its top-level files moved to `docs/panel/`). The names Almanac and Trowel are retired
everywhere except historic logs and real backup file names.

**Why.** Three projects made the assistant speak of "Almanac" as a tool she used. She should think and speak as the system
itself, with first-party access, and agents working on it need the full context in one place.

**What changes.** The product rule "Trowel stays standalone and AI-free / Trowel free of Almanac-specific code" is
retired; the module boundary stays (two daemons, the extension protocol between them), so the panel still runs without the
memory and search without the model. What the model reads names no product (a test enforces it). Screens name things by
what they are ("Work", "Agents and integrations", "Voice"). The vault's region markers become `katniss:`; the old
`almanac:` markers are still read and are rewritten when a region is next written. Trowel's own decisions stay in
`docs/panel/DECISIONS.md` as "panel D<n>". The two GitHub repos stay as they are (not archived) until the human says.

## D48. The Island is Katniss's animated face while she listens and talks (human, 2026-11-28)

**Decision.** A17 gains a phase, A17.12: during a conversation the Island grows from its pill into a living, animated bar that
follows the person's voice while listening, breathes while she works, glows with her own voice while she speaks, shows her words
as they are said, and folds back when done; optionally a thin screen-edge glow. It is in the spirit of the newest phone
assistants but with our own look: colours from the Omarchy theme, shapes and motion from the design system, nothing copied.
Design system and spikes first (I1 light performance, I2 edge glow, I3 sound sync); it stays still and silent in recorded calls
and Do Not Disturb, honours Reduce motion, and older panels keep the plain activity.

## D49. Live model calls in evaluation runs (human, 2026-11-28)
The human: "feel free to use llm calls in testing, that would give more realistic results instead of fake claude."
Recorded as: (1) **opt-in live evaluation runs** may call the real model (`claude -p` on the subscription) to judge how
Katniss behaves and sounds: real wording, variety, timing, round trips, and an LLM judge of naturalness. They run only when
asked for (for example `KATNISS_LIVE=1` and ignored tests or a `katniss assistant eval` command), never in plain `cargo test`
or CI (no sign-in there, and routine runs must not spend the subscription), and each run reports its model-call count and
the five-hour use before and after. They use the assistant's account (`assistant.claude_config_dir`), and stay under the
usage guard (stop at 60 % five-hour use). (2) The deterministic tests with the fake `claude` stay: they are what proves
the gates (nothing sent before the yes, sent once, the model never confirms) on every build. (3) A live run stays a
try-out (`dry_run`) unless the human asks otherwise: nothing is changed or sent from the person's real accounts.
Changes CLAUDE.md's "No LLM calls in tests" for these runs only.

## D50. T3 Code through its outside-agents MCP; no fork (agent proposed, human agreed, 2026-11-29)
The human asked whether to fork T3 Code to get full control of its threads and projects, keeping upstream updates and security
fixes. Checked (source `pingdotgg/t3code` `d1a1ede5`, MIT; the live server): T3 already ships an official MCP endpoint for outside
agents (`/mcp`, OAuth with PKCE, 30-day sign-ins, an access level the person picks) with nearly every thread and project action, the
questions agents ask, stops, PRs, and an events stream (a run settled, a thread needs input, a PR woke). A fork would track a
codebase of ~34 000 files that took 50 commits in about five hours on 2026-11-28, and every merge conflict would delay security
fixes. Recorded as: (1) **no fork**: Katniss is an outside client of T3's MCP, written with `reqwest` (no new dependency), every T3
tool placed by the coverage test; (2) what T3 keeps from outside clients (answering permission approvals, deleting threads, turn
undo, scripts) stays excluded, and the human may ask T3 for it (A19.10); Katniss offers to open the thread instead; (3) running T3
headless (`t3 service`) is off by default and Katniss turns it on or off when the person asks (a `system` preview), bound to
127.0.0.1, after spike T7 (the human, 2026-11-29); Katniss signs in with **Full access** (the human); (4) supersedes D43's transport; A17.10 is
replaced by PLAN A19. The model still never confirms (D31): starting, sending, stopping and removing are previews.

## D51. Katniss does several things at once (human, 2026-11-29)
The human: "it should remain active and monitor its progress for response and at the same time I can ask it to send a message on
slack … it should have the ability to handle multiple conversations with me", and to split it from the T3 plan. Recorded as PLAN
A18: (1) several streams of conversation may think at once (see (6)), replacing the `busy` refusal; (2) **tasks**,
kept in the database, watch things after a turn ends (a coding run, a PR, a Slack reply, a Jira issue, a reminder), driven by events
and synced stores, never by the model; every coding-agent send is watched without being asked; (3) **one floor**: exactly one
question or preview is on the Island, and a bare spoken yes confirms only that one, within 60 s of it being said, so a yes can
never land on the wrong preview; (4) **announcements with manners**: never over the person, over her reply, during a recorded call
or Do Not Disturb; batched at a pause; quiet rules by voice; (5) **drafts** for dictating long prompts over several holds of the
key. **Answers of 2026-11-29:** (6) as many streams at once as the machine carries ("separate streams of conversations inside
Katniss which Katniss can orchestrate"): `assistant.streams_max` is measured, not fixed at two; (7) **armed actions are approved**:
"merge it once CI is green" is confirmed once, now, and runs once when the condition holds, asking again if what it would do changed
since the yes; the condition is checked by code, never by the model. This extends D31 (the yes may come before the moment it
applies). Such requests come as ordinary speech; she says them back in one sentence; (8) she announces what she is handling (what
she started or sent, and what she was asked to watch), unless the person widens it; (9) a run's spoken summary is written by the
coding agent itself (`outputSchema`). **Amended by D56 (2026-11-29):** (1) and (6) become topics inside one session the model
directs, with long work (tasks, coding runs, watches) still running beside it and reporting back; the host no longer routes
requests between streams; (2), (3) (now the visible topic's), (4), (5), (7), (8), (9) stand. **(9) superseded by D61
(2026-11-30).**

## D52. Screenshots and images may go to a coding-agent thread when the person asks (human, 2026-11-29)
Asked whether a screenshot or a copied image may be attached to a T3 thread, the human: "Allowed." Recorded as: the screenshot, image
or file the person names ("my last screenshot", "the image I copied") is attached to that thread (A19.3), shown as a thumbnail in the
preview, only on request and only that one. Katniss's own model still sees only its name, kind and time. Amends §1.10 and VOICE V11
for this path only; window titles stay on the machine.

## D53. Root actions by voice (human, 2026-11-29)
The human: "I need to give katniss sudo access." Recorded as PLAN A20, the agent's proposal: her model never gets a root shell.
(1) Named root actions (system services from a set, repo packages, removable drives, time zone, the journal) run through our own
root helper `katniss-root`, allowed by one sudoers drop-in without a password, so a spoken yes on the preview is enough; the helper
checks every argument and refuses anything else; (2) any other root command is shown exactly and run with `pkexec`, so the person
types the password in the system's dialog each time; a spoken yes alone never runs an arbitrary root command; (3) the lock screen,
bootloader, PAM, sudoers beyond the drop-in, users and partitions are refused. The human may widen (2) to a spoken yes; the agent
recommends against it, since the command line is written by the model.


## D54. Her voices are Qwen's personalities, with one Supertonic backup; speech styles, no sound effects (human, 2026-11-29)
The human, after listening: "the katniss qwen ones are just so much better than supertonic one … we might as well drop
supertonic … and only work with qwen personalities and customizations", then "in katniss voice selection … all of it can
remain qwen and its variations with just one basic supertonic backup. Also free up spaces from removing all the caches we
can remove." Earlier the same evening: "The sound effects are not something for which I wanna sacrifice the speed for,
however the speech styles such as sarcastic, funny, whispering etc is something I would want to incorporate when needed.
Only use it tastefully where it fits, not always." Recorded as:
(1) the voice catalog is the twenty Qwen3-TTS personalities and one Supertonic voice (`supertonic-4`, labelled as the
backup); Pocket and the other Supertonic styles are removed; **the default voice is Katniss** (`qwen-stoic`), replacing
D46's "the default stays Supertonic";
(2) the Supertonic backup also speaks whenever her chosen Qwen voice can't start (its files missing, the GPU helper
failing), so she is never silent; it needs no GPU;
(3) speech styles (`voices::STYLES`: sarcastic, happy, whispering, surprised) are spoken by a Chatterbox Turbo clone of her
Qwen persona (chatterbox.cpp, MIT; installed by `native/chatterbox-tts.sh`), only for the rare sentence she tags, rendered
while the sentences before it play and said plainly if not ready in time: at most one sentence a turn, one every four
turns, never the first sentence; offered only with a Qwen voice;
(4) non-verbal sound effects ([sigh], [laugh], …) are not used: they made her slower for little gain.
Measured first: PROGRESS 2026-11-29 (Qwen Katniss live: first word 0.71 s, answer 5.5 s, slow-turn silence ≤ 3.1 s;
≈ 190 MB RAM + ≈ 2.3 GB GPU memory while loaded, unloaded after five idle minutes; styles on with no change in speed).

## D55. The Island becomes her console (human, 2026-11-29; the details are the agent's proposal, PLAN A21)
The human: results, not names ("shows me the results actually with the Jira tasks … doesn't have to match the voice … tables"),
an Island that "can stretch as much as needed", "redesigned like a chatbot UI" because after A18 it becomes "my only way of
interacting with Katniss"; "another tab" per unrelated request, switched by voice ("show me what happened with the Slack task");
"intelligent and self aware"; a prompt written for "direct and to the point" text that is "more detailed" than the voice;
"an orchestrator which I can control via voice". Recorded as PLAN A21: (1) every answer may carry a **card** for the screen,
shown in the Island, not paced to her voice; the voice stays short (A17.2's spoken part); (2) **results are drawn from the
turn's tool results** (`results` blocks naming a call), never retyped by the model, and cost no extra model request;
(3) the Island grows to fit (up to 70 % of the screen height, three widths) and becomes a **console**: a chat of turns, an
input line, keyboard focus only when asked; this lifts A17.12's three lines and A17.5's 120 characters; (4) **one tab per
A18 stream**, switched by voice or keys; (5) **the visible tab holds the floor**: a bare yes confirms only what is on screen
(tightens A18.4 / D51 (3)); the view never switches tabs by itself: a background tab glows and counts, and the person
switches to it by voice or keys (**amended 2026-11-29 by the human** after using it: "when speaking results about a tab it
does not show that tab": the tab she is answering for, asking or previewing for comes to the front as she says it, and holds
the floor, unless the person chose a tab in the last 8 s); (6) the console **reports
what it shows** to the daemon, and her streams get it as context, so "the third one" and "only the overdue ones" work; filter,
sort and read-aloud are host ops with no model; (7) the console is her only screen, with A17.12's animated personality at every
size; the panel's Assistant view is retired. Supersedes A18.9.
**Answers of 2026-11-29:** (8) the talk key (Super+Alt+A) opens the console: hold to talk as today, a tap to type; no new
binding ("normal super alt a opens it … console is anyways my primary area to interact with Katniss and its size anyways
depends on the response"); (9) the sizes (up to 70 % of the height, widths 560/720/880, folding 45 s after last use) "work
for now"; (10) a finished background stream only glows ("I can switch to it via voice"); (11) "only console, with same
animated personality". **Amended by D56 (2026-11-29):** tabs are the model's topics, and the model drives the console (switch,
close, overview, filter, sort, read, scroll) through its tools; the host's word lists for the console and cards are retired; (1),
(2), (3), (5) with its amendment, (7)–(11) stand. **Amended by D57 (1) (2026-11-30):** her words in the console keep pace
with her voice when she speaks; the card still shows at once.

## D56. The model directs; Katniss is the middle-man (human, 2026-11-29)
After a night of real use by voice (PLAN A21's real-use rounds, the voice runs) and spike S1, the human: "do you think we can
solve the 'dumbness' of katniss more if we relied more and gave more power to claude itself … I am okay with more model calls as
long as it becomes as intelligent as when i talk to claude normally in chat but just with all our tools"; "once voice is
captured, almost every other thing can be driven by claude itself, that includes it knowing which tool to use, when to switch
tabs, fixing misheard sounds"; "the massive word list can just be a specific claude skill once it scans all my indexed meetings,
daybooks etc"; "can we give claude a little more power in a way that it also can control the console via katniss … 'lets go
back to the refund topic and continue there' … Imagine katniss's job only handling claude the tool access, the system
functionality handling (everything that it can do via UI - battery, system resources etc), and claude being the one using it
and guiding katniss as to what to say and what to do"; "as much power to agent as possible"; first-word speed is to be solved
later with custom engineering ("making katniss say certain things without model calls as she sends the work to claude").
Evidence: S1 (one Sonnet session at high effort, all tools, the host only relaying) held an 11-step conversation across mail,
Jira (a ticket created, commented, moved), Slack and todos, fixed every mishearing and chose every topic right, where the host's
routing split the same conversation into four streams and moved the wrong real issue.
Recorded as PLAN A22: (1) **the model directs**: every request goes, as heard, to one persistent session per day that decides
what was meant, which topic (tab) it belongs to, which tools to use and in what order, what to say and what to show, and drives
the console through tools; (2) **Katniss is the body and the rails**: ears and voice, everything the computer and the UI can do
as tools (D40's registry), the screen and a "now" block in every message, drawing the console, the knowledge reference, the
session's life, and safety; (3) **safety does not move**: redaction before anything leaves the machine (§1.6); outside, system
and destructive actions are previews only the person confirms (D31; the host matches a bare yes or no to the visible topic's
previews); the model never confirms; armed actions as D51 (7); (4) **the host's understanding is retired**: the orchestrator's
routing, the console and card word lists and the ears' name snapping go; what stays deterministic is only what must be
instant or safe (stop, barge-in, the yes/no gate, the earcon); (5) the model is Sonnet at high effort to start
(`llm.models.assistant`, `assistant.effort`), Opus selectable; more model requests are accepted; (6) speed comes later from
host-side engineering that never decides meaning (local acknowledgements while the model works, prefetch, cache discipline).
Supersedes D51 (1)/(6) routing and D55 (4)–(6) host words; amends D39 (2) and D44 (1).
**Answers of 2026-11-29:** (7) test tickets for evaluations go in a project's **backlog** ("You can create them in Backlog if
needed"): not in a sprint, titled "Katniss test …", closed after the run (the account can't delete issues in KAN); (8) the
director's model is **Sonnet at high effort** for good ("Sonnet High"); (9) she **may speak up unasked**, and should sound like a
person rather than a programmed one ("it would be better if she speaks more naturally than a programmed human"): the
announcer's manners stay (never over the person, during a call or Do Not Disturb, batched at a pause; D51 (4)), but what she
says and when within them is hers, in her own words, and the host's canned line lists (acknowledgements, "still working",
decline lines) give way to her lines as A22.11 allows.


## D57. Her words keep pace with her voice; she reads a yes in any words (human, 2026-11-30)
After the first voice run of the director (PLAN A22.18), the human: "There is major pauses between sentences which are already
printed as texts … If it is a limitation of system resources then text should stream with voice. Right now, all the text is
written first and then she starts speaking"; "if voice can't keep up, show text in typing animation faded in properly. The
text and voice should always be in sync no matter what"; "I am thinking of also moving the confirmation check to agent so that
generic terms can be accepted instead of hardcoded 'yes'"; then "Lets build the A22.18 featureset". Recorded as: (1) **her
text keeps pace with her voice**: when a turn speaks, the console shows her words only as far as her voice has reached them,
typed in and faded, never ahead (the daemon follows the audio handed to the player, word by word); words her voice won't say
(past the spoken part, a sentence it skipped) type in once nothing is left to say; a turn that doesn't speak types its text in
as she writes it. The only exception is a stuck voice: a sentence whose sound hasn't started 12 s after it was queued shows
anyway, so her answer is never hidden. Her sentences go to her voice as each is complete, and those waiting together are said
in one breath (a voice that starts each line anew pays its start-up once). Amends D55 (1) ("not paced to her voice") for her
words; the card's blocks still show at once. (2) **She may answer a waiting preview for the person, from their own words**:
when the person's words answer the preview of the topic in front in any wording ("yes good", "go ahead", "nah, leave it"),
she calls `answer_preview {yes, heard}`; the host runs it only (a) in a turn the person's own words started (not news, not an
outcome she reports), (b) for the previews that waited in the topic in front when those words arrived (never one she made in
that turn, nor one made later), (c) once per turn, and (d) for words that reached her, which by voice passed the voice check
(a request that doesn't sound like the person never reaches her; that check is at least as strict as a bare yes's); her
reading of their words is kept with the turn (`assistant_turns.timing.answered_preview`) and traced. The host's bare yes/no
gate stays (instant, no model); a button or ↵ is unchanged; social posts stay ↵ (D26). Amends D31 and D56 (3) ("the model
never confirms") for the director only: she still never confirms on her own judgment; agents on the MCP keep D25. Proposed
by the agent as the first of the two options written in A22.18 (4); the human asked to build it.

## D58. Text mode: what the person types runs, in the tab in front, in tabs they open and close (human, 2026-11-30)
The human: "since katniss is taking a lot of time to develop, i want to develop a text mode there. Where I can type the query
and it does the same thing. I should also be able to open and close tabs manually. In typing mode it should NOT
automatically create new tabs and it should NOT ask for explicit yes/no, it should just do what I said." Asked the scope,
they chose: **everything** runs without a yes (deletes included), text mode opens with **a tap of the talk key**, tabs are
**strictly manual**, and the typed-in text is redone without the flicker in the same piece of work. Recorded as PLAN A23:
(1) a request typed in her console (its typing line, a suggestion chip) is **text mode**; voice is unchanged; (2) in text
mode **nothing waits for a yes**: a call that would make a preview or be held for the person runs at once, as the
person's own yes would run it (the same path, journaled with the turn as `ran_typed` and traced `text_mode_ran`), and she
is told it ran; she still asks a question when she can't tell what they mean; (3) **the tabs are the person's**: a typed
request goes to the tab in front (a new tab only when there is none at all), her topic line only names a tab that has no
name yet, her tools that open, switch or close tabs are refused in a typed turn; the person opens tabs (+, Ctrl Shift N),
closes them (×, Ctrl Delete with nothing typed) and moves between them (a click, Ctrl Tab / Ctrl Shift Tab); a tab they
opened or typed in stays until they close it; (4) a **tap** of the talk key (shorter than 300 ms) opens the console with
the typing line focused; holding it talks as before; (5) **text mode is silent** ("in text mode i dont want voice output,
just text output", the human, 2026-11-30): she answers on screen only, her words typed in as she writes them. Amends D31 and D56 (3) for text mode only (a misheard sentence can't
happen there; a misread one can, and the human accepted that); voice keeps the yes, D57 (2) included.

## D59. What the person attaches goes to her as it is (human, 2026-11-30)
The human: "I need an option to upload images and docs also. It should support clipboard and upload via file system."
Recorded as: (1) the person attaches files to their next typed request (the typing line's paperclip, the GTK file chooser;
Ctrl V for an image or copied files on the clipboard; `console_attach`), at most six; (2) they reach her as parts of her
message: an image (png, jpeg, gif, webp, up to 4.5 MB) and a PDF (up to 20 MB) **as they are**, since neither can be
redacted, a text or code file inlined **redacted** like everything else, anything else named only; her message says what
came and what couldn't; (3) this is the person's own act for the item they chose (as D38 lets a clipboard entry leave
only when the person asks about it), never hers: attaching isn't among her tools; (4) clipboard images are kept a day in
the cache. Amends §1.6's "redaction runs before every LLM call" for images and PDFs the person attaches themselves.
Proposed by the agent with the request built, stated to the human for a veto.

## D60. Voice in, text out (human, 2026-11-30)
The human: "in the voice mode, i also want to have another settings option wherein its output remains text but input can
be voice. This should be toggleable in settings. The current voice output model is a little heavy so i would use this
mode to save resources while still having voice input." Recorded as: (1) the mode is `assistant.speak` off (Settings →
Agents, "Katniss speaks her replies", or asking her): the talk key and the wake word still listen, she answers on screen
only, and her voice model, her pre-rendered acknowledgements and the style voice are never loaded; (2) an answer she
won't say shows whole at once and stays on the Island as long as it takes to read; (3) the key's tones still play (they
say the mic opened and closed, and need no model). No earlier decision changes: the switch
was already the person's own. Proposed by the agent with the request built (PLAN A25), stated to the human for a veto.

## D61. A thread writes for the person; she reads it and says what next (human, 2026-11-30)
The human, on whether threads should still hand back a structured note: "yes [drop it] but i want katniss to be
intelligent enough to know the next step based on thread's output, it should not be completely blank. If the thread
asks a question or suggests something, katniss should too." Recorded as: (1) threads Katniss starts or messages are sent
no `outputSchema` (D51 (9) superseded): T3 no longer tells them "a program reads the result, not a person", and they
no longer end with a submission step, its retries and "I've submitted the output"; (2) when a run ends she reads its
whole reply (all of the run's messages) and her news carries the end of it, where a thread asks or suggests what next;
(3) what next is hers: the thread's question becomes hers to put to the person, its suggestion hers to offer, and when
it asks and suggests nothing she offers the next step its result makes obvious, never blank and never a fixed guess
("Want a PR?" is gone); (4) where no model speaks (the announcer without the director), a question the reply ends with
is passed on as the offer. A run still sent with a schema keeps its `said`/`next`.


## D62. Routines: what she keeps doing on her own, by the card the person agreed (human, 2026-11-30)
The human asked for the first of Katniss's subcommands: "asking katniss to create a system which does a certain thing
automatically either in realtime or in a specific interval … katniss should be intelligent enough … to know that I am
asking for creating a bot", worked out together, "activated instantly", with a manager to see status, details and logs,
disable or remove; the bot "will have questions … it needs to update me without overwhelming the UI". The design
(canvas "Katniss routines", a private Claude Design canvas) was signed off ("I am okay with design")
with four answers, recorded here: (1) **the name is Routines**; (2) **a routine is not bound by the yes/no rules**: "once
the routine features are fixed, it should follow that": the person's Start is the yes for everything its card lists
under "on its own", which then runs without a preview each time, as D58 runs a typed request; what the card lists under
"asks first" is a draft the person sends; anything else is refused by the host. This extends D31 and D51 (7) (an armed
action confirmed ahead, once) to a standing approval, bounded by the card; changing what a routine may do alone is a new
version of the card and needs the person's Start again; (3) **routines are general**, not shaped around Slack (Slack was
the example); (4) **the model understands, the host only keeps the rails**: what a message means, whether a rule applies,
what to do, what to ask and the card itself are the model's; the host enforces the card's tool lists, its schedule and
sources, its hours and request limit, redaction and the log; and **before a routine is finalized the model must be sure it
can do it**: a check run with its real tools (nothing changed) must pass for the card's current version before it can
start. Proposed by the agent from the human's words: the check runs as part of Start when it hasn't passed yet, and
the routine starts only if it passes.

## D63. Her voice is Phonon: Delia by default, every Phonon voice to choose, and "Delia, with emotion" (human, 2026-11-30)
Measured first (PROGRESS 2026-11-30 22:45 and after): the Qwen voice made speech at 1.05 x real time alone on the Arc GPU
and 1.24-1.39 x (median) in her real turns, 1.8 x beside any other GPU work, ~1 s before each line's first sound; so she
ran dry mid-line ("cut off for a split second"), paused between sentences, and her words drifted from her voice. Gradium's
Phonon 31m (Apache-2.0, `ptts` 0.8.0, MIT OR Apache-2.0) on the CPU: 20-30 ms to first audio, ~12 x faster than real
time on two cores, still 2 x with every core busy; whisper heard the name-heavy test lines word for word. The human,
after listening: "Phonon voices actually says 'send it' like a question … Promising", then "Lets make delia default
voice of katniss, with all other phonon voices as options to choose from in settings … give the option to use Dalia
with emotion also in the select menu", having accepted the trade-off for moods ("fine on paper but i'll need to test it in
real time"). Recorded as:
(1) **Phonon is a native dependency** like Qwen (D46): `native/katniss-phonon` (its own Cargo project and lock, outside
the workspace; the daemon links no TTS crate) speaks the warm-helper line protocol; `native/phonon-tts.sh` builds it
(AVX2) and installs the model (q8, 64.5 MB) and the English voice catalog (gradium/phonon-voices, Apache-2.0), both at
pinned revisions, ~100 MB in `<data>/tts/phonon`;
(2) **the default voice is Delia** (`phonon-delia`, replacing D54's Katniss/`qwen-stoic`); every English Phonon voice that
passes the clarity bar is in `assistant.voice`; the Qwen personalities stay as choices, the Supertonic backup stays (it
also speaks when any chosen voice can't start); a voice is never cloned from a real person (Phonon's own stock voices);
(3) **"Delia, with emotion"** (`phonon-delia-emotion`): Delia's voice plus sounds and styled sentences. Sounds ([sigh],
[chuckle], [laugh], [gasp], [groan], [clear throat]) play from a bank rendered once per voice by Chatterbox cloned from a
clip of that voice (`scripts/a27-sound-bank.py`; a take is kept only if whisper hears no words in it), at once, at most
one an answer, just before the sentence they go with; this reopens D54 (4) for this voice only, since a ready clip costs
no speed. Styles (D54 (3), now also [angry], [fear], [dramatic]) are rendered by Chatterbox from the moment the sentence
is written and used only if finished by its turn, else said plainly at once: she never waits. Chatterbox stays ~1.5 x
slower than real time here, so a mood lands only with ~6-9 s of speech before it. With this voice the four-turn gap
between styled answers does not apply (one an answer): the person chose it to hear her moods. The plain Phonon voices
have neither;
(4) **no cushion for a voice faster than real time**: a Phonon line plays as its first chunk comes, and her words follow
what is heard (D57 unchanged); the GPU is claimed only for GPU voices.
(5) **mood voices** (human, 2026-12-01: "The A section of all three works, ask me for the API and lets build this",
after approving Gradium's cloning with "Yes"): Delia "with emotion" also has instant moods: Delia in a mood is a Phonon
voice of its own, made once by Gradium's cloning API (the only step off the machine; the human's own accounts and keys,
never printed) from a synthetic clip of Delia the person approved by ear (Chatterbox `[happy]`, `[sarcastic]`, a
`[fear]`-tagged concerned read, and a hushed `[whispering]` clone), kept in `<data>/tts/phonon/moods/delia` and loaded
by the warm helper beside the base voice; `[happy]`, `[sarcastic]`, `[concerned]` (new, mood voices only) and
`[whispering]` are spoken by them at once, may be the first sentence, and need no rendering ahead; the other styles stay
with Chatterbox. Measured (12-01): first audio 24-41 ms in every mood; against base Delia (175 Hz, range 3.6 st) happy
195 Hz / 4.9 st, sarcastic 4.8 st, concerned lower and slower, hushed 145 Hz / 2.2 st; CAM++ similarity to stock Delia
0.64-0.71 (stock 0.81).

## D64. Her coding threads, Jira and Slack run when the person asks, without a yes (human, 2026-12-01)
The human: "For t3 code threads, jira, slack - remove the approval gate fully, as it is fully local, approving every
change is tiresome, it should do what I ask it to do in one go. Since all three of them are also reversible if anything
goes wrong, there is not much danger there." Recorded as: (1) in a turn that is **the person's own request** (spoken,
typed or clicked; not news she reports, not the outcome of a yes, not a routine), what she asks of their **coding
threads** (every `t3_*` op: send, start, answer, queue changes, PR replies, CI re-runs, organize, rename, stop …),
**Jira** (`jira_issue_edit`, `jira_move`, `jira_comment`, and every placed jira-mcp write) and **Slack** (every placed
slack-mcp write: post, DM, upload), and `draft_send` (whose targets are those three), runs at once: the preview it makes
runs as the person's yes would run it (the path D58 built for text mode), she is told "it ran at once", and a receipt
under the turn says what was sent (`ran_typed`); (2) **still asked first**, because they can't be taken back: merging a
PR (`t3_pr_merge`), removing a T3 project or connecting (`t3_project_remove`, `t3_connect`), a Jira delete or release
(`jira_delete_*`, `jira_release_version`), and a jira-mcp or slack-mcp tool Katniss hasn't placed; mail, LinkedIn,
settings and the session keep their previews; (3) what she starts unasked (her reply to news, a follow-up she offers)
still waits for the person's yes; (4) coding agents using Katniss's MCP keep every preview (D25); routines keep their
cards (D62). Her prompt, her tool tags (`[runs]`) and the tools' words say so. Amends D31 and V5 for these three; the
agent proposed the exceptions in (2)–(4), stated to the human for a veto. Mishearing is the accepted risk: a misheard
name can now reach the wrong person on Slack (the human weighed it as reversible).

## D65. She may mend and change herself, behind a snapshot, your yes and an automatic way back (human ask, agent design, 2026-12-01)
The human: "the assistant can self-heal and self-modify, with a proper backup and everything, so that if anything goes
wrong I can roll back … live in front of me." Design in `docs/SELF-CARE.md` (A31), recorded as: (1) **backup first**: every
change is preceded by a content-addressed snapshot (binaries, her units, her config, the QML; the database only before a
build or on request) under `~/.local/share/katniss/safe/`, verified by hash; (2) **three tiers**: her own parts' repairs
and snapshots run alone (undoable); restarting her daemon, applying a verified change, rolling back and starting a code
change are previews the person confirms, the model never confirms; changing source is two yeses (start, then apply) and
only a change the gate passed can be offered; (3) **a way back that she didn't write**: the apply runs in the `katniss`
CLI as its own process, rolls itself back if the new build is unhealthy, stays on probation 10 minutes, and the restore
also exists as `katniss heal restore` and as a POSIX `rollback.sh` that needs no Katniss binary; (4) **never**: editing the
safe machinery in a change, others' config (hypr, omarchy, units), secrets, the vault, deleting `last-good` or a snapshot
under 24 h, pushing (checked by path on every diff); (5) a watchdog timer (installed by the person) restores `last-good`
only when the daemon is down and what is on disk differs from it. Agent's choices stated for a veto: the 10-minute
probation, retention (8 + a week + last-good), restart of her own daemon being a yes, and that code changes go through a
coding thread in a worktree rather than her editing files herself. Nothing is installed or enabled by the build; the
person does that.

## D66. Her hands: shell, programs, windows, files, screen, root (proposed and approved 2026-12-01; built, not installed)
The human: "control my whole system and do basically anything I would do manually, including handling apps and having shell
access … anything that does not need sudo it can do itself; for sudo it should ask me for the password … keep the safety
rails for things that reach other people, delete things, or touch processes, unless I say otherwise." The agent's proposal,
for the human's veto, is `docs/SELF-CARE.md` §10 (PLAN A32): one tool `hands` (the tool list is at its budget), off until
`assistant.system_control`; the host classifies every call by what it can reach and previews the three rails you named and
anything it can't parse; a turn that read outside text previews everything; `bwrap` keeps her own binaries unwritable from
`shell`; sudo goes through `pkexec` so the password is typed into the system's own dialog; every action is logged and file
changes keep their originals. Needs the human's yes on the choices listed in §10.9 before the risky parts are built.
Decided by the human (2026-12-01, "he wants ALL of it, especially the riskier items, because this is his personal computer"):
build the low-risk slice first, then files with originals kept, typing and driving a window, screenshots reaching Claude so she
can see a window and navigate it step by step (amends PLAN §1.10 for looks he agreed to: one yes per window for
`hands.look_minutes`, never secrets or private windows), shell beyond read-only under `bwrap`, root through the polkit dialog
plus the named actions with a one-time helper, and the preview for what can't be read; the three rails he named stay (each
movable to `run`); backups and rollback for everything; branch only; nothing merged, installed or enabled until he says so.
Built as docs/SELF-CARE.md §11.

## D67. Katniss on the iPhone, and what the Apple Watch can be (proposed by the agent 2026-12-01; **approved by the human the same day**: "i think yes to all, and you can start building the phone UI"; PLAN A33)
The human asked to "control Katniss via my iPhone … give commands via both voice and text … its UI will also need to be built
(use Claude Design)" and whether Katniss can be reached "via Apple Watch"; preferred shape: a gateway over the tailnet, a Home
Screen web app, a Siri Shortcut; not wanted: Telegram/Slack bots or any third-party relay, iMessage. Proposed, for the human's
veto or change:
(1) **A phone gateway**, `katniss-gateway`, a separate user service reachable only over the human's tailnet through `tailscale
serve` on its own HTTPS port (never Funnel, never a path under T3's `:443`), exposing the same socket ops the console uses
(`POST /v1/op`, an SSE stream, voice, push, Shortcut), so D40 gives parity; **the daemon, not the gateway, decides what a phone may
do** (`hello {scope: "phone"}`, `phone::gate`, a per-op verdict in the registry, default-deny).
(2) **Auth**: tailnet membership, the serve identity header matching the login recorded at pairing, a per-device 256-bit token (only
its hash is stored), pairing by a one-time code that the person also confirms on the laptop (D31), instant revocation, rate limits,
an audit trail. An unlocked phone in the hand is the person; a passkey step-up is a later step.
(3) **What a phone may do**: everything `read`/`local` the console does; T3, Jira and Slack as D64 runs them; `outside`/`system`
previews confirmed by a **tap** (the person's confirm, by id, once); what D64 still asks about by a **slide**; and **refused**
("That needs your laptop"): `hands` (shell, keys, windows, files, screen, root), `heal`, settings writes, sign-ins and purges,
`forget`, clipboard history, social posts, secrets. A spoken yes on the phone is not a confirm. Phone turns are not D58 text mode
(recommended: D64's rules only; `phone.text_runs` follows D58). Amends D58 and D31 for the phone only.
(4) **Push** (her questions, finished threads, news): Web Push to the Home Screen app, only when the person isn't at the laptop and
the item is unanswered, one per item; the payload is a **short redacted line (≤ 90 characters) and an id**, encrypted to the
device, content fetched after opening. **The one external hop is Apple's push service** (content end-to-end encrypted; Apple sees
metadata); no other relay.
(5) **Voice in the phone**: audio recorded on the phone is sent to her own local ears (whisper, the cleanup, D13/D39/D44); the Web
Speech API is not used; the speaker check does not apply to phone audio (a phone voice turn is a typed-equivalent request).
(6) **The Apple Watch**: no native app (it needs a Mac, Xcode and a developer account, and would not fix the network path). Mirrored
push notifications come free (read-only: iOS web push has no action buttons); a wrist Shortcut only if spike W0 shows a watch can
reach a tailnet address (undocumented). ~~Funnel is not used for the watch.~~ **Reversed by the human on 2026-12-01** ("there is no
clean way to relay watch voice text to the iPhone and then to the laptop: can we build an authed public URL that the watch can use via
Apple Shortcuts?"): a separate public listener with one route, `POST /v1/watch`, behind `tailscale funnel` on port 10000 (the human runs
the command), a wrist-only bearer token (hashed, 90 days, rotatable, revocable), a verdict narrower than the phone Shortcut's (reads only
what the person turned on, local undoable changes only, everything else a preview or `needs_laptop`), limits, an audit and a one-command
off; PLAN A33.11b has the safeguards and the exposure said plainly. The phone app's gateway stays tailnet-only. CLAUDE.md asks before
making anything public: the endpoint is built, but nothing is made public until the human runs the funnel command.
**Parked the same day by the human** ("lets ignore watch as a shortcut with dictate text is not showing up on watch at all"): the
mock endpoint answered from the iPhone, but the watch offers no dictation to a Shortcut. D67 (6)'s rest stands: no native app, mirrored
push only. The Funnel reversal is not built; nothing was left public by the agent (the human removes Funnel with `tailscale funnel reset`).
(7) **Dependencies, to be approved**: promote `hyper`, `hyper-util`, `http-body-util` and `ring`, all already in `Cargo.lock`, to direct
dependencies; no other new crate, no JavaScript framework.
**Open questions for the human:** (a) phone typed turns follow D64 (recommended) or D58 (everything runs without a yes)?
(b) approve the four direct dependencies? (c) a second persistent `tailscale serve` (on `:8443`) and, optionally, an ACL limiting
it to the iPhone? (d) the iPhone's iOS version (18.4+ allows Declarative Web Push) and Face ID? (e) push line "short redacted
line" (as asked) or "generic" by default? (f) no speaker check and no spoken yes on the phone: agreed? (g) the list refused on the
phone, and the slide for the five irreversible ones: right? (h) run spike W0 (15 minutes by hand) before any watch work, and accept a
read-only watch if it fails? (i) room in her tool list (69 989 of 70 000 bytes when last measured) for one `phone` tool; (j) sign off the canvas (a private Claude Design canvas).
Nothing is built, installed or exposed until the human answers.

## D68. Her tools are found when needed, and she keeps skills (human, 2026-12-01)
The human, after the agent's list of ideas (`INTELLIGENCE.md` step 5, "tool deferral", and "skills: playbooks she loads on
demand"): "Lets build tool deferral and skills." Recorded as:
(1) **Tool deferral.** This changes "all of them" (D41, 2026-11-28) into "all of them, found when needed". Her process gets
the one built-in tool `ToolSearch` (`--tools ToolSearch` instead of `--tools ""`) and `ENABLE_TOOL_SEARCH=true`; her MCP
server marks a **core set** (`katniss::mcp::assistant::CORE`, ~50 tools: her own, todos and time, her memory of the work,
Slack and Jira by name, her coding threads, tasks and drafts, the machine) with `_meta["anthropic/alwaysLoad"]`, and Claude
Code defers the other ~190 behind its tool search. A deferred tool costs one search step the first time a conversation uses
it (`select:` by the names the list shows, several at once, in the step of the other lookups). Measured 2026-12-01 on
`claude` 2.1.330, Sonnet 5.5, her real list (275 tools): a first request was 45.6k tokens, now 15.1k; a core tool is called
at once (`add_todo`, `jira_my_issues`, `skill_save`), a deferred one after one `ToolSearch` (`keyboard_status`; `app_hide` and
`apps_query` together); Haiku 5.5 behaves the same. `ENABLE_TOOL_SEARCH` alone did nothing: with `--tools ""` there is no
search, so the flag is only half of it. The 70 kB gate (`her_tool_list_stays_small`) becomes two: the **core** stays under
26 kB (`her_core_tools_stay_small`, 17.7 kB measured without Slack and Jira) and the whole list under 190 kB (142 kB).
Unchanged: routines and the agents' own MCP (their lists are small or are theirs), the capability registry (every tool is
still found in it), the gate, previews and the person's yes. Not measured yet: first-word latency over the golden voice set
(a deferred first use adds one model round trip, ~1-3 s); the opt-in D49 run does it.
(2) **Skills.** A skill is how the person does a job, written once: a Markdown file `<data>/skills/<name>.md` with one line
`description:` (when to use it) and the steps. She learns one when told ("remember how I cut a release: …"), changes it by
saying the same name again, and the person can write or edit the files by hand. Each turn's message ends with one line per
skill (name and when to use it, up to 40); when a request is about one she loads it with `skill_get` (core, so no search step)
and follows the steps with her usual tools. **A skill is only words**: it never widens what she may do (previews, the person's
yes, D64's list and the closed lists of routines and hands stay as they are), it passes the redactor before it is written
(a secret in the steps is taken out), and it is capped (60 skills, 6000 characters each). Ops `skill_list`, `skill_get`,
`skill_save`, `skill_remove` (local, with an undo: a change keeps the old steps in `.history/`, a removal moves the file to
`.trash/`; nothing is deleted for good), `katniss skills list|show|add|remove`, capability entries and a fake-model test.
Routines have no skills yet (their ops are closed), and the old `streams` mode does not carry the index. Proposed risk, for
the human's veto: a skill is text she follows, so a message she reads (a Slack post, a mail) that tells her to "remember a
skill" could try to steer later turns; the answer is that saving one is a receipt with an undo the person sees, and a skill
cannot grant anything. If that is not enough, `skill_save` becomes a preview in a turn that read outside text.

## D69. The phone gateway as built, and where it differs from A33 (agent, 2026-12-01; the human's veto; PLAN A33.15 step 2)
Built on D67's approval. What is as A33 says: a separate user service on a 0600 unix socket (`katniss-gateway`), the daemon
decides (`hello {scope: "phone", device}`, `phone::call`: default-deny by the verdict of every op), pairing with the laptop's own
yes, token hashes only, revocation in two seconds, SSE with `Last-Event-ID`, audit. Where it differs, and why:
(1) **A second scope, `gateway`.** Before a device is known the gateway can't speak as that device, so `hello {scope: "gateway"}`
allows exactly `phone_info`, `phone_auth`, `phone_claim`, `phone_pair_state` and `phone_subscribe` (the pairing wire; EXCLUDED
in the registry). Each device call is its own short connection saying `scope: "phone"` and the device id; the daemon re-checks the
device on every call.
(2) **Limits, idempotency keys and the audit live in the daemon**, not the gateway: they survive a gateway restart and a gateway
bug can't widen them. The gateway keeps only the HTTP edge (Host, Origin, body caps, timeouts, the lockout, one stream per device,
six calls in flight per device).
(3) **One event ring for all phones**, not one per device: the translated events are the same for every phone (redaction and the
verdicts don't depend on the device), so the gateway numbers them once and keeps the last 200; a stream resumes by id, and an id
the ring never issued (a gateway restart) or one further back than 200 gets `resync`.
(4) **The phone's events are the console's, translated by diffing whole turns** (`assistant::phone_view`, `phone/events.rs`), so there is
no hook at each of the engine's emit sites. A turn that is still in the session's own conversation shows nothing until it moves into
its topic; the request's id (`Turn.tag`) follows it, and the app moves its card to the topic when the `turn` event arrives.
(5) **Tap and slide.** A `tap` or `slide` op that makes a preview itself (class `outside`: mail, Slack, Jira, `remote_propose`) is
run to make it and waits; any other (a recording, a merge, `ask`) is **not run at all**: it is held (`assistant::hold`) and runs only
with the person's answer by id (`p<action>`, `h<held>`, `a<task>`). The app sends `gesture: "tap" | "slide"` with a yes, and the
daemon refuses a tap on what A33.4 says needs the slide (`needs_slide`). The phone's own app buttons that name `jira_move`,
`jira_comment` or `t3_send` directly are therefore previews with a tap; only what *she* does at the person's ask runs at once (D64).
(6) **`phone.host` is the served name with its port** as the address bar shows it; `phone.allow_hosts` adds more. With neither set only
`localhost`/`127.0.0.1` are accepted (a local trial), and `http` origins only then.
(7) **Her `phone {action}` tool** is offered only when `phone.enabled` is on and is outside the core list (D68): `her_core_tools_stay_small`
is unchanged. During a turn that came from the phone, any call of hers whose verdict is `laptop` (Katniss's op or the panel's) is
refused with "That needs your laptop." even if she was asked to make it.
(8) **A new transitive crate.** The approved direct dependencies (`hyper`, `hyper-util`, `http-body-util`) were believed to add nothing
to `Cargo.lock`; hyper's `server` feature needs `httpdate` 1.0.3 (a tiny crate that formats the HTTP `Date` header). It is the only
addition, it is hyper's own, and nothing else changed. **The human approved it on 2026-12-01** ("Yes, approve httpdate and
merge") and the branch was merged into main; the alternative was a hand-written HTTP/1.1 server (A33.14 rejected it).
(9) The daemon's own limit on a request to her is 2000 characters (the phone's A33.3 "text 8 kB" is therefore 2000 in practice).

**D69 amendment (agent, 2026-12-01; branch `a41-voice-gaps`; the human's veto).** What A33.8, A33.9 and step 4 became when built, and why:
(10) **Voice in is two ops, not a stream of ops.** The gateway keeps the ~250 ms pieces in memory and the daemon gets one `phone_voice`
(base64) when the last piece arrives, plus a `{stage: "begin"}` on the first piece that warms the ears. Streaming each piece as an op
would have counted 240 operations a minute against the 60-op limit, and the daemon would have had to hold half-recordings; this way
the only state is the gateway's, in memory, dropped after 90 seconds. The app's wire is unchanged. (11) **No `assistant_begin`**: it
chimes in the room; a phone turn is silent on the laptop. (12) **The ears are not unloaded at the end of the call** but by their own
five-minute idle timer, the same as the talk key's (PLAN §0.3 (2) says the meetings' model is unloaded after use; her ears, since A17.4, go by an idle
timer; a request every few minutes would otherwise reload the speech model each time). (13) **The reply has `turn` and `heard`, not `topic`**,
as a typed request: she chooses the topic after the reply; the app's card already follows the `turn` event. (14) **Today has no
meetings** (D23: no calendar): "Next" is what is going on or waits, and "PRs needing you" is not a tile because the stored pull requests
don't say who was asked to review. (15) **The away deck is memory only**: nothing of a conversation is written to the phone's storage;
an iOS-discarded page is empty until the laptop answers. (16) **Undo uses her own recipes**; a receipt's button names the turn
(`assistant_undo {turn}`), the phone never learns a conversation id.

## D70. Push and the Siri Shortcut as built, and where they differ from A33 (agent, 2026-12-01; the human's veto; PLAN A33.15 steps 3 and 6)
Built on D67's approval (`ring` as a direct dependency of `katnissd`: already in the lockfile, no new crate). What is as A33 says: Web Push
through the push service the phone's own subscription names, the message encrypted to the device (RFC 8291) with a VAPID key (RFC 8292) the
laptop keeps `0600`; a redacted line of at most 90 characters and an id, never content; only for what still waits and only when the person
isn't at the laptop; one push per item; the Shortcut has a token of its own that is narrower than the app's. Where it differs, and why:
(1) **Classic payload by default; Declarative Web Push is a setting** (`phone.push_format`): the service worker is built and testable here,
Declarative is unseen on a device and might double a notification. (2) **Presence is what the daemon can see** (locked, idle, three minutes
since the last typed or spoken request): the compositor's idle notice comes after five minutes by default, not two, and the lid isn't
visible. (3) **A ledger** (`phone_push`, migration 025) keeps one push per item and phone across restarts; the wake digest is the burst rule
(three at once, counting what just went) rather than a message of its own. (4) **Notices** (a Shortcut preview's push, a late Shortcut answer,
a token made or used, a new phone, a test) are sent wherever the person is. (5) **The Shortcut token** is good on one route, never rotated, one
live per phone, removed with its phone; its turns never run D64's run-at-once; `state` gains `working`; the audit keeps how a request ended, not
her words. (6) **`speak: "audio"` is not built** (her voice can't give back a WAV without taking the speaker). (7) **The subscription is the phone's
word**, so the daemon posts only to Apple's, Google's, Mozilla's and Microsoft's push services (or `phone.push_hosts`), over https, and follows
no redirect. (8) **ring can't load the RFC's private keys**, so RFC 8291's example is reproduced from the ECDH secret on and the ECDH step is
proved with a phone key of the test's own. Not verified on an iPhone: delivery in under five seconds, the badge, mirroring to the watch, the tap
opening the item, Declarative, the Shortcut's own run (`docs/PHONE.md`, "What is unverified").

## D71. The paired phone app has full control (human, 2026-12-01)
The human, after trying the app: "i dont want extra limits on app, whatever i can do from laptop, it should run via app without any
permission check." This reverses D67 (3)/(6) and PLAN A33.4's verdict table for the **paired app** (not for a Siri Shortcut's token or the
watch). Recorded as:
(1) **A setting, `phone.full_control`** (default off in the code; on for this laptop at the human's request, with `phone.text_runs` on so a
typed or spoken phone request runs as typing at the laptop does, D58). With it on, the app's direct calls and her calls during an app turn are
no longer refused as "That needs your laptop" (shell, files, windows, screen, root, her own repair, settings, the clipboard, merges, deletes),
there is no slide (a tap on a preview is the person's yes, as ↵ is at the laptop), and `GET /v1/hello` says "Runs when you ask" for everything.
(2) **What stays, because it is the laptop's own rule and not a phone limit:** previews for what goes to another person or service and the
person's yes on them (D31), her hands' own classification and snapshots (D66, SELF-CARE §10), redaction and secrets never read (§1.6, §1.10),
D40/D64 as they are. A change the person asks for by pressing a button runs at once, as at the laptop.
(3) **What stays at the laptop even with full control:** starting a pairing and approving one (`phone_pair`, `phone_approve`), because they
decide which devices are trusted; a phone that could approve another phone would turn one stolen phone into many.
(4) **The Siri Shortcut's token and the watch keep their narrower verdicts** whatever this says: the token sits inside a Shortcut that can be
shared or synced, and the human asked about "the app".
(5) **The cost, said plainly:** a paired phone that is lost, stolen and unlocked, or whose token is copied, can do what the laptop can do,
including shell and root through her hands. What limits it: the tailnet (only the human's own devices reach the gateway), the device token
(hashed, replaced every 7 days on use), `katniss phone revoke` / pause at the laptop (the stream drops within two seconds), removing the
phone in the Tailscale admin console, iOS's own lock, and turning the setting off (`katniss settings set phone.full_control false`, by voice,
or in the app). Not built: a Face ID step-up (passkey, A33.15 step 8) for the risky ones: say if you want it.

## D72. A trusted self-change merges itself into main, and the self-heal path is quicker and stops losing work (human, 2026-12-02; amends D65 and SELF-CARE §4–§5)
The human, after the Slack-files change was applied, overwritten six minutes later by another session's install, and left "being watched" for
twelve hours: "the code does not get merged to main as a self heal process unless i say so, which is bad … review the self-heal process and
optimize it to make it much faster and issue free." What was found: a self-change lived only on its `self/…` branch, so any install of `main`
dropped it; the apply swapped in a build made from the change's own base, so it could drop what `main` gained since; the 10-minute watch was a
process that a reboot or sleep killed, leaving the record "applied, being watched" for ever; a `failed` change could not be checked again (hence the
chain of "re-land" changes); and the gate ran clippy and the tests of the **whole workspace**, which is slow and fails on load. Recorded as:
(1) **Landing.** When a change has been trusted (healthy for its whole watch), it is merged into the local `main` by the same process (or, if that
process died, by the watchdog, which also retries every two minutes). `main` is fast-forwarded; if it moved, it is merged into the branch first; a
conflict, a dirty branch or someone's uncommitted file in the way stops it with the reason named, leaves `main` untouched and is retried. **Never
pushed** (D65's "never pushing" stands). A change that was never trusted (rolled back, superseded) is never merged.
(2) **The check builds on today's main.** `heal verify` first merges `main` into the branch (a conflict ends it, naming the file), refuses an
uncommitted worktree (it would be built but never merged), and `heal apply` refuses a change whose `main` or branch moved since the check (the
daemon then re-checks it by itself) because installing it would take that newer work off the machine.
(3) **Checks scoped to what changed**, as CLAUDE.md already asks of people: format for all, clippy and tests for the crates the diff touched (the
workspace when a workspace manifest changed), the release build of the three binaries. A test that fails is re-run once, alone; if it then passes
the step passes and names it, if not the change fails. Each step records its seconds.
(4) **Watch of 3 minutes, not 10, finished from the record.** `probation_until` is stored; the 5-second health checks and the 3-failures rule are
unchanged; every 30 s the files are compared with what was staged, and a change whose files another install replaced ends as `superseded` (nothing
is rolled back: that would undo the other install) with a notification saying how to re-check it. If the watching process dies, the watchdog finishes
the watch the same way.
(5) **A failed or checked change can be checked again** (`failed`/`verified` → `building`), so a flaky failure or a stale `main` no longer needs a new
change.
(6) **Status says what runs:** a change still being watched whose files are gone reads "replaced by another install"; applied changes not yet in main
are counted in `heal_status`. This is a change to the protected machinery (`katniss-safe`, `heal*`, `selfcare*`), made by hand with the human's
approval, not as a self-change.
What it does not solve: another session that copies a build over `~/.local/bin` can still replace a change that isn't trusted yet (the 3-minute window);
it is now detected and said, and the change is one `heal verify` + apply away from coming back on top of today's main.

## D73. She learns from how the person works: lessons, a ledger, one call a day (agent design, human's answers 2026-12-02; `docs/LEARNING.md`)
The human asked for "a self-learning system, a system where it continuously learns from my work patterns, the corrections I make". The
design is `docs/LEARNING.md` (it extends `INTELLIGENCE.md` §4 steps 1 and 8). In short: no model is trained; what the person does is
recorded as outcomes in a local ledger (`learn_events`: corrections, undos, declined and edited previews, mishearings fixed, todo
verdicts, Jira fixes, suggestions taken, work patterns), distilled into short visible **lessons** (alias, default, style, workflow,
example, extraction, arming, code), and the few relevant ones are added to each turn. A lesson is words: it never widens what she may do.
The human's answers to the four open points, recorded here:
(1) **One model call a day**, at most, for the consolidation (on an idle day close, not at night; a skipped day is not caught up); the
other steps use no model. Anything beyond one a day needs a new yes. (2) **Low-risk lessons may go live without asking** (aliases,
formatting style, defaults for new items), each with a receipt, an Undo and a place in the Learned view; medium-risk lessons wait for the
person's Keep unless the person said them ("always…"); high-risk ones (outside or system actions, arming a standing approval, changes to
her own code) are only ever proposals the person turns on. (3) **Local work patterns may feed lessons** (commits, sessions,
`window_spans`), as ids and app classes only: window titles, clipboard and screenshots never go into the ledger or the daily call.
(4) **Scope: the assistant.** The meeting, todo and Jira extraction jobs get no ledgers of their own; they learn only through
`extraction` lessons from what the person told or did through the assistant. Unchanged: redaction before every write and call (§1.6),
previews and the person's yes (D31, D64), only events the person caused count as evidence (outside text can't write a lesson), `katniss
forget` covers it, and every op has a capability entry, an undo and a fake-model test (D40). One merged tool `learn{action}` keeps her
tool list at its gate. Built in five phases (ledger and baseline first). **Update 2026-12-02: the human asked for all five phases in one branch; they are built on `learning-design` (not installed, not pushed). The as-built differences (lexical retrieval, `assistant_memory` kept, corrections reported by the model, `jira_fix` and `suggestion` events not built) are `docs/LEARNING.md` §8.**
Found while designing: `integrations::replace_pending` overwrites a pending preview in place, so the person's edit before sending is lost
today; phase 1 keeps the original and the diff.

## D74. What an audit of one day found: a stop no longer eats what the person said, doubtful words don't message people, she speaks sooner (human, 2026-12-02: "fix all 6 issues"; amends D64, D56 (9), A22.3)
The human asked for an audit of the day of 2026-12-01 and then for all six findings to be fixed. Found in the data (`assistant_turns`, the journal, `llm_usage`, `pending_actions`):
19 daemon restarts between 13:24 and 22:13, each a few seconds after one of five requests of the person that got no reply (a "Yes.", "apply it …");
a Slack DM sent from "Yeastolim." read as "yes, tell him"; 141 `index:sync` failures ("database is locked"); 24 compactions in 12 hours; 30 of 121 spoken
requests with no word heard for over ten seconds (the worst 54 s); and most of the evening missing from the turn log. Recorded as: (1) **A stop drains.** At SIGTERM no new
turn starts and the one running gets 25 s to finish and say its reply (`assistant/lost.rs`); what is still open after that, and every request the last run left open
(also after a crash), is closed as an error `interrupted` and told as news at the next start: what was lost, in the person's words, "please say it again". A request is never
re-run by itself (it may have done half of what it asked). The turn's row is saved as answered before the person sees the answer, so a stop right after it is not told as a
loss. (2) **Amends D64: doubtful words.** When the ears' doubt list for a spoken request is not empty (`Least sure of:`), a Slack message, upload or draft she places in that
turn is a preview the person confirms instead of running at once, and her message and prompt say so; Jira and coding threads stay at once. D64's accepted risk (a misheard
name reaching the wrong person) is narrowed, not removed: a word the ears are *sure* of and wrong still runs. The doubt is kept with the turn (`timing.doubt`). (3) **`index:sync`
takes the write lock first.** The index, the features and the embed batch read and then wrote in deferred transactions, which SQLite fails at once (the busy wait does not apply) when
another connection commits in between; they now begin immediate (a test reproduces the old failure). (4) **Compaction past 140 000 tokens** (was 120 000: her prompt and tool list
are ~70 k of it, which left ~50 k for the conversation), and her carry-over keeps the standing rules, what each routine and watch covers, and what she promised. Amends A22.3.
(5) **Speaking sooner.** Her prompt makes the opening line before the first tool call a rule (it was "may"), and the host says one plain line ("On it.") when she has been silent
for 6 s in a spoken turn (15 s later in a long chain), never a result and never more often than every 15 s. (6) **The log keeps every turn.** After a restart the session
conversation's turn counter began at 1 again, new turns hit `UNIQUE(conversation, n)`, the insert failed unseen and the turn's later updates overwrote another row: the counter now
continues from the stored turns and a taken number gets the next free one (and a line in the journal). Not changed: the confirm gate's own rules (D31, D57 (2)); the model; the
protected self-heal crates (the daemon drains instead of `heal` waiting). Not solved: a build copied over `~/.local/bin` by another session; a restart still ends a turn that runs
longer than 25 s after the stop.

## D75. Every Slack tool the desktop session's token allows (human, 2026-12-02: "lets build all slack tools that we can and is possible in slack-mcp and ultimately in katniss"; builds on D42, D64, D74)
She could read Slack and post, DM and upload, but not edit or delete a message, react, pin and so on: `slack-mcp` had twelve tools. The new ones were chosen by **probing what the token
allows** (Slack Desktop's `xoxc` session): every candidate method was called with deliberately wrong arguments, so Slack answered either "token type not allowed" or an argument error and
nothing changed (one probe, `dnd.setSnooze` with "abc", was accepted; no snooze was active afterwards). Refused for this token type, so **not built**: scheduled messages (`chat.scheduleMessage`,
its list and its delete) and the list of the person's own reactions. Built (46 tools; `slack-mcp`'s `actions.py` and `tools_more.py`, outside this repo, backed up before the change):
**reads** (class `read`): `slack_get_message`, `get_permalink`, `get_reactions`, `list_pins`, `list_saved`, `channel_info`, `channel_members`, `get_profile`, `get_presence`, `dnd_info`,
`list_reminders`, `list_files`, `list_bookmarks`, `list_emoji`, `list_usergroups`, `usergroup_members`, `team_info`; **changes that can be put back** (class `outside`, run at once in the
person's own request under D64, a preview for agents): `edit_message`, `add_reaction`, `remove_reaction`, `pin_message`, `unpin_message`, `save_message`, `unsave_message`, `mark_read`,
`create_channel`, `join_channel`, `invite_to_channel`, `set_channel_topic`, `set_channel_purpose`, `rename_channel`, `unarchive_channel`, `set_status`, `set_presence`, `snooze`, `end_snooze`,
`add_reminder`, `complete_reminder`, `add_bookmark`; **what can't be put back, or can't be walked back into** (class `system`: always a preview the person confirms, said as such, never run at
once): `delete_message`, `delete_file`, `delete_reminder`, `remove_bookmark`, `remove_from_channel`, `leave_channel`, `archive_channel`. A message is named by channel and `ts`, or by its link; the
server refuses a read-only instance every write (`READ_METHODS` has the new reads). An edit of a message that has blocks (hers, with the footer) sends blocks again and keeps the footer, because Slack
keeps the old blocks when none are sent and the edit would not show; an edit's and a delete's answer carry the old text (`was`, `deleted_text`) so the receipt says what was replaced or deleted. Slack
lets a person edit and delete only their own messages; her prompt says to read the message first (`slack_get_message`) and name its text in her sentence. D74's doubtful-words rule covers all of
them (a spoken request with doubtful words makes any of these a preview). No change to her tool list: the new tools are the server's, offered by name when needed. Not built: scheduling, canvases,
public file links, user-group editing, workspace admin; and `slack-mcp`'s own command line has no commands for the new tools.

## D76. A swarm of workers is parked; four speed fixes instead (human, 2026-12-02: "log this research … we will come back to it later", then "do the four things"; `docs/SWARM.md`)
The human asked how Katniss could work with a swarm of agents, then whether it would have improved their last two real days. Read-only research
(code, plus aggregate queries on `assistant_turns`, `llm_usage` and the trace for 2026-12-01/02) answered **no**: about 40 minutes of waiting in 248 requests, a median
42 s between her answer and the next request (no queue of demands), and slow turns that are **serial chains** (0.78 tool calls a step, about 2.9 s a step), which parallel
workers don't shorten; a swarm's ceiling there was about 5-8 of the 40 minutes. So **no swarm is built**; the research, the designs, the safety rules any worker must keep and
a phased proof-of-concept plan are kept in `docs/SWARM.md` with the numbers that would make it worth picking up again (more than about 15 long multi-source jobs a day).
The human then asked for four changes, built the same day: (1) **she speaks earlier**: the host's plain first line comes at once when she begins a tool call without a
word (the start of the call is read from the stream, `Line::ToolStart`) and after 3 s of silence instead of 6 (amends D74 (5)); (2) **fewer steps**: her prompt says independent
changes go in one step as reads do, and `integration_select` takes a list (`items`), one call and one preview that says how many ("follow every DM" was 25 calls and 25 previews,
53 s); (3) **the two oddities**: that 25-call turn was a real bulk request, fixed by the list; the long `slack_dm` turns (12-32 s) were not tool latency, as first guessed, but the model
writing 500-2,300 tokens, so nothing is faster there and the earlier line is what helps; (4) **`katniss mcp` serves reads concurrently**: read-class tools run on their own threads and
daemon connections (at most six), their replies carry their ids, and everything else (the handshake, every change, a batch, `ask_person`, `say`, `answer_preview`) keeps its order and
waits for the reads in flight, so the gate, the previews and the floor see changes one at a time as before. Per-tool timings from the daemon's side go to the trace
(`assistant` / `op`, with `ms`) so the next look can split model time from tool time. No change to a decision, a gate or a fidelity invariant.

## D77. Parakeet is a second pair of ears, and the default; whisper stays one setting away (human, 2026-12-03: "add parakeet as another voice input, don't remove whisper, build a setting where I can switch them, but switch over to parakeet"; amends D39 (3))
D39 dropped Parakeet because, in S1, it returned nothing on Hinglish and the English gap was small. On 2026-12-03 the human compared T3 Code's Parakeet with Katniss's whisper and found T3 hears their English much better. A read-only study
(25 of the human's recorded requests, same laptop) found: Katniss's whisper loses accuracy to its own speed settings (the window cut to the clip, a token cap; with the full window it matches Parakeet but takes ~2 s a request, D39's loops return
with a prompt), Parakeet is about as accurate as full whisper at ~0.15 s, writes no loops and fixes "Zira"/"Jira"; **every engine fails Indian names unless they are given in a list** (Parakeet with the list: 4 of 10 names, whisper as shipped: 1 of 10,
Qwen3-ASR-0.6B with a list: 7 of 10, not built). Built: **`assistant.ears`** (`parakeet` default, or `whisper`; read at every request, so live; Parakeet that is not installed falls back to whisper, and `katniss doctor` says so),
**`assistant.ears_words`** (the person's own names, comma separated), and a second helper, **`native/katniss-hear-parakeet.c`**, that speaks `katniss-hear`'s protocol (`ears.rs` drives either; a change of the setting restarts the helper at the next request).
The engine is transcribe.cpp (MIT, v0.5.2, built static by `native/hear-parakeet.sh`: one binary, Vulkan), the model Parakeet Unified English 0.6B Q8_0 (731 MB, CC-BY-4.0: credit NVIDIA and the Handy GGUF) and the Silero VAD in transcribe.cpp's format
(v6.2, MIT); both models are checksummed and in `~/.local/share/katniss/models`. **What it does on top of the model (T3 Code's list, minus streaming):** Silero VAD keeps only the speech (200 ms padding, 300 ms minimum silence, as whisper's helper does);
0.5 s of silence before and 1 s after the speech, because Parakeet drops its last words when the audio stops abruptly; **phrase boosting** (a +3 logit bonus, offline runs only) from a list of the person's own words, "Katniss", her glossary, followed
and meeting people, projects and open Jira keys, at most 150 and without everyday words like "timer" (`ears::boost_words`, refreshed at most every 30 s into `~/.local/share/katniss/hear-words.txt`, 0600, read again by the helper when it changes);
**a filler filter** ("uh", "um", "hmm" and the comma after them: `heard::remove_fillers`, run on both engines). **Doubt:** Parakeet's token probabilities separate right words from wrong ones far less than whisper's (17 wrong words scored 0.68-0.98),
so its helper lists words under **0.85** (whisper 0.5), which flagged 5.5 % of words on the recorded clips and about 6 of 10 of the flagged ones in the names set were wrong; D74's holding of Slack writes from doubtful words works as before but is a weaker net
with Parakeet. **Not changed:** meetings (still `whisper-cli`, auto language), the wake word, the endpointing, D39's English-only rule (Parakeet is English only and returns nothing for most Hinglish, which is "I didn't catch that"), the clean-up
of whisper's loops (it still runs on both). **Open:** a fair comparison on 15 minutes of spontaneous headphone-mic speech (the 25 clips were read aloud on the laptop's mic); Qwen3-ASR-0.6B with a names list was the best on names in the study and is the
next candidate.

## D78. Her name is found by her ears, not by a keyword spotter (human, 2026-12-03: "Option A" after the spotter never fired on their voice; replaces D36's mechanism for the wake word, not its rules)
The human turned the wake word on (D36, A17.9) and saying "Katniss" did nothing. Measured on their own voice (laptop mic, 7 recordings of the name): Parakeet writes it "Cadness", "Kadnes", "Cadenz", "Kidneys", "Katniss", they say Kad-ness, not Kat-niss; sherpa-onnx's 3.3 MB keyword spotter fired on **0 of 7 at any threshold** (0.25 down to 0.005), 1 of 7 with spoken variants added to its keyword list and no better with boosts; it fires on clean synthetic speech ("Hey Katniss" 3 of 4 voices, bare "Katniss" about 1 of 4), so the install was right and the model is too small for an accent. The mic cannot tell phrases from the room either: on this laptop the median block of speech is 0.38 on `levels::level_of` and of the room 0.32, so no loudness rule finds phrases.
**Decided and built:** `wake.rs` keeps one mic stream and every half second asks her ears' helper for the speech in the last 4 s (**detector only**: the Silero VAD, a new mode of `katniss-hear-parakeet` asked for with the top bit of the sample count, 3.4 ms avg a probe), then has the same ears read each phrase the detector found (a phrase that has ended, or the first 1.8 s of one that goes on). If the words begin with her name (`heard::her_name_end`: "Katniss", "hey Katniss", and as it is said: letters that sound alike folded (c/q/g to k, d to t, e/y to i, z to s), one edit or two swapped neighbours from `katnis`, a word beginning k, ending s; also "Cat Ness") the open mic is **handed over** to `ears::start_with` with the phrase so far, so nothing is lost: "Katniss, start a timer" in one breath is a request (the name is left out of the words, `heard::after_her_name`), and the name alone starts listening with the usual 4 s of grace. Everything else is dropped; the audio stays in memory and goes only to the local ears. **Replayed on the human's recording** (7 phrases): 7 found as phrases, 6 read as her name (Gadness, Cadenz twice, Kadnes, Kidneys, Katniss; "Academic" not), and none in the two other recordings (about 2 minutes of the room and some speech). **Costs:** needs the Parakeet ears (`assistant.ears`; the whisper helper has no detector-only mode: the wake word says so and stays off), the ears stay loaded while it is on (about 0.7 GB; a probe doesn't count as use, a read does), Parakeet reads each phrase near the laptop (0.15 s each). **Unchanged:** D36's rules (off by default, off while a call is recorded, locked, asleep, on battery when set, while she speaks), the voice check, the 4 s grace. **Not changed:** the end of a wake request is still the level rule (0.9 s of quiet under -40 dBFS), which in this noisy room takes about 4 s after the last word; the detector could end it too. `native/wake.sh` and `katniss-wake` are no longer used. Also found: `native/hear-parakeet.sh` passed `-DGGML_VULKAN=ON`, which transcribe.cpp v0.5.2 ignores (its switch is `TRANSCRIBE_VULKAN`): the script failed to link on a clean cache; fixed.

## D79. A request by her name ends by the detector and the sentence, not by a count of quiet blocks; a follow-up window after she answers (human, 2026-12-03: "it stops as soon as i stop for a second to think … i always have to speak 'katniss' and wait a second … for follow ups", then "go and enroll my voice"; amends D78's "not changed" end rule)
**Why it stopped:** the end rule (A17.9) counted blocks quieter than -40 dBFS since the last block above -34 dBFS and ended at 27 (0.9 s); the count is never reset by a pause, and on this laptop the room's level sits around the same value, so a short pause ended it. **Now** (`ears::Pause`, `judge`): while a request started by her name is heard, the speech detector is asked every half second (3 ms a probe) about the last four seconds. Nothing said within 4 s of the name: closed, no model call. After speech: 1 s of quiet reads the words so far (her ears, 0.15 s); if they end like a finished sentence (Parakeet's full stop or question mark, or nothing readable) the request ends; otherwise it waits for **`assistant.think_secs`** (default 3) of quiet. Checked on the human's recordings with a 2 s pause cut into the middle of a sentence (5 clips): none ended in the pause; but Parakeet often writes no full stop at the end (3 of 5), and those wait the full `think_secs` after the last word, which is the price (set it to 2 to be quicker, 4 to be more patient). The old level rule remains only if the detector can't be asked. The talk key is unchanged (it ends when the key is let go; 120 s).
**Follow-up window** (`wake.rs`, **`assistant.follow_up_secs`**, default 8, 0 = off): after she finishes speaking an answer to a spoken request (the key or her name, within the last two minutes), the mic stays open that long; speech of half a second or more in it is the next request with no name (her voice's tail, 0.4 s, is let go; closed again while she speaks). A cough, a click or a word that isn't a request is let go **without a spoken "I didn't catch that"**, and so is a voice the check turns down (it may be someone else's speech nearby). Only while the wake word is on. **Voice check:** `katniss voice enroll` was run on the 36 clips of the human's requests on the laptop mic (leave-one-out: median 0.81, 34 of 36 above the act threshold 0.58, one 1 s clip at 0.18); `assistant.voice_check` is **not** turned on by this: a bare "Katniss" scores 0.50-0.61 on its own (too short), the check judges the whole request, and anyone's speech can start a follow-up until the human turns it on (Settings, "Katniss acts only on your voice").
**Settings (human, 2026-12-03: "i need settings for all these - the 8 second listening period etc to be available in katniss settings"):** every wait above is a setting, in Settings under Voice and by voice (`settings_set`), validated: **`assistant.follow_up_secs`** (8; 0 to 60, 0 off), **`assistant.think_secs`** (3; 1 to 20, never shorter than the sentence pause), **`assistant.sentence_pause_secs`** (1; 1 to 5), **`assistant.name_grace_secs`** (4; 2 to 30), **`assistant.hold_max_secs`** (120; 10 to 120: the longest the talk key or her name records, her ears refuse more); with the existing **`assistant.wake_word`**, **`assistant.wake_ac_only`**, **`assistant.ears`**, **`assistant.voice_check`**. All live (read at the next request). Not settings, on purpose: the half-second probe, the 0.4 s guard after her voice, the half second of speech that makes a follow-up.


## D80. Six fixes from real use: the pill, a yes for several, a yes that wasn't heard, a wider acknowledgement, the follow-up window only for her name (human, 2026-12-03; amends D79 and A18.4)
1. **The minimized Island never shows a whole answer before she says it** (`VoiceIsland.miniText`): until her voice starts streaming the words it holds a dot; silent turns still show the text whole.
2. **A yes or no for several things together** (`orchestra::plural_answer`, `Route::All`): "yes to both", "send all of them", "go ahead with everything", "cancel them all" answer every waiting *preview* across the topics at once (the floor's first;
   questions and offers need their own words), and when only one topic waits they are the same as a yes. Anything that adds a name or a condition ("yes to all except the Jira one", "send all 13") is not this: it goes to her, who reads it whole.
   The floor's 60 s rule still applies to the floor's own item.
3. **A "yes" that came back empty** (trace of 2026-12-03: 38 of 560 heard clips were empty, 25 of them Parakeet's "..." for a one-word clip of about a second, most of them the person's "yes"): a clip with speech but no words is heard a second time
   said twice with a pause between (`ears::retry_doubled`; on synthetic clips in noise this recovered about half), the two copies collapsed to one. The audio stays in memory (the ears never write it).
4. **Her acknowledgements have wide pools** (`ack.rs`: 40 neutral, 18 for a retry, 18 after a no, 14 and 12 for a commitment; `HOST_FIRST`, 27 first words after a few quiet seconds, with a no-repeat history of the last eight; `narrate::still` 21): the
   old 5 to 12 per cell repeated within a few turns. New lines are rendered ahead in the background like the others.
5. **The follow-up window is for requests that began with her name** (`assistant.follow_up_after_key`, default off): a request held by the key is answered and the mic stays shut; on, the key's requests open it too. A request inside the window keeps it open.

## D81. Claude's other tools, used directly: reads at once, changes wait for the person's yes (human, 2026-12-03: "the claude it uses already has access to a lot of MCPs, which I would like to use directly by command instead of routing through T3"; chosen "reads direct, changes ask your yes", "whatever claude has access to, all of them"; amends D31's isolation of her session and PLAN §1.6's redaction for these tools only)
**What:** `assistant.outside_mcp` (default empty) lists servers by name from the account's Claude config (`<assistant.claude_config_dir>/.claude.json`: figma, jira, sentry, axiom, atlassian, webflow, serena, dokploy-mcp on this laptop); `director::start_brain` copies them into her session's
`mcp.json` (still `--strict-mcp-config`, her own server first) and passes `--settings` with a `PreToolUse` hook on `mcp__(those)__.*` that runs `katniss outside-gate`. The hook asks the daemon (`outside_gate`): **a read passes at once** (`outside::is_read`: no word of the tool's name is a change, and a
read verb is among its first two: `get_`, `list_`, `search_`, `read_`, `whoami`, Dokploy's `application-readLogs`); **anything else, and anything unknown, is held as a preview for the person's yes and refused for now** (`outside_grant` as a held op, the same path as her other changes): the refusal tells her to say in one sentence what she would do and stop; their yes, read by her (`answer_preview`, D57), runs the grant, she is told to call the tool again with the same arguments, and the retry passes the hook once (10 minutes, exact arguments). Her turn never blocks on the person (the first build blocked up to 75 s on a floor item that only a word list could answer; D82 replaced it). The model never grants (`outside_gate` and `outside_grant` are in `EXCLUDED`).
**Cost (corrected 2026-12-03, D82):** the first measurement used `--tools ""`, which left out `ToolSearch`, so every tool was loaded (247 tools, 329 000 tokens). With her real flags (`--tools ToolSearch`, `ENABLE_TOOL_SEARCH=true`) the other tools are found by search: figma, jira, dokploy and webflow add about 7 000 tokens to a new session (9 600 against 2 600 with none, $0.04 on sonnet) and all nine servers of the account about 5 500, so **`all` is a valid value** (every user-level server of the account but her own) and the person chose it. The claude.ai connectors (Gmail, Calendar, Drive, Slack, Docs) load only without `--strict-mcp-config` and are **not attached**.
**Privacy (changed rule):** what these tools read reaches her unredacted (it doesn't pass the MCP server that redacts); that is why the list is the person's and empty by default. Writes through her own tools (Slack, Jira, mail) keep their previews and redaction.
**Not built:** the claude.ai connectors; a card on the Island for a waiting change (it is said aloud and shown in the waiting count; yes and no by voice, key or typed); a per-tool allow list.

## D82. One mode: the director. The host's word lists are gone; the model reads the person's yes (human, 2026-12-03: "yes we can remove stream mode (and keep only what director requires) … not her backbone is a powerful LLM not a word-set. The only wordset required is her correction list"; amends D56, D31's host yes, D80 (2), D81)
**Removed:** `assistant.mode` (and its Settings row), the streams mode and everything only it used: the orchestrator's routing (`route`, `Route`, `Scene`, the console and card word commands, "next", "drop the Slack one", pick by name, follow-up and correction word tests), the per-request acknowledgement by keyword (`ack` cells), `assistant_split`/`assistant_note` and her `stream_split`/`stream_note` tools, `engine::run`/`start`/`route_turn`/`fast_path`, one model process per conversation (and `assistant.streams_max`, `assistant.idle_secs`), the legacy `katniss-llm::assistant` prompt (`SYSTEM`, `SAMPLES`, `args`, `Brain`), the `--director` flag of `katniss mcp --scope assistant` (it is always the director's list), `ack::fixed_lines` and the streams' `narrate` families; about 9 000 lines. **Kept (what the director uses):** the conversation and turn state, the mouth and her voice, the console and cards (her tools drive them), the floor (what waits for the person), previews and `run_answer`, announcements (`announce::news` into her turn), tasks and watches, `ack::HOST_FIRST` and `NO_REPLY`, `narrate::still`, `orchestra::{norm, content_words, subject_of, pick_tab, …}` as fuzzy search over names (T3 threads, tasks, tabs), and the correction lists (`heard.rs`, the ears' word list).
**The yes:** the host no longer matches "yes", "no", "yes to both" or anything else by words. While previews wait (in any topic, not only the one in front), her note lists them numbered, her turn starts with the person's words as they were said, and she answers for them with `answer_preview` (`yes`, `heard`, `which`), which the host runs only in the turn those words started, only for what waited then, once (D57, unchanged). "Yes dude", "yes to both", "go ahead but not the Jira one", "no leave it" are all hers to read. The price is one model turn (a few seconds) for a yes that used to be instant; the earlier instant path had failed on any phrasing it did not list (traced 2026-12-02: "Yes dude." was not matched and she said the start was still waiting). The voice check treats whatever is said while a preview waits as a possible yes (`ears::voice_check`), not only the words "yes".
**Her first words** are pre-rendered per voice at the key (`ack::director_lines`, once per voice: the first-words pool, the "no" lines and the "still" lines), which only the removed path used to do.
**Tests:** about 30 of the 96 integration tests of streams mode were deleted (they asserted its routing); the director's A22 tests, the voice tests (talk key, her name), the phone and routine tests stay, and the yes tests were rewritten to `answer_preview`. **Not covered any more:** the speech styles and sounds tests (they ran through the streams brain), a spoken turn's journal lines through the old helper; both need director versions.
## D83. Multi-step work on the laptop, full Hyprland and Omarchy control, and a secrets keeper (human, 2026-12-03: "make katniss much powerful in controlling this omarchy/hyprland system … multi step intelligent instructions … full control over hyprland and omarchy … a secrets or password manager baked in"; plan in three branches, P1 then P2 then P3)
**Found first (read-only):** her hands (D66) are live (`assistant.system_control` true, `hands.rail_exec` run): shell, run, windows (six verbs), files, keys, click, screen, root, sudo, claude. What was missing is not a tool but (a) a general rule in her prompt for work with several steps (find, check, act, verify, say plainly when nothing was found; the person's named app beats the default one), (b) a way to find a file by name and to open it with the default or a named app, (c) Hyprland verbs beyond six (launch on a workspace and verify, move all, tidy, fullscreen, resize, pin, groups, special workspaces, monitors) and the 557 `omarchy-*` commands, which she doesn't know, (d) any secrets keeper.
**P1 (branch `hands-multistep`):** a "Doing things" section in her prompt (general, not tied to this laptop); `hands{files} find` (host-side `fd`, then `plocate`, under the person's home; paths, never contents) and `hands{run} open` (default app through `xdg-open`, or the named app); no new dependency.
**P2:** probe the Hyprland 0.56 Lua shapes live, then extend `hands{windows}` and add `hands{omarchy}` (a classified list of `omarchy-*` commands with discovery). "Declutter" means tidy (group, spread, tile), never close: closing keeps the delete/process rails.
**P3, the secrets keeper (crate name `katniss-keep`: `katniss-vault` is the Obsidian writer).** Decided by the human: (1) values live in **her own encrypted file** (XChaCha20-Poly1305), its key in the keyring; (2) **Chrome import reads `Login Data` of every profile directly** and decrypts with the keyring's browser key; it is a command only the person runs (never a model tool), shows counts and sites first and writes after a yes; (3) **typing a secret into a window, speaking it aloud and writing it to a file each need the person's yes every time**; a copy to the clipboard runs at once unless the turn read outside text, is kept out of clipboard history (`x-kde-passwordManagerHint`) and cleared after about 30 s; (4) the model never sees a value (names and usernames only); the redactor also scrubs vault values from anything bound for a model; the phone refuses it (D67). **Dependencies approved for P3 (the human's yes, 2026-12-03):** the RustCrypto crates `chacha20poly1305`, and for the Chrome import `aes`, `cbc`, `pbkdf2`, `sha1`, `hmac` (`zeroize` is already in the lock). Nothing else new.
**Amends:** PLAN §1.10 ("secret files are never read" stays: the keeper's file is not readable through `hands{files}`); D66's keys rule (never into a password manager) stays; the keeper's own typing is a separate, confirmed path.

**As built (2026-12-03), what differs from the plan above.** *P1:* also `hands{run} path[, app]`. *P2:* `hands{windows}` gained workspaces, monitors, launch (starts the app, waits for its new window, moves it, reads the windows back), move_all, tidy (plan: strays go to the workspace their app lives on, big floating windows are tiled, nothing is closed; `apply:false` only describes), restore (one level of undo), fullscreen, pin, centre, resize, place, monitor, special; probed live on Hyprland 0.56.2: `window.move/float/resize/pin/fullscreen/center` honor `window = "address:…"` and `follow = false` leaves your focus alone (this corrects `docs/API-NOTES.md`, which said `window.move` has no window field); monitor moves are not verified (one monitor here). `hands{omarchy}` reads `omarchy commands --all --json` (Omarchy's own `# omarchy:` metadata, 556 commands), re-reads when the command folder, the dispatcher or the version file changes, and classifies by name (`katniss-hands/src/omarchy.rs`): reads and settings run; restarts, installs, resets and any command no rule names ask for a yes (so a command Omarchy adds later works after one yes); root ones need the sudo action; boot, disk, security and factory-reset ones are refused. *P3:* the keeper is `hands{keep}` (find/use/status), so it reuses the previews, the action log, the taint rule, the tool budget and the phone's refusal of all of `hands`; `katniss-keep` holds the encrypted file (`~/.local/share/katniss/keep.vault`, 0600, XChaCha20-Poly1305, a fresh nonce on every write, the previous file kept as `keep.prev`, its key in the keyring as `service katniss key keep-master`, never regenerated over an existing file); `katniss keep status|list|import|add|remove|copy` is the person's (not a tool, not a socket op: `import chrome` reads every profile's `Login Data` from a copy, decrypts with the keyring's browser key, and is idempotent); the keeper's files are `is_secret` (never read through her hands); a delivered value is registered with the redactor (`redact::watch`) so it is scrubbed from anything bound for a model; the clipboard copy uses `wl-copy --sensitive` (history skips it) and clears after 30 s only if the clipboard still holds it; typing uses `wtype -` on stdin and never presses Enter; saying it aloud spells it and goes through the voice directly, so it is never in her line journal or the clip cache. **Known:** the same site and user in two browser profiles with different passwords keeps the later profile's (3 such rows on this laptop); the 30-second clear is a thread in the daemon (a restart within it leaves the copy).
