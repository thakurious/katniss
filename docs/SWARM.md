# A swarm of workers for Katniss: research, and why it is parked (D76)

Researched 2026-12-02 (read-only, no code changed, no model call). The human asked how Katniss could work with a swarm of
agents (a lead that splits work, workers that run in parallel, results collected without slowing her voice), then asked
the sharper question: **would it have made the last two days of real use better?** The answer was no, so the swarm is
**parked, not rejected**: this file keeps what was found, so it can be picked up again with the numbers in §6 as the
trigger. What was built instead is §7.

Facts below are from the code (file:line at the time, `main` at 8fa40c6) and from read-only aggregate queries on
`katniss.sqlite` and `~/.cache/katniss/trace/` for 2026-12-01 and 2026-12-02 (tool names, counts and timings; no message text).

## 1. How she runs today, and where the limit is

- **One model session.** In `director` mode there is one persistent `claude -p` per day (`assistant/director.rs`, `Sess.brain`),
  resumed after a restart, compacted at 140k tokens. Tabs ("topics") are bookkeeping inside it. `streams_max` and the
  one-process-per-conversation code are the older streams mode.
- **One turn at a time.** `director::enqueue` / `kick`: a FIFO queue and one runner thread. A request from the person while a
  turn runs sets `interrupt` and cuts it; news (a finished thread, a watch, a routine) waits in line and never cuts anything.
  Caps: 240 s a turn, 90 s without a line (`engine.rs` `TURN_WAIT`, `LINE_WAIT`).
- **Her only built-in tool is `ToolSearch`** (`katniss-llm/src/assistant.rs` `BUILT_IN_TOOLS`): no Agent/Task, no Bash. All else
  is `mcp__katniss` (core tools always loaded, the rest deferred, D68).
- **`katniss mcp` was a serial loop** (`mcp/mod.rs` `serve`: read a line, handle it, write the reply): several tool calls in one
  model step ran one after another. Built in §7: reads now overlap.
- **The yes.** Reads, local changes and "outside" previews run; system and spend calls are held 300 s; a bare yes/no is matched by
  the host against the one visible floor item (`floor.rs`, `decide`); the model never confirms. D64: in the person's own turn,
  Slack, Jira and `t3_*` writes run at once, except merge, delete, release, project removal, connect. D74: a Slack write from
  doubtful words is a preview.
- **News.** Watchers tick every 2 s and write `assistant_news` (`tasks::news`); `announce::tick` waits for a 2 s pause (not while
  the key is held, recording, DND), batches at most 3, and `director::news` queues them as a `Why::News` request: **a full model
  request on the shared session** (about 129k cache-read tokens, 4.8 s on average).

## 2. What already runs side by side

| Piece | Parallel today | Limits |
|---|---|---|
| T3 coding threads | yes (`t3_start`/`t3_send` are fire-and-forget; each send gets a `watch_t3_run`, `t3::follow`) | no cap in Katniss; two threads in one project root can edit the same files; one watch per thread |
| Tasks and watches (`assistant_tasks`) | yes (remind, Slack reply, Jira, PR, T3 run; armed actions) | dedupe ignores `then_do` (`tasks.rs:150`); the armed fingerprint exists for PRs only; `task_watch what=pr` does not start T3's CI watch |
| Routines | yes, each run its own `claude -p` (`routines/run.rs`), card-limited MCP scope (`routines/scope.rs`) | `routines.max_running = 2`, `run_secs = 300`; no ToolSearch, so the whole tool list (about 45k tokens) is sent |
| Job lanes (summaries, daybook, meeting notes) | up to 3 `claude -p` (`runner.rs`) | run on the `personal` (Pro) account, not the assistant's (Team) |
| `hands claude` | one headless `claude -p`, 300 s | always asks first |

Not possible: two director turns; model reasoning in the background other than a routine or a T3 thread.
The usage guard (`katniss-llm/src/usage.rs`) covers `Client::call` and `stream_text` only, not the director or routines.

## 3. Designs that fit (compared)

| Design | Speed | Model calls / limits | Complexity | Safety |
|---|---|---|---|---|
| A. Claude Code subagents in her session (`Agent` tool, `--agents`) | fan-out in a turn; background completion in stream-json unverified | a context per subagent | lowest to try, but touches `parse_line`/`stream` | worst: they share her MCP connection, and "the person asked" is a **global flag** (`director::persons_turn`), so a worker finishing during a later voice turn could write at once |
| B. Host-owned background workers (`claude -p` per worker, `--scope worker`, routines pattern) | lead answers in ms; worker works on | one chain per worker, lean prompt, 6–12 tools | medium (reuses routine launch, `scope.rs`, tasks, news) | best: own allow-list, cannot see the person's turn |
| C. Role workers (Slack, Jira, mail, research, code) | as B | Haiku / Sonnet-medium by role | roles are cards, low on top of B | per-role allow-lists, read-only by default |
| D. Shared board | none | none | extend `assistant_tasks` with a `work` kind | visible, cancellable, deduped |
| E1. Concurrent MCP server | her own batched calls overlap | no extra model calls | small to medium | unchanged (built, §7) |
| E2. Fan-out/fan-in workers for lookups | only when lookups need several reasoning steps | N+1 requests | medium | read-only |
| F. Reviewer worker | adds latency | one Haiku call | low | useful after hard code checks |

**Safety rules any worker design must keep:** workers get their own scope (never her connection); read-only by default
(Slack/Jira/mail/memory/PR/thread reads); writes are proposals (pending actions, drafts) that the lead runs in the person's own
turn or the person confirms; merge, delete, release, `hands`, `heal`, settings, voice, learn, clipboard and screens are in no
worker scope; resolved ids, not heard words, go to workers; redaction on every result; their outputs are data, not
instructions; idempotence key per work item, exclusive claims on a thread/PR/Jira key/channel, a head fingerprint re-checked
before acting; one "stop all workers" op; per-worker `run_secs`, a daily request budget, kill on drain. The "no PR numbers in
replies to reporters" rule exists only as a learned lesson (D73) the lead reads; workers would not see it, so reporter-facing
drafting stays with the lead or becomes a code check.

## 4. Cost and speed notes

- The assistant account is the human's own Team seat (`personal-team-2`); the job lane uses a Pro seat (`personal`), which sat at
  0.97-0.98 utilization in `llm_usage`. The human says the subscription is not a limit for now.
- A lead turn is about 170-200k cache-read tokens; workers with a lean context should cost far less (estimate, unmeasured).
- Reads by `remote_read` start a new `slack-mcp`/`jira-mcp` process per call (`katniss-connect` `Conn::reading`): a persistent
  connection would be a separate speed-up.
- Not measurable from stored data: model time versus tool time inside a turn (`model_ms` is the whole turn).

## 5. A proof-of-concept plan, if it is picked up (agent-days, estimates)

| Phase | What | Days |
|---|---|---|
| P0 | per-tool timings; RSS per `claude -p`; assistant-account utilization; probes (do `Agent` background completions arrive in an idle stream-json session; does `parse_line` tolerate subagent lines) | 1-1.5 |
| P1 | fan out three read-only lookups, merge: a `worker` MCP scope with read tools, `work_start` returning task ids, code fan-in | 4-5 |
| P2 | background workers with news back: task kind `work`, batched news, `work_in_flight`, stop-all, budgets, utilization gate, kill on drain | 4-5 |
| P3 | role workers and proposed writes, claims table, reviewer | 5-8 |

## 6. What two real days showed (the reason it is parked)

- 360 turns completed, 248 of them the person's requests, **about 40 minutes of waiting**. The person's median gap between her
  answer and the next request was 42 s (1 of 232 gaps under 5 s); only 2 of 360 turns overlapped. There was no queue of demands;
  the long background work already runs in threads (about 150 thread runs watched) and routines.

| Real tool calls in the request | Turns | Average | Total wait |
|---|---|---|---|
| none | 56 | 2.5 s | 2 min |
| 1-2 | 125 | 7.8 s | 16 min |
| 3-5 | 43 | 15 s | 11 min |
| 6 or more | 24 | 27.6 s | 11 min |

- Slow turns are **serial chains**: 0.78 tool calls per model step, about 2.9 s a step, 6.8 steps for a turn with 3+ calls. A
  swarm does not shorten a dependent chain. Examples: 21 Jira calls (create 3, transition 3, log 6 worklogs) in 22 steps, 84 s;
  25 `integration_select` calls for "follow every DM" in 30 steps, 53 s (a genuine bulk request, not a loop); three to five Slack
  searches one per step.
- A swarm's ceiling on this usage: read-only multi-source lookups 14 turns / 4 min (batching alone saves about 2); bulk writes
  9 turns / 5 min (a worker could hide most of it, a bulk tool nearly as much). **About 5-8 of the 40 minutes.**
- The reviewer worker looked pointless: of 321 proposals, 298 were sent, 14 discarded, none edited before sending.
- `slack_dm` turns of 12-32 s were **not** tool latency (corrected from a first guess): they wrote 525-2,317 output tokens, so the
  time is the model writing a long message (45-72 tokens/s).
- First words: in 86% of turns that used tools her first words came after 80% of the turn (median 8.2 s, 73% later than 6 s);
  before D74's host line, 110 turns over 6.5 s had a spoken step line in only 17.

**Trigger to revisit:** more than about 15 long multi-source jobs a day (for example "go through every open ticket in three
projects and draft a status", "research this across Slack, mail and meetings while I keep talking"), or the per-tool timings (§7)
showing a lot of time in independent tool calls that the concurrent server does not recover.

## 7. What was built instead (D76, branch `self/swarm-research-and-speed`)

1. **Speak earlier** (`director.rs`, `katniss-llm/src/assistant.rs`): the host's plain first line comes as soon as she starts a
   tool call without having said anything (the start of the call is read from the stream), and after 3 s of silence instead of 6.
2. **Fewer steps** (her prompt; `integration_select` takes a list): independent writes go in one step as reads do, and many
   follows are one call and one preview instead of one per channel.
3. **The two oddities:** the 25-call "follow every DM" turn is fixed by the list form above; the long `slack_dm` is the model
   writing, so nothing is faster there and the earlier line is what helps.
4. **A concurrent MCP server** (`mcp/mod.rs`): read-class tools run on their own threads and daemon connections, at most six
   at once; everything else stays in order and waits for the reads in flight first. Per-tool timings go to the trace so the next
   look at the numbers can split model time from tool time.
