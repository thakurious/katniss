# Console

Her console (PLAN A21, D55): the Island grown into a chat of turns with **a tab per stream**, her only screen. Designed and
signed off in Claude Design ("Katniss — Console", a private Claude Design canvas, 2026-11-29); the code is
`ui/qml/Katniss/ConsoleView.qml`, drawn by `IslandView` when her activity carries a `console` block (`island-console`).

**The concept:** the filament of `VoiceIsland` carries on at every size. Her thread of light is the console's top edge: a
comet runs it while the visible stream works, it lights while she speaks. The tabs hang on the thread as **beads**; the
visible tab's bead stretches into a bar of her light: that tab holds the floor, and a bare yes answers only it. The tab she
is speaking for (an answer, a question, a preview) comes to the front as she says it, unless the person chose a tab in the
last 8 s (D55 amended 2026-11-29). The strip
shows what fits; the rest wait behind "+N" (the overview). A **finished tab leaves by itself** after 20 minutes neither used
nor in front (an answer never seen: an hour); a tab that works, waits for the person or watches never does. It isn't
closed: a new request or an announcement brings it back (2026-11-29, the human).

**Provide (`console`, ≤ 256 KiB):** `shape` (pill, face, card, console, overview), `width` (560, 720, 880), `tabs[{stream,
title, glyph: thinking|needs|watch|done|failed, fresh, visible}]`, `visible`, `turns[{heard, lede, reveal?, state, step{text, live},
blocks[], buttons[]}]`, `overview[{conversation, subject, state, thinking, text}]`, `focus`, `pinned`. Blocks are the renderer's
(`04-content-rendering.md`; the panel turns `markdown` into them) plus `results`, `suggestions` and `preview` below.

| Shape | When | Size | Content |
| --- | --- | --- | --- |
| Pill | rest; folded with work in flight (her requests working, the threads she follows running or waiting) | as VoiceIsland's "Done, work in flight" | her light, the count, the worst state; stays until all is done |
| Face | a turn with nothing to show | VoiceIsland's | unchanged (A17.12) |
| Card | an answer with something to show, or more than one tab | 560 → 720 → 880 by content (a table of 5+ columns asks for 880); height fits, up to 70 % of the screen, then scrolls | tabs, the turn, the card, its actions |
| Console | a click, a tap of the talk key, "let me type", or pinned | as Card, plus the input line | the same, with keyboard focus |
| Overview | "what are you doing?", "show me everything" | as Card | every stream as one line, needs-you first |

**A turn** (newest at the bottom): what you said after your cold white tick (`islandYou`); her **lede** (body + 5, medium),
her words as heard while she speaks, whole after (D57 (1)): when the turn speaks, `reveal` says how much of the lede her voice
has reached (UTF-16 units, to the end of the word being said; words her voice won't say come once nothing is left to say)
and the lede never shows past it; without `reveal` (typed, voice off) it types in as she writes. It types in a word at a time
at her pace (A29: at least 18 characters a second, fast enough that what her voice has already said is in within about a
quarter of a second; a typed answer at 70 a second), the first word of a burst at once, the newest word fading in over
`voiceStepMs` or the time until the next word, whichever is shorter, so no fade is cut short, as its own plain-text item
placed where the wrap will put it; nothing is drawn as rich text per frame (A23: per-character colours crashed the live
shell). `reveal` follows only her voiced audio (silence and pauses move nothing on), the latency she is heard with as PipeWire
reports it (her player's buffer, 100 ms, and what follows it: the earbuds ≈ 172 ms), her pace learned from finished lines,
and each character by how long it takes to say (a digit as its number's words, an abbreviation's letters as their names,
punctuation none); every sentence of her spoken part is said, so the words shown are the words heard. With it comes
`reveal_plan`, `[unix ms, UTF-16 units]` points over the next 3 s from the audio already queued for her player (each the
moment a queued frame is heard, fixed once queued): between posts the console follows them on its own 33 ms clock. Shown text
is never taken back; how far each turn has shown is kept by the view, and a tab opened later shows its text at once. The
console keeps its rows and cards between posts and replaces only what changed (a post several times a second while she
speaks must not build them again). Reduce Motion: no typing, the shown part at once; one **step** line (live, then "Checked Jira · 1.2 s"); the **card**; a
**preview** framed in her light with Send and Don't send; up to three **suggestions**, each something to say.

**The deck** (A28, the canvas "Katniss console: deck and minimized", a private Claude Design canvas,
signed off 2026-12-01; replaces A24's conversation shown as a column): each request and its answer is one card that fills
the console; the console is as tall as that card (up to 70 % of the screen, past which the card scrolls inside). A tab's
earlier turns (the last eight, `past`) wait behind it: at most two slivers above (3 px, `islandTrack`, narrowing away) for
earlier cards, two below for newer ones, and in the strip a dot each (the front one 12 px long in `islandGlow`) and "N of
M" in mono. One wheel notch or one touchpad swipe flips one card (60 px of wheel; the gesture is spent until the wheel rests
220 ms, so a swipe never skips); a card taller than the console scrolls first and flips only from its edge. Keys in the
typing line (View pool): PgUp / PgDn an earlier / a newer card, Home / End with nothing typed the first / the newest. The
flip: the card in front sinks 22 px, shrinks to 95 % and dims (`Motion.fast`, in), then the next rises from 12 px at 96 %
to rest (`Motion.fast`, out); forward the reverse; Reduce Motion: the card at once. A new card (a new request) or another
tab brings the deck back to the newest. Each turn carries a `key` that stays while it moves into its topic, so its card
keeps its place. Every card is read whole: no dimming, its lede at body + 5, its tables open. Moving through the deck is
moving inside a view (docs/VOICE.md §4): the view's own state, no op.

**A request on its way** (A28.1, 1A/1B): with the console open, the talk key held makes a fresh card in front at once
(`{key, state: "listening", fresh: true}`: a dot and "Listening" in her light, seven bars at your voice's level), "Hearing
you…" once the key is up, then her running turn itself (your words, her live step, her words as they come) while it still
waits in her session for its topic; the same card (its key) once it is the tab's. News she weighs at a pause shows no fresh
card. (2026-12-01: a second spoken request showed nothing until her answer had named its tab.)

**Moving it** (A24, 1B): a grip at the top centre (36 × 4, `islandDim`, a move cursor) drags it anywhere; dropped near
the bar's centre (or with the dock button) it docks under the bar again. While moved, its surface covers the screen (input
only where it is drawn) and the console moves inside it, step for step with the pointer (a surface moved by its margins
lagged a configure round trip and wobbled); folded to her pill it goes back under the bar, and opens again where it was
moved to. An **eye** button beside Aa makes it see-through
at once (as stepping aside, below). The strip under her thread is always there, so the buttons never sit on the
conversation.

**Attachments** (A24, D59): a paperclip in the typing line opens the file chooser; Ctrl V attaches an image or copied
files from the clipboard (text still pastes); each attachment is a chip above the field (an image or paperclip icon, the
name, ×); they go with the next message and the field starts empty again.

**Minimized** (A28.3, 3A-3C; `assistant.console_mini`, `console_open {mini}`, the `minimize-2` button left of the eye, lit
`islandGlowSoft` while on; by voice "stay minimized"): the console never opens by itself; everything she does is her pill
(VoiceIsland's `mini` shape): the pointer resting on it 150 ms opens the console (`console_state {peek: true}`, the
panel's report), the pointer gone from it for 600 ms folds it (`peek: false`), unless the typing line holds the keyboard; a
tap of the talk key still opens it to type; docked to the side, it stays the docked console. Her questions are asked aloud
and shown in the pill; pointing at it shows the whole preview.

**Where it sits** (A24): under the bar, or **docked to the side**: a panel on the right edge, full height, 440 wide,
that reserves its width (Hyprland lays the windows out beside it; layer Top, keyboard on demand), always the Console
shape with its typing line at the bottom, never folding by itself; the Island under the bar keeps her face. A toggle
beside the close button (`panel-right` / `panel-top`) sends `dock:side` / `dock:bar` (`console_open {dock}`; by voice
"dock the console to the side"). Under the bar it **steps aside** only from its see-through (eye) button, which fades it to
15 % and lets clicks through to the window under it (resting the pointer on it no longer does: the human, 2026-12-01); it comes back when the pointer leaves its area
(Hyprland's cursor position, read every 150 ms while aside), on the talk key, or when it takes the keyboard.

**A coding thread** (`{type: "thread", thread, title, state, minutes, steps[], branch, prs, summary}`, A24): a card on
`islandTrack`: the title, "N min · state" in mono (`islandGlowText` when it needs you, `islandWarning` when it failed),
her light moving along a 3 px track while it runs, its newest steps (a check for done ones, a dot for the current one),
its last words when done, the branch and PR in mono, and Open in T3 / Stop it (`t3open:<id>`, `t3stop:<id>`). At most
three in a tab.

**A routine** (A26, D62; the canvas "Katniss routines", a private Claude Design canvas, 1A–1D):
`{type: "routine", routine, name, state, version, rows[[label, value]], rules[], waiting[], problems[], buttons[{label, say}]}`,
drawn by the host from the turn's last `routine` call that returned a card (she never retypes it), after her words and
before her suggestions. A card on `islandTrack`: her loop icon (`refresh-cw`, `islandGlow`) and the name, "state ·
version" in mono (`islandSuccess` when live); label/value rows (Watches or When, On its own, Asks first, Never, Runs,
Tells you, Ends or Ended when it has an end time, Costs), labels `islandDim` 96 wide; "Rules" and the rules numbered in mono; what waits for the person after
a warning dot; a failed check's problems in `islandWarning`, and then (or while something waits) a 1 px `islandWarning`
border. What waits is drawn whole (2B, 2C), each in a 1 px `islandWarning` frame: a question ("Asks ·" its words, what it
found in `islandDim`, "It would: …", its choices and "And next time too" as buttons), a draft ("Draft ·" its title, its
text on `islandTrack`, Send it and Drop it). **All routines** (`{type: "routines", rows[{name, state, today, waiting}],
requests, buttons}`, from `routine list`, 2D): a line each (a dot: `islandWarning` when something waits, `islandSuccess`
live, `islandDim` otherwise; the name; "N waiting · today's counts"), the requests used today in mono, "Open Routines".
The buttons are requests to her in words (`suggest:<say>`): a draft offers "Try it on yesterday" (a source) and
"Start it", a live one "Show its log", a paused one "Resume it". Static: nothing on it animates.

**What it did** (A24): under each turn, a line for each thing she changed or sent (`receipts[{kind: local|sent|
dropped|failed, title, detail, undo}]`): a check (`islandSuccess`), an x for dropped, a warning frame for failed; the
words sent or the outcome in the second line; **Undo** (`undo:<stream>`) while a local change can still be undone.
Remote sends say what they made; they are not undone from here.

**The typing line** (A24): wraps to five lines (↵ sends, Shift ↵ a new line); ↑ on an empty line brings back your last
message; @ offers the tabs and the items on the card in front (Tab or ↵ takes the first, a click any); a **Text | Voice**
switch on the right says whether typed requests are answered aloud too (`typedvoice:0|1`, kept; Text by default, D58 (5));
a hint row under it ("↵ send · Shift ↵ new line · ↑ last message · @ mention · / commands · Ctrl V attach · Esc fold").
**/** (A26): a line that is one word starting with "/" offers her subcommands (`subcommands[{name, what}]` in the
console block, from the daemon: `/routine`, `/routines`) in the same list as @; Tab or ↵ takes the first, and what is
sent is words she reads like any typed request.

**Size, contrast, keys** (A24): an **Aa** button beside the dock toggle opens A− / A+ (the console's text in 10 % steps,
90–140 %), high contrast (secondary text in `islandInk`, solid borders on controls and receipts, earlier turns not
dimmed), and every key. By voice: "bigger text", "high contrast" (`console_size {text | contrast}`). Every control has an
accessible name; Reduce Motion stops the typing and fades.

**Results** (`{type: "results", title, columns[], rows[{cells[], entity?, said}], total, matched, where?, sort?, selected?,
live?}`): drawn from the turn's tool results by the daemon, never retyped. A rounded inset on `islandTrack`; the key in mono;
the text column widest; a header with the count, "filtered", "by due"; "Showing 50 of 212 · say “show all”". A row ↵ or click
is `card_select`; a live change glows the changed cell (`islandGlowText`).

**Motion** (`03-motion.md`): a card rises 6 px and her light sweeps across it once (`voiceStepMs`, `voiceChoiceMs`); rows
arrive in one short stagger (≤ 8); a tab's bead widens when shown; a background tab with something unseen breathes and says
"1 new" (`loopThinking`), never coming forward by itself; the thread's comet (`loopEdgeSweep`). Reduce Motion: fades and
stills. Only the comet, a tab's mote and a breathing bead loop, as render-thread animators: 0 % at rest.

**Every gesture is an op** (D40), sent as an island action the daemon maps: `tab:N` → `console_show`, `row:N` →
`card_select`, `say:<text>` / `suggest:<text>` → a typed turn in text mode, `send` / `cancel` → `assistant_answer`,
`focus:1` → `console_state`, `close` (Esc) → `console_close`, `newtab` → `console_new_tab`, `closetab:N` →
`console_close_tab {stream}`.

**Text mode** (A23, D58): a tap of the talk key, the Copilot key (under 300 ms, nothing said) opens the Console shape with the typing line
focused ("Type to Katniss, or hold the Copilot key to talk"); another tap while it is open to type closes it (nothing
else opens it again; a hold always talks). What is typed runs without a yes, in the tab in front. The tabs
are the person's: the strip shows whenever the shape is Console, with a **+** after the tabs (a new, empty tab, in front) and
a **×** on the tab in front and on a hovered tab (`islandTrackHover` on hover, `islandDim` icon; each tab keeps room for
it, so a tab never widens under the pointer); a tab the person opened or typed in stays until closed. With the last tab
closed nothing of it stays on screen: the console stays open to type, empty, and the next request opens a tab of its own. Opened
with tabs but none in front (after a restart), the tab used last comes to the front. Keys in the typing line (View-pool, `02-keyboard.md`): Ctrl Shift N a new tab, Ctrl Delete
(nothing typed) closes the tab in front, Ctrl Tab / Ctrl Shift Tab the next / previous tab.

**Focus:** only when asked (the shape is Console): opened to type, its window takes the keyboard with a brief
`Exclusive` prime (75 ms) and then holds it `OnDemand`, and the typing line takes focus (Omarchy's `KeyboardPanel`
pattern; a layer switched to `OnDemand` alone gets no keyboard until clicked, so keys went to the window under it,
2026-11-30); never on an announcement or a live update. Esc works from anywhere in the console. Esc closes the text settings (Aa) when they are open, else folds and gives it back; folded and opened
again, the settings are closed.

**Not yet built (2026-11-30):** Ctrl 1–9 / Ctrl 0 / ↑↓ in the card (`02-keyboard.md` lists them; voice and clicks work), an
entity's detail opened inside its card, history above the current turn.
