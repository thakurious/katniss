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
| Pill | rest; folded with work in flight | as VoiceIsland | her light, the count, the worst state |
| Face | a turn with nothing to show | VoiceIsland's | unchanged (A17.12) |
| Card | an answer with something to show, or more than one tab | 560 → 720 → 880 by content (a table of 5+ columns asks for 880); height fits, up to 70 % of the screen, then scrolls | tabs, the turn, the card, its actions |
| Console | a click, a tap of the talk key, "let me type", or pinned | as Card, plus the input line | the same, with keyboard focus |
| Overview | "what are you doing?", "show me everything" | as Card | every stream as one line, needs-you first |

**A turn** (newest at the bottom): what you said after your cold white tick (`islandYou`); her **lede** (body + 5, medium),
her words as heard while she speaks, whole after (D57 (1)): when the turn speaks, `reveal` says how much of the lede her voice
has reached (UTF-16 units, to the end of the word being said; words her voice won't say come once nothing is left to say)
and the lede never shows past it; without `reveal` (typed, voice off) it types in as she writes. New characters type in (a
character a frame at least, quicker when behind) and fade in over the last few (`islandInk` from 15 % to full); how far each
turn has shown is kept by the view, so a redraw never plays it again, and a tab opened later shows its text at once. Reduce
Motion: no typing, the shown part at once; one **step** line (live, then "Checked Jira · 1.2 s"); the **card**; a
**preview** framed in her light with Send and Don't send; up to three **suggestions**, each something to say.

**Results** (`{type: "results", title, columns[], rows[{cells[], entity?, said}], total, matched, where?, sort?, selected?,
live?}`): drawn from the turn's tool results by the daemon, never retyped. A rounded inset on `islandTrack`; the key in mono;
the text column widest; a header with the count, "filtered", "by due"; "Showing 50 of 212 · say “show all”". A row ↵ or click
is `card_select`; a live change glows the changed cell (`islandGlowText`).

**Motion** (`03-motion.md`): a card rises 6 px and her light sweeps across it once (`voiceStepMs`, `voiceChoiceMs`); rows
arrive in one short stagger (≤ 8); a tab's bead widens when shown; a background tab with something unseen breathes and says
"1 new" (`loopThinking`), never coming forward by itself; the thread's comet (`loopEdgeSweep`). Reduce Motion: fades and
stills. Only the comet, a tab's mote and a breathing bead loop, as render-thread animators: 0 % at rest.

**Every gesture is an op** (D40), sent as an island action the daemon maps: `tab:N` → `console_show`, `row:N` →
`card_select`, `say:<text>` / `suggest:<text>` → a typed turn, `send` / `cancel` → `assistant_answer`, `focus:1` →
`console_state`, `close` (Esc) → `console_close`.

**Focus:** only when asked (`WlrKeyboardFocus.OnDemand` while the shape is Console); never on an announcement, a new tab or a
live update. Esc folds and gives it back.

**Not yet built (2026-11-29):** Ctrl 1–9 / Ctrl 0 / Ctrl Tab / ↑↓ in the card (`02-keyboard.md` lists them; voice and clicks
work), the talk key's tap to type, an entity's detail opened inside its card, history above the current turn.
