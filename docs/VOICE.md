# Voice-controllable by design (D40)

Everything a person can do in Katniss through Katniss, the Island, the bar widget or the CLI must also be doable by talking to the
voice assistant (PLAN A17). This file is the rule every feature follows from now on, the checklist a change is reviewed against, and
the format of the capability inventory. `CLAUDE.md` makes it binding; Katniss's own `CLAUDE.md` carries the generic half for Katniss's
features ("scriptable by design", §5).

The assistant reaches features only through ops: Katniss's `katnissd` socket ops and Katniss's socket ops (D35), described to the model
by the capability registry (A17.2). So "voice-controllable" means: **an op exists for it, the op is in the registry, and a person can
name its arguments out loud.**

## 1. The rules

**V1. One op behind every action.** Every action a person can take (a Katniss row action or key, a form's submit, a chip, a view's
command, an Island button, a bar-widget click, a CLI command, a setting) calls an `katnissd` op with a typed request. The UI holds no
logic of its own: if a view works something out (a filter, a default, a grouping, a summary, a prefilled field), that is an op or part
of one. A feature is not done while any of its actions exists only in the UI.

**V2. In the registry, or excluded with a reason.** Every op gets a capability entry: its name, the words the model reads (what it
does, when to use it, what it doesn't do), an argument schema, a class (V5), how to undo it (V6), the surfaces it is on (`mcp`,
`assistant`, `cli`), and two or more example requests as a person would say them. An op that must not be reachable by voice gets an
`EXCLUDED` line with the reason (for example `config_set`: "settings are the person's own, D25"). The coverage test (A17.2) fails the
build for an op that has neither. Until the registry is code, the entry is a row in `docs/CAPABILITIES.md`.

**V3. Arguments a person can say.** Every argument someone would name can be given the way they say it: titles and names, dates and
times in words ("tomorrow", "next Friday", "at four"), durations ("an hour and a half"), Jira keys and PR numbers. An op that needs an
internal id also has a way to get it from words: a `resolve` kind, or a text filter on its list op. A new kind of thing (a new entity,
a new integration's objects) is added to `resolve` and to the speech vocabulary (the names, keys and command words that the
speech-to-text cleanup snaps near-misses to, A17.4), or it will be misheard.

**V4. "This" works.** A view that shows or selects an item tells the assistant what it is (view id and row) when the assistant is opened
from it or while it is on screen, so "mark this done" or "send this to Jazer" acts on what the person is looking at.

**V5. A class, and the person confirms what leaves.** Each capability is one of: `read`, `local` (changes Katniss's or Katniss's own
data, can be undone), `outside` (reaches another person or service: Slack, mail, Jira, social), `system` (the session or a process:
shutting down, ending a process, deleting), `spend` (uses the model subscription), `person-only` (settings, sign-ins, purges, confirming).
`outside` and `system` actions are previews (a pending action or an A16 diff) that the person confirms with ↵, a click or a spoken
yes matched by the host (D31); the model never confirms. Exceptions: what the person types runs at once (D58), and what the person
asks of their coding threads, Jira and Slack runs at once, spoken too, except merges, deletes and releases (D64). `spend` says the call count before it runs. `person-only` is never an MCP tool for agents; for the voice assistant it is a
`system` capability the person confirms (D41).

**V6. Local changes can be undone.** Every `local` capability names its undo (an inverse op, or the previous value it restores), and the
assistant offers it for 30 seconds ("Done. Undo?").

**V7. Saying it twice is safe.** A repeated request doesn't do a thing twice when twice would be wrong: creating ops detect the same
request made moments ago, and confirmations are claimed once (CLAUDE.md's idempotence rule, applied to voice).

**V8. Answers that can be spoken.** Every op's reply carries `said`: one or two plain English sentences a person would want to hear
(no IDs, URLs, markdown or tables; numbers and dates in words), next to the data for the screen. Errors say what went wrong and what
the person can do, in words, not codes.

**V9. Lists answer questions.** List and search ops take text, date and status filters and a limit, and return counts, so "how many tasks
are due this week" or "what did Jazer say yesterday" is one call, not several. Every extra model round trip costs about 1.5 s (A17.3).

**V10. Long work says what it is doing.** An op that takes more than a second streams steps in words ("Reading today's Daybook", "Asking
Jira") that the Island shows and the assistant can say.

**V11. Privacy by class.** What must never reach a model is never in a capability's output: window titles, screenshots, secret files
(§1.10); a screenshot or image the person asks to attach to a coding-agent thread goes to that thread, not to her model
(D52). Clipboard history only through the assistant, on request (D38). Every string an op returns to the assistant is redacted again
(§1.6). An integration's write tools are reached only through `outside` previews.

**V12. Tested by voice, without a model.** A new capability ships with its registry entry (or `CAPABILITIES.md` row), the coverage test
passing, and an assistant test that turns one of its example requests into the right op call using a fake `claude` replaying a
recorded tool call (no model in tests, CLAUDE.md). Its example requests join the spoken eval set (`scripts/a17-voice-requests.py`).

## 2. Checklist for a change

- [ ] Every new action in Katniss, the Island, the bar widget or the CLI calls an op; nothing is computed only in the UI (V1).
- [ ] Each new op has a capability entry with class, undo, surfaces and example requests, or an `EXCLUDED` reason (V2, V5, V6).
- [ ] Its arguments can be said: names and titles resolve, dates and durations in words, new kinds are in `resolve` and the
      vocabulary (V3).
- [ ] A view that shows an item passes it as context (V4).
- [ ] `outside` and `system` go through a preview; nothing is sent or deleted by the model alone (V5).
- [ ] The reply has `said`; errors are in words (V8). Lists filter and count (V9). Slow work streams steps (V10).
- [ ] Nothing in the output that §1.10 keeps on the machine (V11).
- [ ] Coverage test green (for the crate you touched), one fake-model assistant test per *new* capability (none for a small
      change to an existing one), examples added to the eval set (V12).

## 3. How it is enforced

- **Now:** this checklist in review, and `docs/CAPABILITIES.md` (the inventory, §6) updated in the same commit as the feature.
- **From A17.2:** the capability registry in code, and the coverage test that fails on any `katnissd` op or Katniss op without an entry
  or an exclusion.
- **From A17.3:** the fake-model assistant tests, and the end-to-end acceptance of A17.

## 4. What does not have to be voice-controllable

Since D41 nothing a person can do is off limits for the voice assistant: what D25 and D38 kept as the person's (confirming,
discarding, settings, sign-ins, purging, resolving Inbox items, clipboard clear/pause/import, Katniss's settings) is a capability
too, in the `system` class (or `spend`), so it is a preview or a question the person answers by voice, ↵ or a click; the model
never answers it itself (D31). D26's social posts stay ↵ in Katniss (LinkedIn's terms). What remains excluded is what is not an
action: handshakes, event streams, the extension and panel wire, and moving inside a view with the mouse or keys (selection,
scrolling, paging, resizing). Each is listed with its reason, so a gap is never silent. Agents on the MCP keep D25 (`person-only`
there means "not a tool").

## 5. Katniss's side (generic, in Katniss's `CLAUDE.md`)

Katniss stays standalone and AI-free (D1), so its rule says nothing about voice or Katniss: **every user-facing action is a socket op**
(`PROTOCOL.md`) with typed parameters; the QML calls the op and never does the action itself; ops accept names and text queries, not
only ids; and each op says whether it needs a second confirmation. Any client (the CLI, a script, an extension) can then do what the
panel does, and Katniss's assistant uses that through D35.

## 6. The capability inventory (`docs/CAPABILITIES.md`)

One row per action a person can take, across Katniss's own views and Katniss's (views, Island, bar widget, CLI):

| Surface | Action (as the person sees it) | Op (Katniss or Katniss) | Class | Undo | Speakable arguments | Example request | Status |
|---|---|---|---|---|---|---|---|

Status is one of: `voice-ready` (the op exists, the MCP or assistant can call it, arguments can be said), `op-only` (the op exists but
is not yet a tool), `ui-only` (no op: a gap to fix under V1), `excluded` (with the reason, §4). The capability audit (the next step
after A17's spikes) fills it from the real code: every `katnissd` op, every Katniss op, every Katniss and Katniss view's actions and keys.
