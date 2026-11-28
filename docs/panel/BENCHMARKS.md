# Performance on this machine

**Hardware (verified):** Intel Core Ultra 7 258V (Lunar Lake, 8 cores, ≤4.8 GHz, no AVX-512; AVX2 +
AVX-VNNI), **Intel Arc 140V** iGPU (Xe2, UMA — shares the 30 GB LPDDR5X), `xe` driver, Mesa
**26.2.2**, Vulkan **1.4.354**, `intel-compute-runtime` + `level-zero-loader` present, no dGPU.
Linux 7.2.5-omarchy, Wayland/Hyprland 0.56.2, Quickshell running. ffmpeg (hevc/av1/vp9/opus),
poppler 26.08, libvips 8.18.6, tesseract (eng+osd). inotify watch limit 524288.

**Model:** EmbeddingGemma 2, 740 M params total (270 M text / 170 M vision / 300 M audio), 768-d,
8 K context, Q8_0 GGUF (text 310 MB + mmproj 555 MB).

## Why it will be fast here

Embedding is **encode-only** (no autoregressive decode), so it exercises llama.cpp's *prompt-
processing* path, which is exactly where Intel iGPUs are strongest. Reference points measured on the
same class of chip (Arc iGPU, Core Ultra 7 258V, via llama.cpp on Linux):

| Model / test | Backend | pp512 (tok/s) | tg128 (tok/s) |
|---|---|---|---|
| llama 7B Q4_0 | Vulkan/SYCL | ~535 | ~24.6 |
| (Lunar Lake 140V, SYCL, large models) | SYCL | ~2× M1 Pro prefill | M2-class decode |

A 740 M encoder is ~10× smaller than a 7 B model, and we only pay the prefill path, so image/text
encoding should run in the **thousands of tokens/s** and multiple images/second. Decode speed is
irrelevant to us.

## Targets (acceptance for Phase 7)

| Metric | Target | Notes |
|---|---|---|
| Query encode (270 M text, warm) | ≤ 60 ms end-to-end | panel shows keyword instantly; meaning fills in after the 120 ms pause |
| Query encode (cold worker start) | ≤ 1.5 s | masked by `prewarm` when the panel opens |
| Search latency @ 10k vectors | ≤ 15 ms | blocked fp16 matmul, 768-d |
| Search latency @ 100k vectors | ≤ 120 ms | ~150 MB fp16 resident |
| First pass, `synthetic/` testbed | ≤ ~3 min | mirrors Mac's ~160 s on M4 Pro; extraction-bound. Measured at `index_speed = "full"` (D28); gentle/balanced trade time for desktop headroom |
| Steady-state new file (screenshot) | ≤ 1.5 s | searchable ~1–2 s after it lands |
| Daemon idle RSS | ≤ 120 MB | vectors released after encoder idle-exit (600 s) |
| Worker RSS (text-only / full) | ~0.3 GB / ~1 GB | lives only in the worker, freed on exit |
| Index size | ~1.6 KB/vector + text | fp16, matches DigUp |
| Keyword search (FTS5), 100k segments | ≤ 10 ms p95 | the per-keystroke path; see UI-DESIGN §5 for the end-to-end budget |
| Hotkey → panel first frame (warm) | ≤ 50 ms | pre-mounted shell plugin |
| Keystroke → keyword results painted | ≤ 40 ms p95 | |
| Detail swap, 64 KiB note (Phase 17.Q) | ≤ 50 ms to the frame that draws it | `ui/harness/perf/run.sh gpu` (283 blocks, 20 swaps, GPU headless): measured 2026-11-26 **median 25–32 ms, p95 36–44 ms**; the rest of the note fills in over ~0.4 s (24 blocks a batch, every 32 ms). Before batching: median 61–69 ms, p95 81–95 ms (over). Software renderer is not representative (~2× slower) |
| UI frame time (open, type, scroll) | p99 ≤ 16.6 ms at 60 Hz, 0 dropped frames/60 s | `QSG_RENDER_TIMING=1` |
| Thumbnail (cached) | ≤ 5 ms daemon, ≤ 100 ms on screen | |
| Startup reconcile (warm cache) | ≤ 1 s per 100k files | ROBUSTNESS F1 |
| Desktop impact while indexing | no frame drops in the panel or Hyprland animations | helper in the `katniss-panel-index.slice` (Nice 10, idle IO) |
| Index speed (D28), 80 screenshots + 2 videos | gentle: GPU net ≤ ~15 % avg, no saturated stretch > 3 s, index CPU ≤ 1.1 cores | measured 2026-10-26: full 295 s / GPU net ~36 % avg / 21 s longest at ≥ 90 % / 1.3 cores; balanced 346 s / ~26 % / 6 s / 0.9; gentle 471 s / ~14 % / 3 s / 0.8 (max 1.1). Vectors byte-identical across speeds |
| `calc`, daemon side (Phase 8 L2c) | p95 < 1 ms, hard stop at 20 ms | measured 2026-10-15 release: p50 43–64 µs, p95 237–408 µs over `tests/calc/table.tsv`; one-shot `5 ft to cm` 238–565 µs after a 0.44–0.64 ms warm-up |
| `apps_query`, 200 entries (Phase 8 L2) | p95 < 2 ms | measured 2026-10-15 release, 94 installed apps: 310–330 µs per query; entry scan 4–8 ms; icon index 100–180 ms (background) |
| `clip_query`, 1000 entries (Phase 8 L3) | p95 < 5 ms | measured 2026-10-15 release (`katniss-panel clip bench`, 300 queries: empty, words, literal `://`, kind filters): p50 0.38 ms, p95 0.66 ms |
| Clipboard image ingest (Phase 8 L3) | < 150 ms for an 8 MB screenshot, thumbnail excluded | measured 2026-10-15 release: 8 MB synthetic PNG 8.3 ms; 18.5 MB real PNG 18.2 ms (read, SHA-256, blob write + fsync, insert, retention) |
| Copy → visible in `clip_query` (Phase 8 L3, live) | ≤ 300 ms | measured 2026-10-15 `scripts/clip-live.sh` (real compositor): text, PNG, file, HTML each 61–149 ms over 4 runs, including a `katniss-panel clip list` poll every ~30 ms |
| Island morph (Phase 9, D29) | 0 dropped frames at 60 Hz | P0 spike (standalone `quickshell -p`, same spring): 335 frames over 12 s, max interval 21 ms, 0 over 25 ms. **Not yet measured inside omarchy-shell** (needs `QSG_RENDER_TIMING=1` on the live shell). Offscreen harness: every state's geometry checked (`ui/harness/island/check.py`, 10/10) |
| Island idle cost | no QML timer when nothing shows; ≤ 1 wake/s while counting | by construction: `IslandView` ticks only while an activity has `ends_at`; `counting` checked false when hidden (harness) |
| Process sampler (Phase 9 P5) | ≤ 15 ms CPU per 1 s tick at ~400 processes; zero cost when the view is closed | measured 2026-10-26 release, live daemon, 386 processes (all users), 60 steady ticks, thread CPU time: **median 8.6 ms, p95 16.1 ms, max 17.2** (warm-up: first pass 45 ms opening every file, second 10–19 ms). The p95 is **over** budget: slow ticks cluster when the machine is busy (indexing, a process at 95 % CPU) and the sampler thread runs on an efficiency core (3.7 GHz max). Before the optimizations: median 18.6, p95 37.9. Unsubscribed: no thread (`desk-procs` gone, checked). **Accepted 2026-11-18 (human, option a):** the 1 s tick stays; the p95 over 15 ms is accepted because the intent (no burden: ~1 % of one E-core, only while the view is open) holds |
| `system_run` | command started ≤ 100 ms after ↵ | `system_commands` (16 states probed in parallel, 302 scripts, 24 themes) 66 ms; Keep Awake toggled and back, each waiting for the script and re-reading the state: 22 ms for both (2026-10-26 live) |
| Timer accuracy (D32) | fires within 500 ms of its end; survives daemon restart and suspend | 10 s timer: fired < 50 ms after its end (live); a 2 min timer kept its `ends_at` across `systemctl --user restart katniss-paneld` and came back to the island. Suspend: by design (≤ 2 s ticker polls on the wall clock), **not yet tested across a real suspend** |
| Code changes → helper starts (2026-11-26) | no model load per isolated save | churn bench (above): 6 → 2 helper starts and model loads, model resident 560 → 156 s over 870 s; badge 36 appearances (30 under 2 s) → 2 (none) |
| `snippet_query`, 1,000 snippets | p95 < 5 ms | 2026-10-26 release mock, 320 queries (empty, keyword, words, no match) round trip over the socket: p50 1.69 ms, p95 2.57 ms, max 3.96 ms |

## Code indexing churn (2026-11-26, branch `index-efficiency`)

Live evidence: 275 helper starts and as many model loads (3-5 s on the GPU, ~1 GB) in 24 h, the code
badge near 0 %, 2,909 files of a vendored llama.cpp checkout in the code index, 45 plain source files
"failed: Couldn't be read safely", a 64 MB code WAL.

`python3 -I scripts/index-churn/bench.py --bin-dir <release dir>`: katniss-paneld + helper on a temp code root
(two repos, 80 files, plus a 300-file nested repo the parent's `.gitignore` excludes) with a fake worker
(`scripts/index-churn/fake_worker.py`: same protocol, a 4 s "load"), real timings (linger 60 s, quiet
2 s), `index_speed = "full"`. 870 s scenario: an agent edit every 5 s for 150 s with 40 files rewritten
at 60 s (a branch switch); 30 s of build output in `target/` and a git-ignored `build-x/`; 6 single
edits 90 s apart; 240 s quiet. Release builds, four runs in parallel, 2026-11-26:

| | before (`main` fc0a497) | fixes only¹ | + 60 s settle² | final (+ 5 min catch-up) |
|---|---|---|---|---|
| helper spawns (most at once) | 6 (1) | 6 (1) | 3 (1) | **2** (1) |
| model loads | 6 | 6 | 3 | **2** |
| model resident | 560 s | 560 s | 276 s | **156 s** |
| inputs embedded | 76 | 76 | 50 | **50** |
| badge shown / of which < 2 s | 36 / 30 | 6 / 0 | 3 / 0 | **2 / 0** |
| last change → no helper, no worker | 66 s | 66 s | 62 s | 156 s |
| code index at the end | 380 done (300 vendored) | 80 done | 80 done | 80 done |

¹ ignored folders, attempt fix, one helper at a time, cumulative passes and the 2 s badge rule, with
`KATNISS_PANEL_CODE_SETTLE=0 KATNISS_PANEL_CODE_CATCH_UP=0` (the old 2 s quiet). ² `KATNISS_PANEL_CODE_CATCH_UP=0`.
The price of the final policy is freshness while code keeps changing: the last isolated save was
embedded ~95 s after it (156 s to idle minus the 60 s linger) instead of ~5 s (bounded by 10 min from the first unsynced change, upstream's
`codeLongestWait`); while a helper runs, saves still go in after `code_quiet_seconds`. Not measured
here: GPU time per load on the real worker (the live log shows 2.7-5.6 s per load).

Live index, computed from a read-only copy of `code.sqlite` with the new crawler (2026-11-26 15:23):
14,820 rows → 11,911; the 2,909 removed are all under `~/Projects/katniss-panel/cpp/llama/src/` (541 done,
5,587 segments; 2,368 pending), leaving 1 file pending. Code crawl of both roots: 337-369 ms warm
(was ~0.4 s), 19 folders pruned as ignored by git.

## What will be *slower* than an Apple Silicon Mac

- iGPU shares memory bandwidth with the CPU (UMA) and Metal is very mature; expect per-item
  embedding ~1.5–3× slower than an M-series for vision/audio-heavy work. For this workload that
  still clears the interactive bar.
- No Neural Engine — OCR is Tesseract (CPU), not Vision. Tesseract is comparable in cost to Vision
  per the overlap design; it runs on the utility thread and overlaps embedding.

## Backends to compare (Phase 7 deliverable)

Build the worker twice and benchmark with the `katniss-panel eval --bench` harness:
1. **Vulkan (default)** — Mesa ANV coopmat; current best on Arc.
2. **SYCL** (`-DGGML_SYCL=ON -DGGML_SYCL_F16=ON`) — measure; **known stall bug on the 258V** (first
   request works, later ones hang) — if reproduced, note it and keep Vulkan.
3. **CPU**: the packaged build is `-DGGML_NATIVE=OFF` (the automatic fallback, so it must pass parity);
   `-DGGML_NATIVE=ON` is a local baseline only.

## Methodology

- Fixed testbed + fixed queries; `katniss-panel search --json` already emits `z`, `keyword_rank`, timing.
- Time: query encode (worker handshake excluded vs included), pure search, per-file index time by
  kind, first-pass total, RSS via `/proc/<pid>/status` at idle and during a pass.
- Vector parity and eval recall measured **before** any perf claim (`TESTING.md`).
- Record the Mesa/kernel/llama.cpp versions with every run — they move fast (Mesa 26.1 alone doubled
  Battlemage Vulkan decode).

## Memory budget

30 GB total, ~17 GB typically available. Worst case: worker full model ~1 GB + index vectors
(100k → 150 MB) + extractor scratch (one window/frame at a time) + daemon. Comfortable.
