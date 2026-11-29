# Motion

Motion in Katniss is short, physical and always explains a change of place. Nothing loops except progress (loading bar, spinner, skeleton shimmer, the recording dot, the stream caret) and her face while she listens, works or speaks (A17.12: the light is how she shows she is alive; it stops when she does). Tokens: `duration-instant` 60, `duration-fast` 120, `duration-base` 160, `duration-slow` 240 ms; `ease-out` cubic-bezier(0.16, 1, 0.3, 1) for arriving, `ease-in` cubic-bezier(0.4, 0, 1, 1) for leaving, `ease-standard` cubic-bezier(0.2, 0, 0, 1) for in-place changes. In QML use `Easing.Bezier` with `bezierCurve: [x1, y1, x2, y2, 1, 1]`.

## Every animated moment

| Moment | What moves | Duration / easing | Notes |
| --- | --- | --- | --- |
| Window open | opacity 0→1, scale 0.98→1, y −8→0, origin top-centre | base / ease-out | The query is focused before the first frame; typing during the animation is never lost |
| Window close | opacity 1→0, scale 1→0.99 | 90 ms / ease-in | Unmap after |
| Selection move | the `selected` shape slides from the old row to the new row (y and height) | instant / ease-out | One shared highlight item, not per-row fades. Holding ↓ with key repeat: no animation (jump) when the previous move is < 60 ms ago |
| Hover | `surface-2` fill in | instant | Out is immediate |
| Detail swap | old content opacity → 0 over 60 ms, new content opacity 0→1 and y 4→0 | fast / ease-out | Debounced: the detail changes only after the selection rests 50 ms, so arrowing fast does not flash. Never blank between: the old content stays until the new is ready or 150 ms pass (then skeleton) |
| View push | new body: opacity 0→1, x 12→0; old body: opacity →0, x 0→−12; search bar crumb crossfades | base / ease-out | Pop is the mirror (from the left) |
| Scope change | list crossfade 60 ms; tab fill slides to the new tab | fast / ease-standard | Selection resets to the first row |
| Action panel | opacity 0→1, scale 0.96→1, y 6→0, origin bottom-right | fast / ease-out | Close: 90 ms ease-in, no scale |
| Dropdown / date picker | opacity 0→1, y −4→0, origin the trigger | fast / ease-out | |
| Confirm sheet | scrim opacity 0→0.6; sheet opacity 0→1, scale 0.96→1 | slow / ease-out | Close: fast / ease-in |
| Toast in | status slot content: old out (60 ms), toast y 6→0 + opacity | base / ease-out | A progress toast turns into success or failure in place: the spinner crossfades into the check or cross (fast) |
| Toast out | opacity → 0 | fast / ease-in | After 2 s (success), 6 s (with Undo or failure), never while the panel has focus on the toast |
| Loading bar | 30 % segment sweeps left → right | 1100 ms loop / ease-standard | Appears after 150 ms of loading; fades out over fast |
| Skeleton | shimmer sweep | 1200 ms loop / linear | Appears after 150 ms; static under Reduce Motion |
| Streamed answer | new text appears with the stream; the block caret blinks 1 s steps | — | No per-word fade. Auto-scroll follows the end unless the reader scrolled up; a "Jump to latest ↓" chip appears then |
| Thinking label | text shimmer over the status words ("Searching your history…") | 1600 ms loop / linear | Static text under Reduce Motion |
| Toggle | knob x, track color | fast / ease-standard | |
| Segmented control | selected fill slides between segments | fast / ease-standard | |
| Calculator card | result crossfade when the value changes | fast | Width animates with ease-standard |
| Row added (undo, quick add) | height 0→36 and opacity | fast / ease-out | Row removed: opacity → 0 (fast), then the rows below slide up (fast) |
| Island | spring (existing: spring 4, damping 0.32; bubble 5 / 0.25) | — | Unchanged; already good |
| Recording dot | opacity 1 ↔ 0.35 | 1400 ms loop / ease-in-out | Static under Reduce Motion |
| Her face: summon (VoiceIsland) | pill spring to 300 × 40; two motes x from the ends to the centre, opacity up then down | spring; `voiceSummonMs` 620 / ease-out | First light ≤ 180 ms after the key |
| Her face: ribbon | three sine threads drift (`ribbonYouSpeed`, `ribbonHerSpeed`); height = level through an envelope | `levelAttackMs` 40 / `levelReleaseMs` 160 | A loop only while she listens or speaks; a still line under Reduce Motion |
| Her face: working | a comet runs the pill's edge; the iris turns | `loopEdgeSweep` 3200, `loopIris` 2400 | A still accent edge under Reduce Motion |
| Her face: a step or tool chip | opacity 0→1 | `voiceStepMs` 260 / ease-out | |
| Her face: words | each word's opacity 0.22→1 as it is heard | `voiceWordMs` 140 at `voiceCharsPerSec` 14 | All lit at once under Reduce Motion |
| Her face: choices | a soft glow passes once over each | `voiceChoiceMs` 1100, +`voiceChoiceStaggerMs` 140 each | Never repeated |
| Her face: done | ring drains 360°→0, tick fades and scales in | `voiceDrainMs` 700, tick after `voiceTickDelayMs` 380 | Folds 1.2 s after her voice ends |
| Her face: can't | x −7, +6, −3, 0 | `voiceShakeMs` 380 | Once; never under Reduce Motion |
| Her filament (panel) | the search bar's hairline carries the ribbon, the comet or a still accent line | as her face | Only on views with `presence: "voice"` |

## Rules

- Never animate layout that the reader is reading: the detail text does not move once shown; streaming appends only.
- Never animate on every keystroke in the query: list results replace in place without fades; only the detail crossfades.
- No bounces inside the panel. Springs belong to the Island only.
- Reduce Motion: every duration 0, crossfades keep 60 ms, loops stop (the loading bar becomes a static 30 % segment pulsing nothing; the skeleton is a flat fill).
- Performance budget: every animation runs on the scene graph (opacity, scale, x, y only; no animated layout of the list delegates). The window must open within one frame of the keypress at 60 Hz.
