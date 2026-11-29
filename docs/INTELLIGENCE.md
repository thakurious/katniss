# Making her understand more and know more: research and a proposal (2026-11-29)

Status: **research, not a decision.** The human chose a direction on 2026-11-29 that goes further than §4: the model
directs and Katniss is the middle-man (D56, PLAN A22, spike S1). §4's word-list router (step 3) is dropped; its measurement,
referent block, continuity, tool diet, situational context, people and memory steps live on inside A22. Nothing here changes D-entries or the PLAN until the human picks from §4. Sources: an
audit of what she sees per turn (code, the trace, 103 stored turns, six real-use runs), an inventory of the data on this
laptop, external research (2024–2026, primary sources where possible), and the voice-path runs of 2026-11-29 (PROGRESS).

## 1. Where her understanding fails today (measured)

| # | Finding | Evidence |
|---|---|---|
| 1 | **Routing is hand-written word lists, and they generalise poorly.** Which stream, follow-up or new, yes/no, tabs, filters: ~1,160 string literals in `orchestra.rs`. The model cannot move a request the host put in the wrong stream. | 16 of 90 routed requests clearly misrouted (~18%, trace 2026-11-29); every real-use round on new words got ~6 of 20 wrong, 0–2 after its own fixes; the routing corpus (55) was written from the same sessions the rules were tuned on. |
| 2 | **Her memory of a conversation is the life of one `claude -p` process.** It dies after 180 s idle or on eviction; a follow-up then starts with no history. 52% of requests open a new stream with no history at all. Nothing is summarised across streams or days. | `engine.rs` reaper/evict; 47 of 90 routes "New"; `context.rs` sends only notes; the planned 30-minute summary isn't built (`PLAN.md`). |
| 3 | **She learns nothing from corrections.** "No, I meant the mail one" fixes the moment only; no preference store, no alias table (D44's `voice_aliases` isn't built); the ears' vocabulary is only DB names (so "Jazer" is heard "Juser"/"user"). | No table holds preferences or aliases; `heard.rs` vocabulary. |
| 4 | **She doesn't know what the person is doing.** The screen `context` parameter exists but no caller sends it; window focus has 0 rows (A9.4 never built); no recent-activity picture (A17.11 §1 promised "the last 15 minutes"). | grep: no sender of `context`; `window_spans` empty. |
| 5 | **She knows names, not people.** `people` has 8 rows, names only; Slack ids, email senders, Jira assignees, PR authors, meeting speakers and session-summary names are never joined. No project ↔ Jira ↔ channel links. | Inventory §2. |
| 6 | **The tool list is the cost of every request.** 272 tools live, 134 kB as sent (the 70 kB test measures 223 tools with Slack and Jira off, without annotations); ~38k tokens, 88% of each request's input. Confusable pairs: `search_slack`/`slack_search`, `get_jira_issue`/`jira_get_issue`, `start_timer`/`timer_start`, `status`/`health_check`/`doctor`. Only 32 tools were used in 103 turns. | Audit §5; `her_tool_list_stays_small`. |
| 7 | **Retrieval she has but doesn't use.** Hybrid memory search (3,943 chunks) and the code index (66k chunks) exist; `search_memory` was called 0 times in 103 turns. Slack, mail and Jira aren't in the vector index. | Inventory §3. |
| 8 | **Her prompt contradicts her tools**: "you can't wait, watch or do something later" (she has `task_watch`); a sample line "I can't set a countdown" (`timer_start` exists); "never call a tool to list todos" vs naming `list_todos` in a results block. | `katniss-llm/src/assistant.rs:58,78,123`. |
| 9 | **Slow first answer by voice.** Acknowledgement at 0.55 s median, but the first sound of the actual answer at 8.7 s median (3.5–16 s) on 12 spoken turns; Slack questions take 4–5 requests. | `assistant_lines`. |
| 10 | **Silent failures.** A turn with no tools answered anyway; lines she chose not to say left no trace. Both fixed on 2026-11-29, but the lesson stands: every degradation must be loud and traced. | PROGRESS (night, by voice). |

## 2. What the field knows (the parts that apply here)

- **Context engineering** ([Anthropic, Sep 2025](https://www.anthropic.com/engineering/effective-context-engineering-for-ai-agents); [Chroma, Context Rot](https://www.trychroma.com/research/context-rot)): a small stable identity block up front, everything else fetched just in time; accuracy falls as context grows, so a focused 300-token prompt beat a 113k one on LongMemEval. **Prompt caching** keys on tools → system → messages: volatile facts (time, tab, rows) belong at the *end* of the user message.
- **Many tools hurt** ([Anthropic, Advanced tool use, Nov 2025](https://www.anthropic.com/engineering/advanced-tool-use)): deferred loading with tool search cut definitions from ~77k to ~8.7k tokens and *raised* accuracy (49→74%, 79.5→88.1%); tool-use examples raised complex-argument accuracy 72→90%. GitHub cut Copilot's default tools from 40 to 13 and routed the rest by embeddings ([Nov 2025](https://github.blog/ai-and-ml/github-copilot/how-were-making-github-copilot-smarter-with-fewer-tools/)). Merge overlapping tools ([Writing tools for agents](https://www.anthropic.com/engineering/writing-tools-for-agents)).
- **Memory** ([LongMemEval](https://arxiv.org/abs/2410.10813); [Zep/Graphiti](https://arxiv.org/abs/2501.13956); [Mem0](https://arxiv.org/abs/2504.19413); [Letta's benchmark](https://www.letta.com/blog/benchmarking-ai-agent-memory)): fine-grained fact units, time-aware queries ("last Tuesday" → a date range), facts with validity intervals, and an explicit "I don't have that". Letta found a plain file plus a good search tool rivals elaborate memory systems: the agent's retrieval habit matters most. **Preferences are not applied unless surfaced at the point of use** ([PrefEval](https://arxiv.org/abs/2502.09597): < 10% after ~10 turns).
- **References like "the second one", "him", "that"** ([ReALM, Apple](https://arxiv.org/abs/2403.20329)): encode the on-screen and recent entities as text with positions; a small model matched GPT-4. Dialogue state as functions ([FnCTOD](https://arxiv.org/abs/2402.10466)) and rewriting a follow-up into a standalone request ([2410.07797](https://arxiv.org/pdf/2410.07797), up to +31.7%) both help.
- **Routing**: embedding routers over labelled examples are fast and competitive on fixed intents, weaker on negation and ambiguity; hand them only confident cases ([RouteLLM](https://arxiv.org/abs/2406.18665); GitHub above).
- **Clarifying**: models are poor at noticing their own ambiguity ([CLAMBER](https://arxiv.org/abs/2405.12063)); ask only when the alternatives lead to different actions with a real cost.
- **Ambient context with privacy** ([Recall redesign](https://blogs.windows.com/windowsexperience/2024/09/27/update-on-recall-security-and-privacy-architecture/); Apple App Intents): send entity ids, not pixels or titles; per-app exclusions, pause, delete by range.
- **Proactive help** ([Chen et al., 2410.04596](https://arxiv.org/html/2410.04596v2); [ProactiveBench](https://arxiv.org/abs/2410.12361)): timed, rare suggestions at natural breaks beat persistent ones (90% vs 47% preferred); predicting when help is wanted tops out at ~66% F1.
- **Evaluation** ([Demystifying evals, Jan 2026](https://www.anthropic.com/engineering/demystifying-evals-for-ai-agents)): 20–50 tasks from real failures first; separate regression (≈100%) from capability evals; read transcripts; implicit online signals.
- **Voice latency** ([LiveKit](https://docs.livekit.io/agents/logic/turns/tuning/); [PredGen](https://arxiv.org/abs/2506.15556); speculative tool execution [2610.07641](https://arxiv.org/abs/2610.07641)): start work on partial speech, prefetch likely reads, never *act* on speculation.

## 3. What follows for her

The model is rarely the problem; what surrounds it is. She is handed the wrong stream (word lists), forgets as soon as a
process ends, can't see what the person is doing, can't tell people apart, and reads 38k tokens of tools to pick one of
32. Each fix below moves a decision from a brittle rule to something measured, or moves knowledge from "she'd have to go
and look" to "it's in front of her when it matters".

## 4. Proposal, in the order to do it

Every step comes with its measurement; nothing ships on "it felt better".

1. **Measure first (days, no model in `cargo test`).** A voice-path golden set: (what was heard, open tabs, visible rows,
   waiting items) → (stream, tab, tool, arguments), built from the failures of 2026-11-29 and held out from tuning. Run the
   host router on it in `cargo test`; the model side in the opt-in D49 eval. Online signals, logged per route and tool:
   "no, I meant…", a rephrase within 10 s, an undo, a declined preview, a manual tab switch right after routing. That gives
   a **correction rate**, and every correction becomes a labelled example.
2. **A referent block every turn (low cost, high value).** At the tail of the message (cache-safe): open tabs with index,
   title and kind; the visible rows with ordinals and ids; the last five entities mentioned, with types; what is waiting.
   "The second one", "him", "that PR" resolve against explicit candidates; the host can resolve the easy ones itself.
3. **A learned router in front of the word lists.** Embed the request (EmbeddingGemma is already local; the panel's budget is
   ≤ 60 ms) and compare it to labelled examples of each decision (new vs follow-up vs answer vs tab vs filter), with the
   candidates from step 2. Act only above a confidence threshold; below it, the model decides. Corrections add examples, so
   new phrasings stop needing code. Keep the word lists as the fallback at first. Give the model a `stream_move` so a
   wrong stream can be fixed instead of answered in.
4. **Continuity.** When a stream's process ends, keep a five-line summary (from its stored turns, no model) and give it back
   when the stream resumes; give every stream the other streams' last answer in one line; a daily summary of her own
   conversations joins the Daybook.
5. **Tool diet and honest size.** Merge the confusable pairs; keep ~30 core tools always loaded (the 32 she actually uses)
   and defer the rest behind tool search (try `ENABLE_TOOL_SEARCH`, or a fixed core set plus a `find_tool`); add one or two
   examples to the hard tools; make the size test measure what is sent with Slack and Jira on. Fix the prompt's
   contradictions. Measure with step 1: accuracy, requests per turn, time to first word.
6. **What the person is doing (local, ids only).** Send the panel's view as `context`; map the focused window to an entity
   id (repo, Jira key, meeting) locally and send only the id; the last 15 minutes as entities (A17.11 §1). Window titles
   never leave the machine (§1.10).
7. **People and things, joined.** Deterministic joins first (Slack id ↔ email ↔ Jira account ↔ git author), then the
   person confirms the rest; an alias table (D44's `voice_aliases`) that the ears, the router and redaction all use; one
   `resolve` tool returning the entity and its neighbours. This also fixes names heard wrong.
8. **Corrections become preferences.** "Always X", "no, I meant Y", repeated corrections → short rules the person can see
   and edit in Settings; the few relevant ones injected per turn.
9. **Retrieval she'll use.** Put Slack, mail, Jira and Daybooks in the memory index; time-aware queries; make "what did we
   decide / what did X say" go through `search_memory` first.
10. **Latency by voice.** Warm process per stream with a cache-stable prefix; start the router, the referent block and
    likely reads on partial speech; a local acknowledgement that names the real intent.

## 5. Cost, privacy and what needs the human

- **No new dependencies** for steps 1–5 and 8–10 (embedding model, sqlite, the existing worker). Step 6 needs a window-focus
  collector (A9.4, planned). Step 7 is the biggest (weeks).
- **Model use:** steps 1–4 and 6–9 need no model at runtime beyond today; the D49 evals cost a stated number of requests per
  run. An idle-time consolidation job (summaries, rules) would use her subscription: needs the human's yes with a budget.
- **Privacy:** everything added to her context passes redaction (§1.6); screen context is ids, never titles; preferences
  are visible and deletable.
- **Decisions to ask about:** deferring tools (changes "all of them" from 2026-11-28 into "all of them, found when
  needed"); a `stream_move` tool; the summary job's budget.

**Suggested first slice (one branch, about a week):** step 1 (golden set + correction signals) and step 2 (referent block),
then step 3 on the same golden set, so the first number reported is the correction rate before and after.
