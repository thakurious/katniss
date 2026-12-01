# Views: Katniss on the phone (A33, D67)

The phone web app (`ui/phone/`) is the console, the Inbox, Today and Settings made for a thumb, on the same design system
(`tokens.json`) plus a thumb-sized extension (`tokens-phone.json`). It was designed on the canvas **"Katniss on the phone and the
watch"** (a private Claude Design canvas, 22 boards, 393×852, signed off 2026-12-01) and this file says what the
code does with it. Where the canvas and the code differ, the list at the end says why. The gateway's wire is `docs/PLAN.md` A33.5; this
file fixes the shapes A33.5 leaves open (§ Wire shapes the front end relies on) so the gateway step has something to implement.

## Tokens

- `ui/phone/tokens.css` is **generated** (`node scripts/phone-tokens.mjs`) from `tokens.json` and `tokens-phone.json`; the page's CSS,
  HTML and JS hold no colour, size or duration of their own (`python3 -I scripts/ds-lint.py --phone`, `// ds-allow:` for a deliberate
  exception). The manifest's two colours come from the same tokens.
- **Theme:** dark by default, light from `prefers-color-scheme`, and `data-theme="dark|light"` on `<html>` (the design system's
  attribute) overrides it (`?theme=light` sets it, for screenshots and tests). `theme-color` follows `--window` at run time.
- **Added by the phone** (`tokens-phone.json`): `working` / `working-text` (her amber: shapes / text), `on-working`, `you` (the person's
  own words), `hairline` (card outlines, one step brighter than `border` on a phone), `mark-ground`; the thumb scale `sp-*` (the 4 px grid
  with half steps), `radius-cell … radius-sheet`, `size-*` (touch 44, field 48, chip 36, tab bar 56, hold button 88 …), the phone's type
  scale `t-*` (28/34 page title, 20/28 her line, 15/22 body, 14/20 row, 13, 12, 11) and four loop durations. **All in rem**, so the layout
  follows the person's text size: `html { font: -apple-system-body }` makes 1 rem the iPhone's Dynamic Type body size in a Home Screen web
  app (16 px elsewhere). The only px values are the hairline, the 16 px floor that keeps iOS from zooming a focused field, and the
  safe-area fallbacks.
- **Fonts:** the system's stacks (`Inter Variable, Inter, … system-ui`); nothing is loaded from the internet, so an iPhone draws SF
  where this laptop draws Inter. Icons are the Lucide geometry as inline SVG built by `js/icons.js`.
- **Her mark:** the bar widget's iris (three 88° arcs, 32° gaps, a dot; A30), in her amber. The canvas drew a placeholder (a ring, one
  arc, a dot); the real mark is used in the header, the empty states and the Home Screen icons (`scripts/phone-icons.py`).

## Layout

One column, `max-width: 30rem`, centred; 320–430 px portrait and landscape without horizontal page scroll (checked by
`scripts/phone-e2e.mjs`). Safe areas come from `env(safe-area-inset-*)` into `--inset-top/bottom/left/right` (the canvas's 59 px status
area and 34 px home indicator at 393×852). The app bar is `inset-top + 44`, the tab bar `56 + inset-bottom`, the dock (composer or
Stop, then the tabs) is sticky at the bottom, and a screen's own content scrolls inside it. Every control has a 44 px hit area (a chip,
the new-topic plus and the switches widen theirs with `::before`; the edges of earlier cards are a convenience tap beside the swipe and
the two screen-reader buttons, not a target).

## Screens

| Board | Screen | What it is |
|---|---|---|
| 1A | **Install** (iOS, not yet on the Home Screen) | Share → Add to Home Screen → open it. "Pair in this browser anyway" for a desktop or a person who only wants to look |
| 1B | **Pair** | eight cells for the code (a hidden field takes the typing; the 5th cell starts after a dash), *Pair* enabled at 8 characters, "Waiting for your laptop…" while the laptop's own yes is awaited, the error in words, "What happens next". "This phone was removed." shows here after a revocation |
| 1C | **Almost done** | "paired this phone as “<name>”"; the name (renamed through `phone_rename`), Notifications (a tap asks iOS; "Allowed" when granted; the reason in words when it can't), Microphone (a tap opens it once and stops it), *Open Katniss*, *Skip for now* |
| 2A | **Console** | app bar (her mark, "Katniss", the connection pill), topic chips (+ starts a new topic), the **deck**, the composer, the tabs |
| 2B | Listening | the deck gains a card "Listening" with her light's level, the timer and "Talk, then tap the arrow to send. The ✕ throws it away."; **changed from the canvas (tap to talk, below)**: the composer becomes ✕ · "Listening 00:07" · the arrow (send) |
| 2C | Working | the front card: what she heard (a check), the live step in her amber ("Asking Jira · moving AD-2340 1.4 s"), finished steps, a skeleton, "Her words type in here…"; the composer is replaced by *Stop* |
| 2D | Receipts | what ran (D64) with *Move back* / *Edit* / *Open*, her line, "Coding threads, Jira and Slack run when you ask…" |
| 3A | **Tap confirm** | a bottom sheet over the console: title, "Leaves your laptop", the preview whole, *No* / *Yes*, "Your tap is the yes…" |
| 3B | **Slide confirm** | the same sheet with "Can't be undone", the facts, **Slide to merge**, *Cancel* |
| 3C | **Refusal** | her line in words, the amber "Nothing ran." box, *Leave a note on the laptop*, the daemon's own "Only at your laptop" list |
| 3D | **Away** | "Your laptop is asleep." (with "Last seen at HH:MM" when this phone has seen it), the draft with *Send when it's back*, and "Or this phone is off the tailnet" with *Try again* |
| 4A | **Inbox** | "Needs you" (routine questions, her asks, a thread's question, previews waiting) newest first, one tap answers; "Done while you were out" |
| 4B | **Item** | opened from the Inbox or a notification: fetched now (`GET /v1/item/<id>`), her question, what was said, what she would send, *No* / *Yes*, *Say something else* |
| 4C | **Today** | the brief as one card, four tiles, Next, Due today |
| 4D | Push on the lock screen | **not an app screen** (iOS draws it); its payload rules are in § Push and are tested in `scripts/phone-test.mjs` |
| 5A | **Settings** | this phone, notifications by kind, "only when I'm away", what the lock screen shows, quiet hours, the test push, voice, Siri and Watch, paired devices, *Remove this phone*, Activity |
| 5B | **What this phone may do** | the verdict table in the daemon's own words |
| 5C | **Siri shortcut** | the four-action recipe with *Copy URL* and *Copy token* |
| 6A–6C | Light | the same screens under `prefers-color-scheme: light` |
| 7 | Apple Watch | **not an app screen**; Settings → Apple Watch is a sheet that says what the wrist gets and that the wrist Shortcut is unverified (W0) |

Pushed screens (Item, What this phone may do, Siri, Activity) hide the tab bar, as the canvas does, and have a back button.

### The deck (A28 for a thumb)

Topic chips switch topic; the card in front shows "N of M" and, up to seven cards, a dot each (the front one a short amber bar). The
edges of the two earlier cards peek above it. **Swipe sideways** flips (right = earlier, left = newer; 22 % of the card's width, with the
page's own vertical scroll left alone); the edge is a tap that goes back; a screen reader or keyboard has *Earlier card* / *Later card*
buttons (visually hidden) in the card's head. A new card comes to the front. Scrolling inside a long card is vertical.

Her states on the front card are `sending` → `hearing` → `working` (steps) → `saying` (her words as they arrive, cumulative) → `done`,
or `error`. A request typed here appears as a card at once ("Sending to your laptop") and is replaced by the laptop's own (by id, whichever
arrives first).

## Keys, as touch

| Laptop | Phone |
|---|---|
| ↵ (the primary action) | the primary button; the composer's keyboard *send* key; the round button turns into **send** when text is typed |
| Esc | back, or closing a sheet (scrim tap, Esc on an attached keyboard) |
| Ctrl K (action panel) | a bottom sheet (preview, quiet hours, remove, watch) |
| Ctrl 1–9 (chips) | the topic chips and the suggestion chips |
| ConfirmSheet | the bottom sheet; **slide** for the irreversible ones |
| Toast | above the composer: 2 s, or 6 s with *Undo* or a failure |
| the talk key | **tap** the mic to start, **tap the arrow** to send, **tap ✕** to throw it away (no holding, no sliding: see "Voice in") |
| Tab / ↑↓ | native focus order; every control is a real `<button>` or `<input>` |

## Verdict → UI

The daemon decides (`phone::gate`); `GET /v1/hello` carries its table in its own words and the app draws it:

| Verdict | In the app |
|---|---|
| `allow` | runs; its `said` is a toast; a card or receipt shows it |
| `tap` | a preview sheet; **Yes** is the person's confirm by id (`pending_confirm`), claimed once; a second answer finds it "already dealt with" and the sheet clears |
| `slide` | the same sheet with **Slide to confirm**: a native range input (so a drag, the arrow keys and a screen reader's adjust gesture all work), 96 % of the track, a jump bigger than 35 % (a tap on the track) is not a slide and springs back |
| `laptop` | "That needs your laptop." in words, "Nothing ran.", the list of what stays at the laptop; never a preview, never a toast with a code |
| not in the table | `laptop` (default-deny) |

The **stricter wins**: the preview's own verdict, the table's row for its op and A33.4's irreversible list
(`t3_pr_merge`, `jira_delete_*`, `jira_release_version`, `t3_project_remove`, `t3_connect`, Slack deletes) are combined, so a `tap`
preview of a merge is still a slide. The rule is enforced in the controller (`answerPreview` refuses a `yes` that didn't come with a slide)
as well as in the view. A spoken or typed "yes" is only a request, never a confirm (A33.4).

## QR pairing

The laptop's QR is a link ending in `#p=<code>` (PLAN A33.3). In the installed app, opening it fills the pairing page's code and
pairs at once ("Waiting for your laptop…"); the address is cleared. In Safari, before installing, the install page adds one line
under the title, "Your pairing code came with the QR. Add Katniss to your Home Screen and open it: it pairs by itself.", and the
manifest the page links carries the code as the installed app's start address. A code that is wrong or has expired shows the pairing
page's own error words and keeps the code in the cells to correct. A paired app ignores the fragment. Nothing is paired in Safari.

## Away, asleep, offline (A33.9)

| State | How the app knows | What it shows |
|---|---|---|
| online | the stream is open | normal |
| laptop asleep | the gateway's own `presence` event, or an op's `not_ready` / reason `asleep` | the banner "Your laptop is asleep." |
| asleep **or** off the tailnet | no answer at all (nothing here can tell them apart) | both cards, as 3D does; *Try again* reconnects |
| gateway stopped | `502/503/504` from `tailscale serve` that isn't the gateway's JSON | "The phone gateway is stopped." |
| removed | `401` | the pairing screen with "This phone was removed."; the token and everything kept are cleared |

**Nothing is queued silently.** The draft stays in the box (in memory only, never stored); *Send when it's back* is a switch the person
turns on, and when the laptop returns it sends and says "Sent 12 min late." The page reconnects on `visibilitychange`, `pageshow` and
`online` with `Last-Event-ID`; a client further behind than the gateway's 200 events gets a `resync` event and reloads `GET /v1/state`.

**The last deck stays (A33.9), read-only.** Under the banners (and the draft) the console draws "What you had before it went quiet" and
the deck exactly as the phone last had it: flipping back through the cards still works, every button inside a card (receipts' *Undo*,
*Review and answer*, suggestion chips) is disabled, and it is drawn dimmer. It is what is in the app's memory: **nothing of a conversation
is written to the phone's storage** (only the token and "last seen"), so an iOS-discarded page comes back empty until the laptop answers.
When the laptop returns the app reloads the picture (`resync`) and the same cards come back, not a second copy of them; the e2e against
the real gateway (`scripts/phone-gateway-e2e.mjs`) cuts the daemon off and back and checks "1 of 1" before and after.

## Push (A33.7)

The permission is asked only from a tap (Settings → Allow, or the first-run page), and only in a Home Screen app on iOS. The service
worker (`sw.js`, logic in `js/sw-logic.js`) handles `push` and `notificationclick`:

- a payload is `{id, line}`; the notification shows **one plain line of at most 90 characters** under the title "Katniss", with no
  actions, icon, image or link taken from the payload; a payload that can't be read still shows "Katniss needs you" (a silent push
  gets the subscription revoked);
- a tap opens `/?item=<id>` (the id must match `[A-Za-z0-9_-]{1,64}`); the app removes the query from the address and fetches
  `GET /v1/item/<id>`; **nothing in the payload or the link is ever drawn**; off the tailnet the page says "Connect to Tailscale to read
  more."; a Declarative Web Push (iOS 18.4+) uses the same `navigate`.
- the worker caches the app shell only (never a `/v1` response, a POST or the stream) and opens the app offline.

## Voice in (A33.8)

The mic is opened on a tap (`getUserMedia`, the `AudioContext` made in the same gesture), an `AudioWorklet` (`js/pcm-worklet.js`)
resamples to 16 kHz mono s16 and the page posts ~250 ms pieces to `POST /v1/voice` while she listens (≤ 60 s; 2 MB); every track is
stopped when it ends. `MediaRecorder` (`audio/mp4`) when the worklet can't run. Errors are words: blocked ("The microphone is blocked
for Katniss. Allow it in iOS Settings…"), none, can't record in the app ("…use the keyboard's dictation key"), too short, couldn't send.
**Not verified on an iPhone** (spike P2): the worklet in a Home Screen app, the permission prompt, the speed target.

What the laptop does with it (built, `crates/katniss-gateway/src/serve/voice.rs`, `crates/katnissd/src/phone/voice.rs`):

- **The wire.** Each piece: `Content-Type: audio/L16;rate=16000;channels=1` (the bytes are **little-endian** s16, as the phone's
  `Int16Array` holds them, whatever RFC 3551 says of the label's byte order; any other rate or channel count is refused), or an
  `audio/mp4` / `audio/webm` container (a *fragmented* mp4, as Safari's MediaRecorder makes: ffmpeg reads it from a pipe) cut anywhere;
  `X-Voice-Turn` (the app's id for this recording, letters, digits, `-` `_`, ≤ 64), `X-Voice-Seq` (rising from 0; the same seq again
  replaces itself, so a retry is harmless), `X-Voice-Final: 1` on the last request (an empty body, or the last of the audio),
  `X-Voice-Cancel: 1` to throw the recording away. A piece is answered `{ok: true}`; the final one `{ok, turn, heard, hear_ms?, said}`.
  `turn` is the request's own id exactly as `assistant_turn` returns it, and **`topic` is not in the reply** (the same as a typed
  request: she chooses the topic after the reply, and the `turn` event on the stream carries it; the app's card follows it).
- **Where it lives.** The gateway keeps the pieces **in memory only** until the final one (never a file, never a log line, dropped after
  90 s if nobody finishes, at most 2 recordings per phone and 8 in all, 600 pieces a minute per phone). The first piece also asks the
  daemon to warm her ears (`phone_voice {stage: "begin"}`), so whisper loads while the person talks, as the talk key does. The whole
  recording then goes to the daemon as one `phone_voice` op; the daemon decodes it, her ears hear it (`ears::transcribe`, the same
  whisper helper and `collapse_repeats` as the talk key), the audio is dropped, and the words are an `assistant_turn` with
  `source: "phone_voice"`, `speak: false`: a typed-equivalent request under the phone's gate. **No talk key, no wake word, no speaker
  check** (the voiceprint is of this laptop's microphone and would turn the person away on the phone's), **no chime, no Island face**.
  The model is told "by voice on the person's phone; speech recognition, may be misheard" and the words whisper was least sure of
  (the director reads them as heard; the vocabulary snapping of A17.4 runs for every request that isn't director-led, as for the talk key).
  The card shows what was heard (`heard` on the `turn` event) as it does for a typed request.
- **Limits.** The recording counts as one of the six requests to her a minute per phone (the daemon's, A33.3); the pieces do not
  count as operations.
- **Errors, in the closed set with words** (`error.reason`): `too_short` ("That was too short. Hold the mic while you talk."),
  `too_long` ("That was longer than a minute. Hold the mic for less and try again."), `nothing_heard` ("I didn't catch that. Hold the
  mic and try again."), `no_recording` (the recording was cancelled, dropped or never arrived), `unsupported` (a kind of recording it
  can't hear), `rate_limited`/`in_flight` (`busy`), `ears` (`not_ready`: her ears aren't installed), and the usual `asleep` when the laptop is.
- **Privacy.** The audio is not stored (no setting keeps it), not traced (the trace has the lengths and times, never the words),
  and not sent to a model; only the words go on, redacted by the engine like any request. The end-to-end test (`a41_hold_to_talk_…` in `crates/katniss/tests/assistant.rs`) searches the
  whole test tree for a piece of the audio after a turn and finds none.

## Copy

Sentence case, second person, no codes, no "error": "Your laptop is asleep." · "Can't reach your laptop." · "The phone gateway is
stopped." · "That needs your laptop." · "Nothing ran." · "This phone was removed." · "Connect to Tailscale to read more." · "Nothing
is sent until your laptop is back." · "Sent 12 min late." · "Your tap is the yes. She never confirms for you, and it can only be answered
once." · "That's already been dealt with." · dates "Today", "Tue 1 Dec", times 24-hour, "9 min", "in 25 min" (only inside the hour).

## Wire shapes the front end relies on (A33.5 leaves them open; the mock gateway implements exactly these)

- **Reply** of `POST /v1/op {op, params}` (+ `Idempotency-Key`): `{ok:true, said?, …data, preview?}` or
  `{ok:false, error:{code, message, reason?, detail?}}`; `code` ∈ the closed set of `proto.rs`; HTTP status follows the code, the body
  decides. `forbidden` + `reason:"needs_laptop"` for the verdict `laptop`; `not_ready` + `reason:"asleep"`; `401` + `reason:"revoked"`.
  A reply header `Katniss-Token` rotates the device token (A33.3).
- **`GET /v1/hello`**: `{ok, protocol, origin, laptop, vapid, server_time, verdicts:[{verdict, title, items:[words], ops:[op names]}]}`;
  the app computes "in 25 min" against `server_time`.
- **`GET /v1/state`** (`phone_state`): `{ok, topics:[{id, title, turns:[Turn]}], previews:[Preview], attention:[Item], today, presence:
  {laptop:"online|asleep", seen}, settings, devices:[{id, name, kind, self, seen, paired, ip?}], activity:[{at, words, outcome}], routines,
  last_event}`.
- **`today`** (no calendar, D23; `crates/katnissd/src/phone/today.rs`): `{headline, ts, tiles:[{value, label, note?:{text, tone}}],
  next:[{id, kind, icon, title, at? | note?, open?}], due:[{id, title, status: overdue|todo|running, key?}], more_due?}`. **Tiles** are
  counts of rows and a tile with no data is not drawn: *logged today* (the work log's total for the day, the running timer counting),
  *Jira, open* (the person's open issues in the local copy, with "N overdue"; only when there are Jira rows), *todos due* (due today or
  late, with "N overdue"), *routines running* (only when routines exist). **Next** is what is going on or waits now, in this order: a
  recording or call in progress, the running work timer ("30 min so far"), her questions (a routine's, one a thread asked), what a coding
  thread finished that hasn't been looked at, a countdown timer, drafts a routine holds; at most six, one line each, an icon and **one**
  accessory (a time, or a few words); a row with an `open` id is a button that opens the item. **Due today** is the todos due today or
  late, the late ones first, with a glyph and the Jira key; "and N more" after eight. "PRs that need you" is **not** a tile: the pull
  request rows don't say whether a review was asked of the person (their GitHub login isn't stored), so no count would be honest.
- **Undo** (V6). A local change the app asks for directly (`todo_add`, `todo_status`, `time_start`/`time_add`, a panel timer, a quiet rule, a
  rename, a setting; the app toasts the first kind, a settings switch is its own undo and says nothing) replies with `undo: {label, op, params, until}` (`until` in ms, 30 s ahead): the app puts it on the toast
  ("Marked it done. *Undo*") and pressing it is an ordinary op (a panel timer's goes through `panel_call`). A change she made during a
  turn has its receipt's `action: {label: "Undo" | "Move back", op: "assistant_undo", params: {turn}}` while the 30 s window is open (the
  phone names the turn, never a conversation); a second press, or one after the window, is "There's nothing I can undo now." and the
  app removes the button once it has worked. The inverse is worked out by the same recipes as hers (`assistant/undo.rs`). A Turn is `{id, heard, said, phase, saidDone, steps:[{n, text, ms, done}], blocks, receipts, previews:[id], error?, at}`.
- **Blocks:** `rows {title, rows:[{key?, title, status: todo|progress|overdue|done|suggested|running}], more?}`, `chips {chips:[{label, say}]}`,
  `mail {to, subject, body:[…]}`, `facts {title, mono?, ok?}`, `text {text}`. A button is `{label, say}` (a request to her), `{label, op,
  params, role?}`, `{label, review: previewId}` or `{label, open: itemId}`.
- **Preview:** `{id, op (the underlying op), verdict:"tap|slide", title, leaves?, danger?, icon?, summary, blocks, yes:{label, op:"pending_confirm",
  params:{action}}, no:{…"pending_discard"…}}`.
- **`GET /v1/events`** (SSE, `id:` numeric, a ping comment every 20 s): `event: assistant` with `data.kind` ∈ `topic`, `topic_closed`, `turn`
  `{topic, turn, heard, source}`, `listening`, `hearing`, `step {n, text, ms?, done?}`, `say {text (cumulative), done}`, `card {blocks}`,
  `preview {preview}`, `receipt {receipt}`, `error {error}`, `end`, `attention {item}`, `news {item}`; `event: pending {id, state}` (state other
  than `waiting` clears it: answered once, anywhere); `event: presence {laptop, seen}`; `event: routine|meeting {routines}`; `event: resync {}`.
- **Ops the app calls:** `assistant_turn {text, topic?, source:"phone"}` → `{turn, topic}`; `assistant_stop {turn}`; `pending_confirm|
  pending_discard {action}`; `routine_answer {event, answer}`; `leave_note {text}`; `phone_set {key, value}` (`notify.ask|done|news|brief`,
  `away_only`, `push_detail: line|generic`, `quiet {on, from, to}`, `speak_replies`); `phone_rename {name}`; `phone_test`; `phone_token {kind:
  "shortcut"}`; `phone_revoke {device:"self"}`; plus whatever a button names.
- **`POST /v1/voice`**: `Content-Type: audio/L16;rate=16000;channels=1` (or `audio/mp4`), headers `X-Voice-Turn` (client uuid), `X-Voice-Seq`,
  `X-Voice-Final: 1`, `X-Voice-Cancel: 1`; the final reply is `{ok, turn, topic}`; her words arrive on the stream.
- **`POST /v1/pair {code, name}`** → `{ok, device:{id, name}, token}` (the call returns after the laptop's yes, up to 5 minutes);
  **`GET /v1/item/<id>`** → `{ok, item:{id, kind, title, headline, quote?:{from, at, text}, would?:{label, text}, buttons, say?, fetched_at}}`.

### Push and the Shortcut as the daemon speaks them (A33.7, A33.12; D70)

- **`GET /v1/hello`'s `vapid`** is the laptop's public push key (65 bytes, uncompressed, base64url): the app's `applicationServerKey`. Empty
  while the phone is switched off.
- **`POST /v1/push {subscription}`** (the browser's `PushSubscription.toJSON()`) → `{ok, subscribed: true, service, said}`, or
  `400` with words when it names no push service Apple, Google, Mozilla or Microsoft run; **`DELETE /v1/push`** → `{ok, subscribed: false,
  said}`. Both are `phone_push` (`{subscription}` / `{on: false}`) to the daemon.
- **What a push carries**: `{id, line, badge}` (a Declarative one adds `web_push: 8030` and a `notification` the phone draws itself; the
  service worker reads only `id`, `line` and `badge`). `line` is at most 90 characters of redacted words (or "Katniss needs you" when
  Settings says so, or when it is empty); `id` is what `GET /v1/item/<id>` takes: `q<N>` (a routine's question), `p<N>`/`h<N>` (a preview),
  `n<N>` (news, a finished thread), `digest-<t>` (a burst: "3 things need you"), `notice-…` (about the phone itself), `test-<t>`, `t-<turn>`
  (a Shortcut's late answer). An item that has been dealt with answers 404 "That has already been dealt with."
- **`phone_test`** → `{sent: true, said}`, or `not_ready` with `reason` ∈ `no_subscription` ("…hasn't turned notifications on yet. In the
  app: Settings, Notifications, Allow."), `expired` (the service said the sign-up is gone; the daemon dropped it), `refused`, `unreachable`,
  `no_key`; always with words.
- **`phone_token {}`** (the app's Copy token; the laptop's own is the same without the app) → `{token, header: "Bearer …", url, device, qr_svg?,
  said}`: shown once, a new one ends the old. The Settings device list gains the phone's own Shortcut (`kind: "shortcut"`), drawn as
  "Shortcut · <phone>".
- **`POST /v1/shortcut {text, speak?: "none"|"audio"}`** with the **Shortcut's** token → `{ok, said, state, turn?}`, `state` ∈ `done`,
  `preview`, `needs_laptop`, `asleep` (503, and `error` too), `working` (she needed more than 25 s: her answer is pushed; `turn` names it).
  `speak: "audio"` adds `audio: null` and `audio_note`. An error answers `{ok: false, said, state, error: {code, reason, message}}` so a
  Shortcut can still read `said`; `403 wrong_token` is one kind of token at the other's door, `429` the six-a-minute limit. An
  `Idempotency-Key` makes a retried request answer, not run twice.

## Where the code differs from the canvas, and why

1. **Her mark** is the real one (A30), not the canvas's placeholder ring.
2. **Pairing code validity** reads "Valid for 5 minutes · one use": the phone can't know when the laptop made the code, so the board's
   live "4:12" countdown is not drawn.
3. **The name** is chosen after the laptop's yes (1C), as the board has it; the pairing request carries the device's default name
   and `phone_rename` applies the chosen one (open question).
4. **Rows wrap** (the board's Jira rows run to two lines) where the design system's list rows are one line: a title cut to "…" loses the
   point of a task on a phone.
5. **A tap on the round button with text typed sends it** (it turns into an arrow); the board only has the mic. A tap with nothing typed
   starts her listening (tap to talk replaced hold to talk: see "Voice in").
6. **"(D64)"** is not shown in the receipts' foot line: a decision number means nothing to the person.
7. **Away keeps the deck** (the board 3D shows only the banners and the draft; A33.9 says the last deck stays, read-only): it is drawn
   under them, dimmed, with its buttons disabled (§ Away).
8. **"Speak her replies here"** is drawn but off and disabled ("Coming later"): her voice on the phone is A33.15 step 6.
9. **The Settings, What-may-do and Siri boards are taller than a phone**: the app scrolls inside the screen.
10. **Badges and counts** come from data, so a screenshot shows the Inbox badge only when something waits.

## Checks

`scripts/phone-check.sh [--browser]`: tokens up to date, `ds-lint` (QML and `--phone`), `scripts/phone-test.mjs` (logic checks against
the mock), `scripts/phone-e2e.mjs` (17 browser checks); `scripts/phone-shots.mjs` for the screenshots next to the canvas. The human signs
off before any screenshot becomes a baseline.
