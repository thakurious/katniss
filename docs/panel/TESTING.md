# Testing & the quality bar

DigUp's own comments are a changelog of measured regression thresholds. The Linux port holds to the
same bar: **no search-math change ships without before/after evals**, and **no runtime change ships
without the vector-parity test**.

> **How much to run.** The gates below stay exactly as strict, but they run when the diff touches what they guard (search
> math, the embedding runtime, chunking, the tokenizer, prompts, fingerprints), and in CI and phase acceptance. A change
> elsewhere runs only the tests of the crates it touched, once, re-running just the failures; a test failing in a file the
> diff didn't touch is noted, not chased; a timeout under machine load is not a failure of the change (CLAUDE.md, "Testing:
> small, scoped, once"). The suites listed here are the full set for a phase, not a checklist for every commit.

## 1. Vector parity (the keystone gate) — Phase 0, permanent

`Tests/LlamaRuntimeTests/ReferenceVectorTests.swift` stores reference vectors and requires **cosine
≥ 0.999** for each input on every llama.cpp update. Copy the reference inputs *verbatim*
(`Reference/photo.jpg`, `screen.png`, `speech.wav`, `vectors.json`) and the same 5 text cases
(`query`, `query-bn`, `query-ar`, `document`, `document-long`).

- Run: `katniss-worker` driven by a Rust test / shell script; assert cosine ≥ 0.999.
- Any failure = either keep the old llama.cpp or bump `vectorVersion` **and re-embed every index**
  (a user-visible decision, never silent).
- This must pass on this machine's **Vulkan** build **and the CPU build** (the CPU build is the
  automatic fallback in ROBUSTNESS F6, so it must be vector-compatible); add SYCL to the same harness.
- The same check ships inside the daemon as the **parity self-test** (ROBUSTNESS F14).

## 2. Unit tests ported from `Tests/DigUpKitTests` + `Tests/LlamaRuntimeTests`

| Upstream | Port covers |
|---|---|
| `SearchTextTests.swift` | NFKC/normalization, `inflects`, `hasWords`, `matches`/`snippet`, `Landmark`, page-text problems. |
| `RulesTests.swift` | classify (TS vs MPEG-TS sniff), secrets, datasets, machine-named, screenshots. |
| `FolderSelectionTests.swift` | chosen/skipped/kept semantics, marks, inside math. |
| `IndexStoreTests.swift` | schema, segments/FTS, moves, prune, counts, fingerprints. |
| `LongFilesTests.swift` | PDF/document stepping, resume, caps, digits→keyword-only, float16 across blocks. |
| `CodeTests.swift` | stretches, notebook cells, `CodeLookup` definition strength, first-line. |
| `ImageSizingTests.swift` | target-size math + Pillow-exact bicubic. |
| `ReferenceVectorTests.swift` | see §1. |

Add Linux-specific tests: HEIC/RAW via vips, ffmpeg windowing/silence gate, average-hash dedupe,
`notify` debounce, XDG path resolution, resume/verify of the model download.

## 3. Evals — Phase 4 gate, permanent

Three JSON suites copied verbatim; run via `katniss-panel eval`. An eval entry is `{q, expect:[paths],
tag?, kind?}`; `path@a-b` requires the hit's `loc` in `[a,b]` inclusive (matching
`upstream/Sources/digup/main.swift` `evaluate`); a code stretch overlaps `[a,b]`.
Metrics: **R@1, R@5, R@10, MRR**, plus the weaker-fold stats.

Published targets to match or beat on this machine, from DigUp's own comments:

| Signal | DigUp figure |
|---|---|
| Synthetic eval, fusion vs RRF | **R@1 0.88** vs 0.73 |
| Real (testbed `real/`) eval | R@1 0.86 vs 0.82 |
| Combined meaning scaling (3 evals, 105 q) | **94/105** with the right answer first (was 91) |
| Real-code eval (27 q): wordWeight 2.0 | 18 → **20** found first |
| Synthetic code eval (41 q) | **41/41** |
| Code title = repo-relative path | **24/27** top-5, MRR **0.79** (name-only 22/27, 0.69) |
| Code query prompt | 24 vs 22 top-5, MRR 0.79 vs 0.75 |
| `strongCount` 0.5 fold | 26.2 → **5.7 results/query**, never folds an expected answer |
| `setsScale` exclusion of later-pass vectors | **24 → 22 of 26** first (i.e. keeping it is better) |
| Glyph-order page: picture + garbled vector vs picture alone | **R@1 0.75** vs 0.73, MRR 0.84 vs 0.81 |

Also verify the *deliberate* losses that are correct: code stretches **1800** beats 1200/3600;
screenshot budget **280** (560 is 2× slower, no better); OCR text gets no vector; screenshot exact
lookups still work via keyword.

## 4. UI parity checklist: Phase 6 gate (measurements in UI-DESIGN §5, visual QA in §9)

- Panel: opens warm < 150 ms; two-phase search; grouped + folded results; per-result reason
  (meaning vs words); preview box; place badge (`p. 3`, `0:06`, `♪ 0:25`, `L12–40`); keyboard map
  (Esc/↑↓/↩/Ctrl↩/Space-after-navigation/Ctrl+Y/Ctrl+C/Ctrl+O/Tab, IME-safe with fcitx5);
  Spotlight placement on the focused monitor; focus-loss hide; live Omarchy theme switch.
- Smoothness: every UI-DESIGN §5 budget is measured and recorded (`katniss-panel debug ui-trace`).
- Main window: filters with live counts; grid + code list; preview pane (image/PDF band/code
  focus/passage/waveform/frame); home examples.
- Settings/onboarding: every tab and step; folder checkboxes with estimates; skips/types; code
  opt-in + editor picker; battery switch; model download.
- Behaviors: watcher→sync; pause/resume; backfill gating; open/reveal/Quick Look/editor-at-line;
  missing/unreadable-root states; `code:` prefix routing.
- Screen recordings/screenshots captured for regression (`katniss-panel debug snapshot`) across the theme and
  scale matrix (UI-DESIGN §9).

### 4.1 Phase 9 checks (the Island, Timer, Process Monitor, Snippets, system commands)

- `cargo test -p katniss-paneld --lib desk`: island order/TTL/subscribers, timer parser table
  (`25m`, `1h30`, `at 15:30`, `timer 5 min pizza`, rejects), timers fire onto the island with
  notification + sound and survive a new `Desk`, snippet placeholders/FTS/import/export, system
  allow-list and Omarchy script scanner (fixture scripts), sampler rates/grouping/kill policy over a
  fake `/proc`, and the real `/proc` read of the test process.
- `tests/proto/v3-desk.jsonl` (golden transcript against `--mock`).
- `python3 -I ui/harness/check.py`: the panel's 66 offscreen checks, 20 of them Phase 9 and 11 the
  Omarchy menu (D35: `install⏎` opens Install, levels in and out, search, the top without Apps,
  `dup_of` rows shown once, an action run closes the panel), and (Phase 9: system
  command state and ↵↵ confirm, typed timer and snippet keyword first, each view, End ↵↵ on the
  mock's busy process, the snippet blanks form, Create Snippet saving).
- `python3 -I ui/harness/island/check.py`: the Island's states (geometry, centering, split bubble,
  alert expand/settle, unmap, reduce motion).
- `node scripts/deskmodel-test.mjs`, `node scripts/listmerge-test.mjs`.
- Omarchy's menu (D35): `node scripts/menu-golden.mjs` writes `tests/menu/golden.json` and
  `guard.sh` from Omarchy's own `MenuModel.js` over `tests/menu/{omarchy-menu,extension}.jsonc`
  and `guards.txt`. `cargo test -p katniss-paneld --lib desk::menu` compares the Rust port (tree,
  parents, paths, visibility, ✓, slugs, and the guard script byte for byte) and
  `scripts/deskmodel-test.mjs` the panel's search order. Regenerate after an Omarchy update that
  touches the menu (copy the new `omarchy-menu.jsonc` in first); a changed golden is a port to
  redo, not a test to loosen.
- Live (recorded in PROGRESS): keyboard lock on the island below the bar, hover expand, a 10 s
  timer firing with sound, a timer across a daemon restart, a `yes` process ended from the monitor,
  sampler cost, snippet copy, a toggle flipped and back. Never signal a protected process live: the
  policy is tested on the fake source.

### 4.2 Phase 17 (design system) checks

- `node scripts/thememodel-test.mjs [--print]`: derives every colour token for each installed Omarchy theme with the same
  `ThemeModel.js` the panel runs and asserts the design system's contrast promises on the worst ground (Frosted 0.94 over a
  black and a white backdrop, and Solid 0.98); the live theme and Catppuccin Latte reproduce the published values.
- `python3 -I ui/harness/tokens/check.py`: renders the token specimen in catppuccin, tokyo-night, catppuccin-latte and
  rose-pine; every QML token must equal the model (catches a property QML leaves at its default), the faces must resolve to
  Inter and JetBrains Mono, every vendored icon must load. Pictures land in `ui/harness/out-tokens/`.
- `python3 -I scripts/lucide-paths.py --check`: `LucidePaths.js` is generated from `icons/lucide/*.svg` and up to date.
- `python3 -I scripts/ds-lint.py` (design system, `design/README.md` rule 2; also run as one check of `ui/harness/check.py`):
  no colour, font-size, font-family, animation-duration or corner-radius literals in `ui/qml/Katniss/*.qml` and
  `ui/omarchy-plugin/*.qml` outside the token sources and the Island; exceptions carry `// ds-allow: <reason>`.
- `python3 -I ui/harness/keymap/check.py` (Phase 17.Q round 2; design system → Keyboard, "Verification"): real key events
  (QtTest) drive 15 panel views (Search, Home, Clipboard, Snippets, Timers, Process Monitor, Settings, Omarchy menu,
  Themes, Lock keyboard, Extensions, an extension list-detail view, a detail view, a form, a grid) and Quick Look through
  all 28 global keys (plus Ctrl+K again and Esc out of a reading / form zone), and checks each against its documented
  meaning, computed from the state before the key (the next row, the next scope tab, the Esc order…) or a documented
  "nothing"; also: no view offers an action on a key outside the global keys and the View keys pool, pool keys, the
  reading zone's Shift+arrow selection, ↑↓ from a detail view's query walking a transcript's hits, contract §7's
  no-scope state and empty text, tags never clipped. Lock keyboard never gets ↵ / Ctrl ↵ / Shift ↵ (that would lock the
  real keyboard). The table of every cell lands in `ui/harness/out/keymap/keymap.txt`.
- `node scripts/keys-test.mjs`: `Keys.js`, the key map as data (names, meanings, the pool, what an action may bind).

### 4.3 Code indexing churn (2026-11-26)

- `cargo test -p katniss-panel-core --lib crawler` / `ignored_folder`: a folder the enclosing repo ignores (a vendored nested
  repo with its own `.git` folder, git-ignored build folders at any depth) is not walked and leaves the index on the next
  sync; a nested repo the project keeps, top-level repos under the code folder and a repo above it (dotfiles) are as
  before.
- `cargo test -p katniss-panel-core --test long_files a_stopped_run`: a stopped run takes back the attempt of the file it
  prepared ahead (three helpers in a row leave every file done, no attempts).
- `cargo test -p katniss-paneld --test daemon a_helper_that_ends`: one helper at a time across a restart; a sync right after
  reaches the replacement. `code_progress_is_cumulative`: `status.code` never goes back when files join the pass, not
  before 2 s, not for one saved file. `cargo test -p katniss-paneld --lib watcher`: the code quiet is asked at each change.
- `cargo test -p katniss-panel-cli --test pipeline`: a mid-pass `sync code` adds to the pass (`pass_done` +1 per file); the
  WAL is truncated when a busy helper goes idle.
- `python3 -I ui/harness/check.py`: three badge checks (cumulative code %, main first, nothing for a sync, a finished
  pass or idle).
- Bench (not a gate, ~16 min, no GPU): `python3 -I scripts/index-churn/bench.py --bin-dir target/release` replays an
  agent session, a build and isolated saves against katniss-paneld + helper + `scripts/index-churn/fake_worker.py`, and
  prints helper spawns, model loads, resident seconds, inputs embedded, badge behaviour and the code index at the end.
  Results in `BENCHMARKS.md`.

## 5. CI

GitHub Actions on an `archlinux` container:
1. build (no GPU) → unit tests.
2. build llama.cpp Vulkan (or use a cached artifact) + run the **vector-parity** test on a runner
   with a GPU; otherwise run it locally and upload results.
3. run evals on the testbed; fail the build if recall drops below the table (§3).

## 6. Protocol conformance

Golden transcripts in `tests/proto/` are replayed against `katniss-paneld --mock` and the real daemon. They
include out-of-order `gen` handling, `superseded` responses, the slow-reader queue cap, the
non-UTF-8 path encoding, and the version-mismatch `hello`. Protocol v3 adds `v3-hello.jsonl`
(v2 and v3 both answered with the client's version) and `v3-desk.jsonl` (every desk area, error
codes `bad_request`, `not_found`, `not_allowed`).

## 7. Fault injection (Phase 7 gate): one automated test per ROBUSTNESS row

| Test | Method |
|---|---|
| Crash mid-index ×50 | `kill -9` the helper at random offsets; assert no lost or duplicated segments and that finished files aren't re-embedded |
| Poison file | An extractor stub that segfaults on one file → skipped as `failed` after 2 attempts |
| Hang | A stub tool that sleeps forever → killed at its timeout |
| Worker device loss | `kill -9` the worker mid-batch, and a fake `VK_ERROR_DEVICE_LOST` exit code ×3 → CPU fallback |
| Daemon down | Restart katniss-paneld during a search; the UI reconnects and shows the right state |
| inotify overflow | Set `max_queued_events` low in a user namespace (or inject the event) → rescan |
| Watch budget | Set `max_user_watches` low → the polling fallback shows in `doctor` |
| Suspend | Send a fake logind `PrepareForSleep` true/false → sync + worker ping |
| Disk full | A small loop-mounted tmpfs as the index dir → pause, no corruption |
| Corrupt DB | Flip bytes in `index.sqlite` → quarantine + rebuild |
| Offline changes | Stop the daemon, mutate the testbed (add/move/delete/edit), start it → the index equals a fresh reindex |
| Unmount | Remove a bind-mounted root → `missing`, rows kept, results hidden; remount → back |
| Upgrade drift | Swap in a worker build with perturbed output → self-test fails, never mixed into the index |

## 8. Definition of done

Linux port is "done" when: vector parity ≥ 0.999 on Vulkan; all ported unit tests green; all three
evals meet §3; the UI checklist passes; `makepkg` installs and a fresh-install onboarding completes;
`BENCHMARKS.md` and UI-DESIGN §5 targets are met on this machine; the fault-injection suite (§7) is
green; and the 72 h soak (EXECUTION-PLAN Phase 7) is clean.
