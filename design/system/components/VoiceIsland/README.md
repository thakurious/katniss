# VoiceIsland

Her face (PLAN A17.12): the Island while the person talks to Katniss. One activity, `katniss.voice`, that changes shape;
never a stack of toasts. The concept is **the filament**: one thread of light lives in the pill. The person's voice is
drawn in cold white (`islandYou`), hers in the theme's accent lifted into a glow (`islandGlow`). Listening, the thread is
a ribbon that follows the mic; working, it leaves the centre and runs the edge like a comet; speaking, it pulses with her
voice as it is heard while her words light up; asking, it splits into the choices; done, it drains into a tick and the
pill folds by itself. The design canvas (Claude Design, "Katniss — Living Island & Assistant") has the playable
prototype; the code is `ui/qml/Katniss/VoiceIsland.qml`, two shaders (`shaders/ribbon.frag`, `shaders/edge.frag`).

**Provide (the activity's `voice` block, `island-voice`):** `state` (summoned/listening/heard/working/speaking/asking/
confirm/done/error), `text`, `heard`, `fixes[{heard, meant}]`, `steps[]` (≤ 6), `tools[{name, icon, done}]` (≤ 3 shown),
`choices[]` (≤ 3), `buttons[]` (stop, send, show, cancel, undo: each an op), `tone`, `quiet`, `folded`, `conversation`,
`proposal`, `work[{kind: request|thread, title, state: working|running|needs you, minutes?}]` (≤ 3) and `working` (the
count). Levels arrive on the `voice_level` topic: `{source: mic|speech, level 0…1, t}` at ≤ 30 a second, her speech
stamped with when it is heard.

| State | Size (logical px) | Light | Content |
| --- | --- | --- | --- |
| Summoned | 300 × 40 | two motes enter from the ends and meet (620 ms) | "Katniss" |
| Listening | 540 × 58 | ribbon, `islandYou`, height = mic level | "Listening…" |
| Heard | 540 × ≥ 82 | the ribbon settles (calm, dim) | what she understood + the cleanup's change in mono (`Jazair → Jazer`) |
| Working | 560 × ≥ 72 | the edge comet (3.2 s loop), the iris turns | her spoken step + ≤ 3 tool chips (a tick when done, a bar of light while running) |
| Speaking | 560 × fit, ≤ 3 lines | ribbon, `islandGlow`, height = her voice's level as heard | her words, each lit as it is heard (≈ 14 chars/s) |
| Asking | 580 × ≥ 96 | calm; each choice glows once (staggered 140 ms) | question · 1–3 choices · "↵ · 1–3 · or say it" |
| Confirm | 600 × fit | still accent edge | what will be sent, whole · Send (glow fill) · Show · Cancel |
| Done | 200–380 × 34 | the ring drains into a tick | outcome · Undo (30 s) |
| Done, work in flight | 200–380 × 34 | a quarter of her light turning (`islandGlow`; `islandWarning` when one needs you; still under Reduce Motion) | one: its name · minutes ("needs you" when it waits); several: "2 running · 1 needs you", or the count and the first name; stays (no time to live) until all is done |
| Can't | 520 × fit | still warning edge, one shake (380 ms, 7 px) | the reason and what to do |

- **Radius** min(height / 2, 22). The layer surface stays one fixed size and the mask follows the pill (as before).
- **Her voice off** (`voice.silent`, A25, D60: she answers on screen only, the talk key still listens): the answer
  shows whole at once (no pacing to a voice) and the face stays open as long as it takes to read (≈ 15 chars/s, 4–30 s)
  before it folds; the key's tones still play.
- **Quiet** (Do Not Disturb, a recorded call): text only, no light, no sound. **Reduce Motion**: the ribbon is a still
  line whose brightness steps with the level; the comet is a still edge; no shake, no motes.
- **Rest costs nothing**: the shaders draw only while visible; the `FrameAnimation` runs only while something moves.
- A click on the pill opens the Assistant view; another activity without buttons rides in the bubble beside her, one with buttons (a timer, the meeting review) in its own row under her, and while something `needs_you` she shrinks to her one line (see `Island`).
- Older panels (no `island-voice`) show the activity's title, subtitle and buttons, as before.

**Minimized** (A28.3; `voice.mini`): every state is one line, 34 px high, as wide as its words (120-460 px), centred under
the bar: listening, five bars at your voice's level and "Listening"; heard, your words (`islandYou`); working, a dot of her
light and her step; speaking, her sentence as heard, its newest words in view; confirm or asking, a dot in `islandWarning`, the
question and "say yes or no"; done, a tick and what came of it; her threads at work on the right ("2
threads", `islandWarning` when one needs you). At rest (folded, nothing in flight) a 64 × 22 sliver of her light, 2 px,
which stays (no time to live): the console opens from it on hover (Console, Minimized), except while something waits for the
person (a Review row under the pill): then hover opens nothing, a click on her face does, and the pointer on a row neither opens
the console nor lets a peek fold from under the button (todo 730).
