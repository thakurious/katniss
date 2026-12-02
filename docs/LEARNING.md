# Her learning: what she keeps from how the person works (design, 2026-12-02; D73)

Status: **built (all five phases, one branch `learning-design`), not installed, not pushed; §8 says what differs from this design.** Decisions: D73. Builds on `INTELLIGENCE.md` §4 steps 1 and 8 (correction signals; corrections become
preferences), D56 (the model directs), D62 (routines), D65/D72 (self-change), D68 (skills) and D40 (voice-controllable).

## 1. What "learning" means

No model is trained. She learns by turning what the person does into **lessons**: short, visible, editable statements that change what
she reads on each turn. The model still decides what to do (D56); a lesson is context, never a permission (as a skill is, D68). Every
lesson can be seen, explained ("why did you do that?"), edited, paused and forgotten.

## 2. What exists and what is missing

Exists (counts from this machine, 2026-12-02): `assistant_memory` (kinds `alias`, `preference`, `fact`: 9 / 10 / 2), skills (D68),
`knowledge.md` (People, projects), `assistant_turns` (430: heard vs understood, steps, undo), `pending_actions` (214 sent, 19 discarded),
`todos` (889), `time_entries`, `window_spans`, `actions.jsonl`, routines and their events.

Missing: (a) nothing records an outcome as a signal; (b) the edit made to a preview before sending is **lost**
(`integrations::replace_pending` overwrites `title`, `preview` and `payload` in place), and it is the best correction signal there is;
(c) nothing turns signals into lessons; (d) nothing measures whether a lesson helped.

## 3. The loop

Observe → distill → promote → apply → measure → forget.

### 3.1 Observe: the ledger

An append-only table `learn_events` in `katniss.sqlite` (local, never sent as is): `id, at, kind, capability, subject_ref, context (ids and
classes only), outcome, detail (redacted, ≤ 500 chars), origin ('person' only)`. Only events the **person** caused count (their words,
their key presses, their edits); anything she read from Slack, mail or Jira is never a source, so outside text cannot write a lesson.

| Signal | Kind | Source |
|---|---|---|
| "No, I meant…", a rephrase within 10 s | `correction` | `assistant_turns` |
| Undo of her action | `undo` | `assistant_undo`, `hands{undo}`, toast Undo |
| Preview discarded | `declined` | `pending_actions` state `discarded` |
| Preview edited, then sent | `edited` | **new**: keep `payload_original` and a field diff when `replace_pending` changes a pending row |
| Preview sent unchanged | `accepted` | `pending_actions` state `sent` |
| A mishearing fixed | `heard_fix` | `heard` vs `understood` |
| "Not a todo", a task accepted or dropped | `todo_verdict` | todos, meeting tasks |
| A Jira ticket she made, then changed by the person | `jira_fix` | Jira sync |
| Suggestion taken or skipped (with the rank it was shown at) | `suggestion` | inbox, routines' asks |
| Working pattern: time of day, project, tool, workflow shape | `pattern` | commits, sessions, `window_spans` (**local only**, ids and app classes; titles never leave) |

Written in the same transaction as the thing they describe (idempotent: one event per `(kind, subject_ref, at)`).

### 3.2 Distill, at three speeds

1. **Instant.** "Always…", "never…", "from now on…", "remember that…" becomes a lesson at once, with a receipt and an undo (like `skill_save`).
2. **Local, no model.** After each session and at day close: count repeats per `(capability, correction type)` and cluster the diffs
   of `edited` events (same field changed the same way). Output: candidates with an evidence count.
3. **Consolidation, once per day (D73 (1)).** At day close, when the machine is open and idle (never depends on night, §0.3), **one**
   Sonnet call reads the redacted ledger slice since the last run, the current lessons and the local candidates, and returns JSON:
   `[{kind, text, scope, evidence: [event ids], confidence, replaces?: lesson id}]`. The host validates the schema, rejects any candidate
   whose evidence ids don't exist or aren't `origin=person`, passes the text through the redactor, and stores it. One call per day is
   a hard cap in the job; a skipped day is skipped, never caught up. The call count is reported in the usage report (`llm_usage`).

### 3.3 Lessons

`lessons(id, kind, text ≤ 300 chars, scope, state, risk, evidence JSON, created, last_confirmed, uses, corrections_since, source)`.

| Kind | What it is | Lands in |
|---|---|---|
| `alias` | a name or term heard wrong | ears, redaction, `assistant_memory` alias |
| `default` | what she does when not told ("tickets go to the backlog, 3 points") | injected |
| `style` | how she writes for a person, channel or project | injected, scoped |
| `workflow` | a repeated multi-step job | a **drafted skill** (D68), shown for the person's edit |
| `example` | a (request, context) → (decision) pair | retrieved few-shot (`INTELLIGENCE` step 3) |
| `extraction` | what is and isn't a todo, a task, a decision | a house-rules block for the meeting/todo jobs |
| `arming` | "you send this unchanged every time" | a **proposal** to turn on a standing approval (D62); never on by itself |
| `code` | a fix to her own prompts or code | the D72 self-heal path, with the person's yes |

`scope` is `global`, `project:<id>`, `person:<id>` or `capability:<op>`. Existing `assistant_memory` rows migrate to lessons
(`source=taught`, state `active`), so the Settings view and the injection have one source.

### 3.4 Promote, by risk (D73 (2))

- **Low** (`alias`, `style` of formatting, `default` for new items): **active at once**, listed in the Learned view, one key to undo. The
  Island toast says "Noted: …  Undo" for 30 s (V6).
- **Medium** (`default`/`example` that change which tool or whom she contacts, `workflow`, `extraction`): a **candidate** until it has
  ≥ 3 events over ≥ 2 days and ≤ 1 contradiction, then it is offered once ("Keep / Edit / No"); used only after Keep.
  A taught ("always…") medium lesson is active at once: the person said it.
- **High** (anything `outside` or `system`, `arming`, `code`): never learned silently. Only a proposal the person turns on, with the
  same preview and confirmation rules as today. The model never confirms.

### 3.5 Apply

Each turn carries the top ~8 relevant active lessons (≤ 600 tokens), chosen by embedding similarity and scope (the panel's local
embedding model; ≤ 60 ms), at the tail of the message so the cached prefix is unchanged. Candidate lessons are never injected. The
ids injected per turn are stored on the turn (`assistant_turns.detail.lessons`), which is what answers "why did you do that?" and lets
step 3.6 attribute outcomes. What the model reads names no product (`the_model_reads_no_product_names`).

### 3.6 Measure and forget

- **Correction rate** per capability and per lesson scope (corrections + undos + declines + edits over uses). The first number is the
  baseline from phase 1, before any lesson is injected.
- A lesson is **kept** while its scope's correction rate does not rise after it started to apply; it is **retired** (state, not deleted:
  `.history`) when it is contradicted by the person twice, when its correction rate rises over 10 uses, or when it is unused for 60 days.
- Suggestions are logged with the rank shown, and un-nudged choices weigh more, so "she suggests, I accept, she learns it" does not
  reinforce itself.
- Corrections also grow the golden set of `INTELLIGENCE` step 1 (held out from tuning). `cargo test` uses the fake model and recorded
  transcripts; live evaluation stays the opt-in D49 run.
- Caps: 200 active lessons, 300 characters each; the least-used retire first. Evidence older than 90 days is summarised, then dropped.

## 4. Safety and privacy

- A lesson is words. It never widens what she may do (previews, the person's yes, D64's list, routines' cards stay as they are).
- Redaction before every ledger write and before the daily call (§1.6). Window titles, clipboard and secret files are never in the
  ledger. `pattern` events hold ids and app classes only and are never part of the daily call except as counts.
- Provenance on every lesson (`source`: taught / observed / consolidated, and the event ids). Only `origin=person` events count.
- The ledger and lessons are `0600` local data; `katniss forget` covers them; "pause learning" stops observing (globally, per scope).
- Everything she learned is shown in plain words and editable; nothing is hidden in a model.

## 5. Surfaces (D40, V1–V12)

One merged tool `learn{action}` (her tool list is at its size gate; the core stays under its budget by adding a variant, not a tool):
`list`, `show`, `why`, `teach`, `edit`, `forget`, `pause`, `resume`, `status`. Each is a socket op with typed arguments, a capability
entry (class `local`, undo = the previous text or state), example requests ("What have you learned about how I write to Mikrank?",
"Forget that", "Stop learning for today"), a spoken `said`, a golden transcript and one fake-model assistant test. CLI `katniss learn …`.
Settings gets "What she's learned" (a list of lessons: text, scope, evidence count, Keep / Edit / Forget; the day's candidates on top).
Design: `design/system/` is extended in the same commit as the view (anatomy, keys, content), checked with the harness.

## 6. Build order (one phase per branch; each with its acceptance line)

1. **Ledger and baseline (about a week, no model).** `learn_events`; the signals of §3.1 that exist today; keep the preview edit diff;
   `katniss learn status` prints counts and the correction rate per capability. *Accept:* a week of real use gives a number per
   capability, and each signal is shown once by id (idempotence test: running the collector twice writes nothing new).
2. **Teach and apply.** `lessons` table and migration of `assistant_memory`; instant lessons; the per-turn injection; `learn{list,
   show,why,teach,edit,forget}`; the Settings view. *Accept:* "from now on, tickets go to the backlog" changes the next turn's draft, "why"
   names the lesson, "forget that" undoes it; fake-model tests.
3. **Daily consolidation.** The job, the schema check, the candidates card, the one-call cap and its report. *Accept:* one run on a
   recorded ledger slice with the fake server yields the expected candidates; a live run (D49) counts one call.
4. **Workflows and arming.** Drafted skills from repeated sequences; arming proposals.
5. **Measure and retire.** Attribution, correction-rate comparison, automatic retirement, the golden set growth.

## 7. Risks and what is not done

- **Overfitting to one bad day:** the ≥ 2-day rule, the contradiction count and retirement.
- **Feedback loops:** rank-aware suggestion logging (§3.6).
- **Wrong or stale lessons:** every lesson is visible, can be asked about, and decays.
- **Third parties:** a lesson about a person is a style note about the person's own behaviour toward them, never their private content.
- **Not in scope (D73 (4)):** the meeting, todo and Jira extraction jobs and the memory daemon learn only through `extraction` lessons
  that the assistant's ledger can see (a "not a todo" the person gave); they do not get their own ledgers.
- **Cost:** one model call a day; the local steps use none. Anything above that is a new ask.

## 8. As built (2026-12-02), and where it differs from the design above

Code: `crates/katniss-core/src/learn.rs` (rules and storage, migration `026_learning.sql`), `crates/katnissd/src/assistant/learn.rs` (the `learn` op),
`crates/katnissd/src/learning.rs` (the job), `crates/katniss/src/learn.rs` (CLI), `crates/katniss/src/panel_learned.rs` (the Settings page), her tool
`learn` in `mcp/assistant.rs` (core set), her prompt paragraph in `katniss-llm/src/director.rs`.

**Built:** the ledger and the correction rate (`katniss learn status`); the preview's original and its field diff kept (`pending_actions.payload_original`;
`accepted`/`edited`/`declined` written when a preview is sent or discarded; an edit that cancels itself out is not a decline); `undo` events (her Undo and
the files undo); `todo_verdict` events (a suggested todo accepted or dismissed by the person); `pattern` events (counts only, for each finished day);
teach/edit/keep/forget/restore/pause/resume/why/status/note/distill/consolidate as one op and one merged tool; the per-turn block with the lessons
that bear on the request, their ids stored on the turn; local counting (three edits or three mishearings over two days make a default or an alias);
the daily consolidation (§3.2 (3)); retirement of observed lessons that were not used for 60 days or were corrected on more than three in ten uses;
the Settings page "What she's learned"; a drafted skill saved when a `workflow` lesson is kept.

**Differs from the design:**
- **Retrieval is lexical** (words shared with the request, a scope the request names, a little for use; two standing global style/default lessons ride
  along), not embeddings: no model call or worker in the turn's path. Embeddings can replace the scoring inside `learn::relevant` without changing anything else.
- **`assistant_memory` is not migrated.** It stays the store for what she was told with `remember`/`forget` (aliases, preferences, facts) and is still
  given whole in her prompt; `learn list` shows those rows read-only as `told` beside the lessons. The two meet in the Settings page.
- **The model reports corrections** (`learn note`), as D56 asks: no word list in the host recognises "no, I meant". `note` is refused unless the turn being
  answered came from the person. The deterministic "rephrase within 10 s" signal is not built.
- **Not built:** `jira_fix` events (nothing diffs a ticket she made against the person's later edit) and `suggestion` events (no op records which
  suggestion was shown at which rank; the model can still `note` one); an `arming` lesson cannot be turned on from the Settings page (it says where a
  standing approval is turned on: a routine's card) and a `code` lesson goes through the self-change path; skills from repeated workflows come only
  from the daily call (no local sequence detector); the held-out golden set does not yet grow from corrections (the ledger holds the material).
- **Risk of a `default`, `example` or `extraction` lesson** is `medium` unless the daily call says `low` and its words do not name an outward action
  (send, post, mail, reply, delete, merge, ...); then it goes live with its receipt. `alias` and `style` are low, `workflow` medium, `arming` and `code` high.
- **"At most one against"** is counted among the edits of the same field of the same kind of preview. What the person taught is never retired by counting.
- **The daily call:** the `learn` job runs every 30 minutes and counts without a model; the one call is made after 18:00 once the person has been idle 5
  minutes, or after 22:00 regardless, on the interactive model class (Sonnet), `purpose = learn-consolidate`, counted in `llm_usage`. The day is claimed
  before the call; if the call never happened (the account is waiting, the machine slept) the day is given back; if it failed, the day is spent and is not
  retried. A day with fewer than five outcomes makes no call. `katniss learn consolidate` makes it on request (the same one a day).
- **Pausing** stops observing (events, counting); the lessons already learned stay and are still used.

**Not done:** no live model call has been made (the D49 opt-in run would make exactly one); the daemon with this code is not installed, so the ledger is
empty until it is; the correction-rate baseline needs a week of real use.
