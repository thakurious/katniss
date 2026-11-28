# Decisions

Each decision: the choice, why, and the alternatives rejected. Ordered by how much rework a wrong
call would cost.

## D1. Engine language — **Rust**

**Why.** The engine is I/O- and math-bound, not UI-bound. Rust gives `rusqlite` (bundled SQLite with
FTS5) to reproduce the schema/tokenizer exactly, `memmap2` for the mmap'd fp16 vector store,
`half` + `matrixmultiply` (or `cblas`, already installed) for the blocked matmul, `notify` for
inotify, `walkdir`, `serde_json`, `reqwest`, and a `std::thread` pipeline that mirrors the
`prepare`/`commit` overlap without a GC pause on the search path. It produces small self-contained binaries and a
simple PKGBUILD.

**Rejected.**
- *Swift on Linux* — `DigUpKit` depends on AppKit/ImageIO/PDFKit/Vision/AVFoundation/Accelerate/
  UniformTypeIdentifiers/CoreGraphics/CoreServices/IOKit/CryptoKit; none exist on Linux, and SwiftUI
  doesn't exist. You'd rewrite every reader anyway, and Swift-on-Linux tooling/packaging is worse.
- *Python* — fastest to write (the reference worker is Python) but ~10–50× slower per-vector on the
  hot path, a heavy resident daemon, and painful packaging (offsets the whole "fast on this system"
  goal). Fine for *prototyping* extractors/evals, not the product.
- *Go* — cgo for llama.cpp and weaker numeric ecosystem; no real advantage over Rust here.
- *C++ throughout* — matches llama.cpp but slows engine development (SQLite, JSON, CLI, watcher) and
  invites memory bugs in long-running code.

## D2. Embedder — **a small C++ helper binary, same llama.cpp + mtmd**

**Why.** The production `LlamaEmbedder.swift` uses recent/niche llama.cpp APIs
(`llama_batch_ext_*`, `llama_process`, `llama_embd`, `LLAMA_PROCESS_TYPE_ENCODE`) and a custom
`llama.cpp-no-logits.patch`, plus `mtmd` image+audio paths. Reproducing that framing through a
third-party Rust binding risks silent vector drift — the one thing that must never happen. A ~500
LOC C++ program compiled against the *same pinned* llama.cpp, speaking the *exact* upstream JSON-lines
protocol, is the lowest-risk path and keeps the engine runtime-agnostic (it's just another `Embedder`
backend, exactly like the mlx-vlm reference).

**Rejected.**
- *Rust `llama-cpp-2`/`llama-cpp-sys` bindings* — may not expose the batch/process/mtmd-audio APIs;
  even if patched locally, the value is only "one language", not correctness.
- *`llama-server` HTTP* — can't express the custom per-input framing / mixed encoder batches.
- *Reimplement mean-pool/L2 in Rust over raw ggml* — needless risk.

## D3. Backend — **Vulkan** (not SYCL), on this Arc 140V

**Why.** llama.cpp's Vulkan path on Intel via Mesa ANV is the current best; it got a large boost at
Mesa 26.1 (coopmat) and this machine already runs Mesa 26.2.2 / Vulkan 1.4.354. There is a known
SYCL stall-after-first-request bug specifically on the 258V, and SYCL's batched decode lags Vulkan.
**SYCL is kept as a benchmark variant** but not the default.
A **CPU build** (`GGML_NATIVE=OFF`) ships alongside as the automatic fallback after repeated GPU
device loss (ROBUSTNESS F6). That is only allowed because it passes the same parity gate.

## D4. UI toolkit: **all QML. An Omarchy shell plugin for the panel and bar, plus a separate Quickshell instance for the app windows**

> **Revised** (supersedes the earlier "Quickshell panel + GTK4/libadwaita app" split). Details in
> `UI-DESIGN.md` §1.

**Why.**
- **One visual language.** libadwaita deliberately ignores GTK themes and draws GNOME's look. Next to
  a Quickshell panel that follows the Omarchy theme, the main window and Settings would look like a
  different product, and they wouldn't recolor when the user switches Omarchy themes. Upstream
  DigUp's polish comes from the panel, window and settings sharing one component vocabulary
  (`Components.swift`); QML on both sides keeps that.
- **Smoothness.** Qt Quick's threaded scene graph, GPU-only animation of `opacity`/`scale`/`y`, and
  `ListView` item reuse are what make it feel like macOS. One motion spec (`Motion.qml`) covers
  every surface.
- **Omarchy is a Quickshell plugin host** (verified: `omarchy-shell` = Quickshell 0.3.1 running
  `/usr/share/omarchy/shell` with a plugin registry for the `panel`, `bar-widget`, `overlay` and
  `service` kinds). As a plugin, the panel is pre-mounted (`keepLoaded`), so the hotkey toggles
  visibility in an already-running process. It inherits `Color`/`Style` tokens, and users manage it
  with `omarchy plugin enable/disable`.
- **Crash isolation where it matters.** omarchy-shell also hosts the bar, notifications and the
  **lock screen**. Only the thin panel and bar widget run there. The grid, video playback, Quick
  Look and long forms run in `katniss-panel-app` (`quickshell -p /usr/share/katniss-panel/app`, `FloatingWindow`),
  so a bug there can't touch the session.

**Shared code.** `ui/qml/Katniss/` (protocol client, theme bridge, motion tokens, components) is
installed to `/usr/share/katniss-panel/qml` and imported by both hosts.

**Rejected.**
- *Quickshell panel + GTK4/libadwaita app* (the previous choice): it is less work for forms, but
  you get two looks, no live Omarchy theming, two component libraries and two motion systems. The
  Settings and onboarding forms are about 10 screens; QML forms are fine at that size.
- *Everything inside omarchy-shell*: one process, but a heavy grid, video decoding and a QML bug
  would then share a process with the lock screen.
- *Standalone `qs -c katniss-panel` for the panel*: it cold-starts or duplicates a resident Quickshell and
  ignores Omarchy's plugin lifecycle and theme singletons. It is kept only as the non-Omarchy
  fallback.
- *Electron/Tauri/web*: heavy, a poor fit for a launcher, and mismatched with the theme.
- *Qt Widgets / C++ Qt Quick app with Rust via cxx-qt*: viable, but it adds a build system and FFI
  layer for no visual gain over a Quickshell `FloatingWindow`. Reconsider only if Quickshell's window
  APIs block something (for example, file pickers. Use `xdg-desktop-portal` FileChooser via
  `Quickshell.Io.Process` running `zenity`/portal, or a small helper).

**Open risk to spike in Phase 6.0:** a native folder picker from QML on Wayland. Prefer the
`org.freedesktop.portal.FileChooser` portal through a `katniss-panel portal-pick-folder` CLI helper that
prints the path. Budget one day.

## D5. Process model — **resident `katniss-paneld` + short-lived helper + lazy worker**

**Why.** DigUp's insight is that heavy memory (Vision OCR models, the model itself) must leave when
idle. On Linux there's no single "app process", and multiple UI surfaces (panel, window, bar widget)
attach/detach, so we add a **resident daemon** that owns the index/watcher and *spawns* the heavy
work exactly as the Mac app does. The daemon stays small (SQLite + a lazily-loaded/released vector
matrix). This keeps the memory discipline and lets the UI restart without reindexing.

**Rejected.**
- *UI-process-owns-everything (exact Mac mirror)* — each UI restart would re-scan and re-warm;
  awkward with several UI processes (shell plugin, `katniss-panel-app`, CLI).
- *One always-on process holding the model* — violates the memory goal on a 30 GB laptop.

## D6. Vector store — **SQLite fp16 blobs + in-memory brute force** (no ANN index)

**Why.** DigUp deliberately uses brute force ("At this scale ~20k vectors, ~30 MB… a few
milliseconds; no vector database needed") *and* the brute force is load-bearing: the per-query
z-score normalization needs the full score distribution, and `setsScale` needs to see all vectors.
An approximate index would break both. fp16 halves memory; the blocked matmul is fast. We port it
as-is.

**Rejected.** *sqlite-vec/LanceDB/usearch/HNSW* — approximate, extra dependency, and unusable for
the exact per-modality z-scoring. Reconsider only if a user has millions of vectors (then a
two-stage: ANN shortlist → exact rescore, preserving the distribution from a sample).

## D7. IPC — **Unix-domain socket, newline-delimited JSON**

**Why.** The UI needs streaming status while indexing, per-keystroke embed-ahead with low latency,
and `search`. A `$XDG_RUNTIME_DIR/katniss-panel/katniss-paneld.sock` JSON-lines protocol (full spec: `PROTOCOL.md`) is trivial to implement in
Rust and QML (Quickshell `Socket`), with no introspection boilerplate and minimal
latency. It mirrors the existing worker protocol style the team already validated.

**Rejected.** *D-Bus* — better discoverability and a natural fit for a shell widget, but heavier
introspection/serialization for the hot per-keystroke path. **Option:** expose a *thin* D-Bus facade
for third parties later. It isn't needed: the bar widget is part of our own shell plugin and uses
the socket.

## D8. Storage/config paths — **XDG**

`~/.local/share/katniss-panel/{models,index}` (or `$XDG_DATA_HOME`), `~/.config/katniss-panel/config.toml`,
`$XDG_RUNTIME_DIR/katniss-panel/katniss-paneld.sock`, thumbnails and previews in `~/.cache/katniss-panel`, logs in journald plus
the index dir. `$KATNISS_PANEL_MODELS` and `$KATNISS_PANEL_WORKER_DIR` kept
for parity/testing.

## D9. Hotkey: **Hyprland Lua bind → omarchy-shell IPC**, default `SUPER + D`

Upstream's `⇧⌘Space` maps to `SUPER+SHIFT+SPACE`, which **Omarchy already uses** ("Toggle top
bar"). `SUPER+SPACE`, `SUPER+ALT+SPACE` and `SUPER+CTRL+SPACE` are taken too. Default to
`SUPER + D`, bound in a Katniss-owned `~/.config/hypr/katniss-panel.lua`
(`o.bind("SUPER + D", "Katniss search", "omarchy-shell katniss-panel toggle")`) that is included from
`bindings.lua`. The in-app recorder rewrites that file after a conflict check against
`omarchy menu keybindings --print`. The `GlobalShortcuts` portal is the non-Omarchy fallback.
Avoid `ydotool`/evdev key grabs. See `UI-DESIGN.md` §8.

## D10. Quick Look / Open / Reveal

- **Quick Look**: our own `katniss-panel-app` Quick Look window, which opens at the *matched place* (PDF page
  band, code focus line, video/audio at the moment) and matches the theme. **Sushi** is only a
  fallback for kinds we can't render.
- **Reveal**: `org.freedesktop.FileManager1.ShowItems` (Nautilus present), else open the parent dir.
- **Open**: `xdg-open`/`gio open`. For a page hit, open the PDF at that page with the user's default PDF
  app when it supports it (`evince -i <n>`, `zathura -P <n>`, `okular -p <n>`, `xdg-open` otherwise);
  media at moment via `mpv --start=<t>`; code via the chosen editor (D11).

## D11. Code editor integration

Detect on PATH and support: `cursor` (and `cursor --goto file:line:col`), VS Code/Codium
(`code -g`), Zed (`zed file:line`), Sublime (`subl file:line`), JetBrains (`idea/clion/pycharm…
--line`), `nvim` (via `--server`/`nvr` or a `nvim --listen` convention), `hx`, `kate --line`.
Present here: `cursor`, `nvim`, `hx`. If none chosen, `xdg-open`.

## D12. Packaging & updates — **PKGBUILD (AUR), systemd user units, no self-updater**

`katniss-panel`, `katniss-paneld`, `katniss-worker` installed to `/usr/bin`; a `katniss-paneld.service` (`--user`, wanted by
`graphical-session.target`), `katniss-paneld.socket`, a `.desktop` entry for `katniss-panel-app`, AppStream metainfo, an icon, the shared QML
module in `/usr/share/katniss-panel/qml`, the app in `/usr/share/katniss-panel/app`, and the **Omarchy shell plugin**
in `/usr/share/katniss-panel/omarchy-plugin`. First run (or `katniss-panel setup`) symlinks the plugin into
`~/.config/omarchy/plugins/io.github.thakurious.katniss` and runs `omarchy plugin enable io.github.thakurious.katniss`.
Also see `ROBUSTNESS.md` §2 for the units and §4 for uninstall. Model downloaded on first run to `~/.local/share/katniss-panel/models`. Updates via
`pacman`/`paru`. Login item = enabling the user unit.

## D13. Model & licensing

Keep EmbeddingGemma 2 GGUF (Apache-2.0) with the **same pinned revision and SHA-256**, the same
`llama.cpp` (MIT) pin + patch, and reproduce `Acknowledgements`. No telemetry; the only network use
is the one-time model download (and optional update check, which we drop).

## D14. Testing bar

Port `swift test` equivalents and the three evals. The **vector-parity test is the gate for any
llama.cpp/Mesa change** (cosine ≥ 0.999 vs shipped reference vectors). Evals (`synthetic`, `code`,
`multilingual`) must meet/exceed DigUp's published numbers on this machine before UI polish.

## D15. Upstream tracking

This port follows **ARahim3/DigUp @ `6faa29e4c315a3a591de1b41bd78751bdf39588d`** (2026-10-11, MIT),
read from `/tmp/opencode/DigUp`. Keep a pinned clone at `upstream/` (a git submodule or a
`scripts/fetch-upstream.sh` with the SHA) so implementers can always read the Swift being ported;
`/tmp` doesn't survive a reboot. Upstream is moving, so each week:
`git -C upstream log --stat <pin>..origin/main -- Sources/DigUpKit Sources/LlamaRuntime evals`.
Any change to search math, prompts, schema or `vectorVersion` is ported **with its eval delta**
before the pin is bumped. UI-only upstream changes are triaged and logged in
`UPSTREAM-SYNC.md`. Keep upstream's MIT notice and `Acknowledgements` in the package.

## D16. Linux-only data stays out of upstream's schema

Anything Linux needs that upstream doesn't have (raw byte paths, poison-file attempt counts, polling
roots) goes in **`linux_*` tables** or `meta` keys, never as new columns on `files`/`segments`. That
keeps the schema-parity test (open an upstream DB, and have upstream open ours) meaningful and keeps
upstream migrations portable verbatim.

## D17. Name: **Katniss**

A katniss-panel is the small hand tool archaeologists use to dig things up carefully, which is what this
does to your files, and it nods to upstream DigUp without reusing its name. Identifiers: binaries
`katniss-panel` (CLI), `katniss-paneld` (daemon), `katniss-worker` (C++ embedder), `katniss-panel-app` (QML windows);
Omarchy plugin id `io.github.thakurious.katniss`; XDG dirs `~/.local/share/katniss-panel`,
`~/.config/katniss-panel`, `~/.cache/katniss-panel`, `$XDG_RUNTIME_DIR/katniss-panel/`. Upstream file and type names
(`DigUpKit`, `Sources/digup`, …) keep their spelling when cited.

---

> **D18–D24** were approved by the human on 2026-10-13 ("accept all recommendations"). The
> full rationale, rejected alternatives and phases are in `LAUNCHER-PLAN.md`. The entries below are
> the binding summary.

## D18. Scope: **launcher + calculator + clipboard + file search, one panel, Super+D**

Katniss becomes a Raycast-style command bar for Omarchy. Super+D stays the only default bind.
Katniss does **not** offer to take Super+Space (the Omarchy menu). `katniss-panel setup` *offers* the
Super+Ctrl+V takeover as an opt-in that defaults to **no** (D23). File search behavior, fidelity
invariants and eval gates are unchanged, and the new sources never enter `Searcher`.

## D19. Apps: **indexed by `katniss-paneld`, launched the Omarchy way**

A hand-written Desktop Entry parser (no new crate), `notify` watches, hidden entries exactly as
Omarchy's `launcher.hides` + `services/hidden-entries.sh`, and ranking ported from Omarchy's
`services/AppSearch.js` `fuzzyScore` (parity-gated), with frecency only as a tiebreak. Launch is
`uwsm-app -- gtk-launch <id>.desktop`. *Rejected:* the `shell.appLibrary` facade (it needs
`kind: "menu"`, does JS work in the shell process, and isn't available to `katniss-panel-app` or the CLI).

**Amended (human, 2026-10-22): Raycast-style learning.** "Frecency only as a tiebreak" is replaced
by Raycast's model, ported from oma-cast (`typecraft-dev/oma-cast` `90efedd`,
`plugin/core/Frecency.js` and `Ranker.js`): one frecency anchor per item (10-day half-life, +100 per
open) and the last 20 queries the item was opened with (forgotten 17 days after its last open).
A query the user opened an app or command with before (exact, or as a prefix) now ranks it above
better text matches, and an exact name still wins over a remembered prefix. This covers apps and
built-in commands only (human: not clipboard entries, not files; `Searcher` is untouched). With
nothing learned the order is still exactly Omarchy's, and the parity gate runs that way. The panel
also "pops to root" Raycast's way: it reopens where it was left for `ui.pop_to_root_seconds`
(default 90) after closing, then opens blank.

## D20. Clipboard: **Katniss's own capture and store**

`katniss-paneld` supervises `wl-paste --watch katniss-panel clip-capture`, with metadata in
`~/.local/share/katniss-panel/state.sqlite` (separate from `index.sqlite`, so D16 is untouched) and blobs
in `~/.local/share/katniss-panel/clipboard/` with refcounted GC. Omarchy's history is imported once and
never modified. Retention defaults: **1000 entries, 30 days, 512 MB of blobs**, and pins are never
evicted.

## D21. **The daemon may write the clipboard and send the paste keystroke**

This supersedes the PROTOCOL v1 note that "the daemon never touches the clipboard". The UI hides
the panel, then the daemon runs `wl-copy` (with the stored MIME) and, for paste, Omarchy's
`wtype -M shift -k Insert -m shift` after the measured delay. `copy_path` keeps its v1 behavior.

## D22. **Protocol v2**

PROTOCOL v1 plus the `apps_*`, `clip_*` and `calc*` ops and the `clipboard` event, as specified in
`LAUNCHER-PLAN.md` §3. `hello` capabilities gain `apps`, `clipboard` and `calc`. The tables move
into `PROTOCOL.md` in the L1 commit that implements them.

## D23. Coexistence with `omarchy.clipboard`

Both watchers may run. `katniss-panel setup` **offers** two changes and defaults both to no: disabling
`omarchy.clipboard` (`disabledPlugins[]`), and rebinding Super+Ctrl+V to
`omarchy-shell katniss-panel clipboard`. Each change is backed up as `<file>.bak.trowel-<ts>` and
reverted by `katniss-panel uninstall`.

## D24. Calculator: **`fend-core`, in-process, offline**

`fend-core` is approved as a dependency. It evaluates inside `katniss-paneld` with a 20 ms interrupt.
**No currency conversion** (D13: no network). *Rejected:* `qalc` (a system package, subprocess per
keystroke, network for currency) and a hand-written evaluator (no units or bases).

## D25. **No bar widget** (human, 2026-10-16)

The `katniss-panel` plugin is a `panel` only. The bar icon (upstream `StatusMenu`: index progress ring,
paused state, a popup with search/pause/folders/settings/quit) is removed because the human doesn't
need it. Its jobs live elsewhere: the panel's footer shows indexing progress, `Ctrl+K` pauses the
clipboard, and Settings (D26) live in the panel. `status.clip_paused_until` stays in the protocol.

## D26. **Settings live in the panel** (human, 2026-10-26)

Supersedes UI-DESIGN §1/§7's `katniss-panel-app` Settings window. The human asked for Raycast's model:
**Katniss Settings** is a panel command (also `Ctrl+,` and `omarchy-shell katniss-panel settings`). The
result list holds every setting, grouped by section and filtered by the query, with its value as the
row's accessory; the right pane edits the selected one live. Keyboard: ↵ flips a switch or runs a
single action from the list, ←/→ change a choice in place, Tab/↵ hand the keys to the pane
(↑/↓, ↵, ⌫ twice removes, Esc returns). The catalog is `ui/qml/Katniss/SettingsModel.js`; every
write goes through the existing `config_set`/`set_hotkey`/`pause`/`app_hide` ops (no protocol
change). Settings that need the desktop (start at login, editors installed, apps open now) run
small processes from the panel. *Trade-off accepted:* settings now run inside omarchy-shell, which
UI-DESIGN §1 avoided for heavy surfaces; this one is a list and small controls. `katniss-panel-app` keeps
search, Quick Look and onboarding.

## D27. **Lock Keyboard** command (human, 2026-10-26)

Raycast-style: pick a duration (presets 15 s to 10 min, or type one up to 30 min) and every
physical keyboard is ignored until it ends. `katniss-panel keyboard lock <s>` disables the devices with
`hyprctl eval 'hl.device({ name, enabled = false })'`, the runtime call Omarchy's
`omarchy-toggle-input-device` uses, so nothing is written to the Hyprland config. Safety: the unlock
is a transient systemd user timer scheduled **before** any key is disabled (no timer, no lock);
virtual keyboards, power/sleep/lid, the video bus and headset buttons stay on; a failed disable
re-enables the rest. The countdown is a pill at the top center over the bar with an Unlock button
for the mouse, drawn by the panel plugin as a layer surface (human's choice, 2026-10-26), so D25
holds and `shell.json` is untouched.

## D28. **Index speed: gentle by default** (human, 2026-10-26)

The human: "index being slower is fine, but it should not impact the system", plus a setting.
Measured first (80 screenshots + 2 videos, live limits of the time: nice 10, idle I/O,
`CPUWeight=20`): the CPU side was already polite (~1.4 cores), but **embedding kept the shared iGPU
busy 54 % on average, 100 % at p95, in stretches up to 21 s**: the compositor and every app share
that GPU. `config.index_speed` (Settings → Index & Storage → Indexing Speed):

| | GPU pacing | CPU | Cores |
|---|---|---|---|
| gentle (default) | rest 2× each embedding request | `CPUQuota=100%` | efficiency cores |
| balanced | rest 1× | `CPUQuota=200%` | efficiency cores |
| full | none | no quota | any (the pre-D28 behavior) |

Pacing is per worker request (`katniss_panel_core::embedder::Paced`): images and sound windows go 2 at a
time (the worker encodes each on its own, so vectors are **byte-identical**, checked on all 141
segments of the benchmark), texts unsplit; a rest is capped at 4 s. The quota is on the helper's
systemd scope; the affinity is set before exec (the user manager has no `cpuset`). Nice 10, idle
I/O and `CPUWeight=20` stay at every speed; the query encoder is never paced. A change restarts
only the helper. Results (same corpus, GPU net of an 18 % idle desktop): full 295 s / ~36 % GPU /
longest saturated stretch 21 s; balanced 346 s / ~26 % / 6 s; gentle 471 s / ~14 % / 3 s, CPU
≤ 1.1 cores. Throughput budgets in BENCHMARKS are measured at `full`.

## D29. **The Island** (human, 2026-10-26; was P-D29)

The human asked for the keyboard-lock pill to move off the bar ("animates below the top bar in
center position like an iphone dynamic island") and for that surface to serve other things. The
daemon owns a list of **activities** (`island_post|dismiss|list|action`, topic `island`, memory
only, ordered by priority then age, optional TTL); the panel plugin draws them on its own layer
surface (`katniss-panel-popup`, `WlrLayer.Overlay`) at bar height + 6 px on the focused monitor, with an
input mask on the pill and its bubble and no keyboard focus. States: compact, split (a bubble for
the second), expanded (hover 300 ms or a click: subtitle, bar, up to 3 buttons), alert (expands
and bounces once, back to compact after 4 s). Producers: the keyboard lock (D27, priority 100),
timers (D32), and any script (`katniss-panel island post …`; buttons come back as `island_action` events,
`katniss-panel island watch`). *Rejected:* each feature drawing its own popup (the old pill), an
omarchy-shell bar widget (D25).

## D30. **Process kill policy** (human, 2026-10-26; was P-D30)

Only the user's own processes are signalled; never pid 1 or the daemon itself. SIGTERM first (↵,
then ↵ again to confirm); Force quit (SIGKILL) from Ctrl+K. **Refused:** Hyprland, quickshell
(omarchy-shell, which also draws the lock screen), systemd (the user manager), katniss-paneld, uwsm.
**Protected** (the name must be typed): dbus-broker/-daemon, pipewire, pipewire-pulse,
wireplumber, fcitx5, xdg-desktop-portal(-hyprland), hyprsunset, Xwayland. No privilege escalation.
The check is in the daemon (`desk::procs::kill_check`), not the panel.

## D31. **System commands are an allow-list** (human, 2026-10-26; was P-D31)

16 curated ids → fixed argv (Session: Lock Screen, Sleep, Log Out, Restart, Shut Down; Toggles:
Night Light, Keep Awake, Do Not Disturb, Hide Bar, Touchpad, Suspend in Menu; Restart: Wi-Fi,
Bluetooth, Audio, Shell; Next Background). Log Out, Restart and Shut Down want ↵ twice. Toggle
states are read without side effects (flag files, `omarchy-toggle-nightlight --status`,
`omarchy-shell notifications isDnd`; every script was read before it went on the list).
"Omarchy Commands" runs only `omarchy-*` scripts found in `$OMARCHY_PATH/bin` and
`~/.local/share/omarchy/bin` that have `omarchy:summary`, not `omarchy:hidden`, and no required
`<arg>`; those that ask questions (gum, `read`, fzf, sudo) open in Omarchy's floating terminal.
Pick Theme runs `omarchy-theme-set` with a name from `omarchy-theme-list` only.
*Amended 2026-11-02 by D35:* Omarchy's own menu is a second source of commands, read from
Omarchy's files rather than curated here.

## D32. **Timers persist with wall-clock ends** (human, 2026-10-26; was P-D32)

`state.sqlite` `timers`; the daemon's ticker fires them (≤ 2 s polls while one runs, so a suspend
is caught up within 2 s of waking; one that ended while asleep fires marked late). On fire: an
island alert (+5 min, Dismiss; it stays 10 min), `omarchy-notification-send` (no buttons: it has
one click action, P0), and `pw-play alarm-clock-elapsed.oga` unless `timer_sound = false`. The
ticker never creates `state.sqlite` just to look for timers.

## D33. **Snippets are panel-driven** (human, 2026-10-26; was P-D33)

Stored in `state.sqlite` with FTS on name/keyword/body; placeholders expand in the daemon at paste
time (`{clipboard}`, `{date}`, `{time}`, `{datetime}`, `{date:<strftime>}`, `{uuid}`,
`{argument:name}` and Raycast's `{argument name="…"}`); no `{cursor}`. Paste goes through D21 and
is not recorded in clipboard history. No system-wide expansion while typing: that needs an fcitx5
addon (a new dependency), not approved.

## D34. **Protocol v3** (human, 2026-10-26; was P-D34)

24 additive ops (`PROTOCOL.md` §4 "Desk"), topics `island` (+ `island_action` events) and per-
connection `proc` events, error code `not_allowed`, capabilities `island procs system timers
snippets`. The daemon answers `hello` with the client's version (2 or 3); the panel asks for 3
and falls back to 2 against an older daemon.

## D35. **Omarchy's menu, read from Omarchy's files** (human, 2026-11-02)

The human asked for "all system level utility things that omarchy launcher has, same to same"
and picked, of three options, reading Omarchy's menu over deep-linking into it or a curated copy.
`katniss-paneld` reads `$OMARCHY_PATH/default/omarchy/omarchy-menu.jsonc` and
`~/.config/omarchy/extensions/omarchy-menu.jsonc` (the two files `Menu.qml` reads), merges them as
`MenuModel.js` does, evaluates `when:` / `checked:` with Omarchy's guard script (byte-identical,
one `bash -lc`, ≈ 0.9 s here, in the background; replies use the last answers, as Omarchy's menu
does), and runs the `fonts` / `power-profiles` providers. The `apps` provider is left out: the main
list is the app launcher. The panel gets visible rows without actions and sends `menu:<id>`; the
daemon runs that row's `action` as `uwsm-app -- bash -lc <action>` (`Util.execDetached` is
`bash -lc`; `uwsm-app` keeps package installs out of katniss-paneld's cgroup, its `MemoryHigh=400M` and
stop-kills-children). Trust is Omarchy's own: the shipped file is root-owned, the extension is the
user's. Package install/remove suggestions are Omarchy's terminal pickers (`omarchy-pkg-install`,
`omarchy-pkg-aur-install`, `omarchy-pkg-remove`) for now (human: "Omarchy's pickers first");
inline package search may come later. Search in the menu view is `MenuModel.js`'s
(`matchesQuery` / `searchScore`); in the main list at most 4 menu matches join Commands for 2+
characters, rows a curated command already covers (`dup_of`) are dropped, and only a submenu named
exactly what was typed may lead (`install⏎` opens Install; `fire⏎` still launches Firefox).

## D36. **Pop to root per entry point** (human, 2026-11-18)

Found live: `omarchy-shell katniss-panel clipboard`, close, Super+D within 90 s reopened Clipboard History,
so typing an app name searched the clipboard. The panel now remembers which entry point opened what's
on screen (`entry`: `search` for Super+D, or the view a direct summon named) and pop to root restores
a session only for the same entry point. Super+D after a direct summon opens a blank main search;
the same direct summon within the window restores its view; a view reached from the main search
(Clipboard History via the command) is still restored by Super+D, with Esc leading back to the search.

## D37. **Home on an empty query** (human, 2026-11-18)

Resolves open question 6(b). An empty field on the All tab shows **Pinned** (apps and built-in
commands the user pinned with Ctrl+K → Pin to Home or Ctrl+Shift+P; Ctrl+Shift+↑/↓ reorders),
**Running** (timers; ↵ opens the Timer view) and **Recent** (up to 8 apps from `apps_query ""`'s
frecency order plus commands run before, pinned ones left out). No files: the index has no recent-files
notion worth showing. The first row is selected, so Super+D ↵ reopens the first pin. Pins live in
`state.sqlite` (`home_pins`, schema v6) behind `home_get` / `home_pin` (PROTOCOL §4 Launcher).

## D38. **Sensitive clipboard filter** (human, 2026-11-18)

Found live: history held a Luhn-valid card number copied from Slack. `katniss_panel_core::sensitive`
(dependency-free, shared with `katniss-panel sensitive-check`) classifies each copy's text:
**card** (13–19 digits in the usual groupings, or alone; issuer prefix; Luhn) and **secret** (GitHub,
GitLab, Anthropic, OpenAI, Stripe, Slack, Google, npm, PyPI, Hugging Face, DigitalOcean token shapes,
AWS key ids, private-key blocks, JWTs, `password = <random-looking value>`) are never stored; an
**otp** (a bare 6-digit code, or 4–8 digits next to "code"/"OTP"/"verification") is stored with
`expires_at` = +120 s and removed by a 10 s ticker (pinning one keeps it). On by default
(`clipboard.protect_sensitive`, Settings → Protect Sensitive Copies). Once after upgrade, history
captured earlier is scanned; if it holds cards or secrets, the Island asks **Remove / Keep** and the
answer is remembered (`state.sqlite` `meta`). Logs name the class only, never the content.

## D39. **Extensions** (human, 2026-11-18; plan `PHASE11-PLAN.md` Phase 12)

Katniss stays standalone and AI-free; other programs add to it through the socket. **Protocol v4**: an
extension connects, says `hello` with `client:"extension"`, registers commands (rows in the main list),
sources (a prefix, or global for 3+ characters, each with a deadline) and views (list + preview with
chips); the daemon fans the main field out, drops late answers, ends a view's session when either side
closes, and removes everything when the connection does. Previews: markdown, streamed text, forms
(text, multiline, date, choice), images. `embed_texts` lends the on-device embedder (EmbeddingGemma,
Katniss's task prefixes) so an extension never loads a second model. Managed extensions
(`~/.config/katniss-panel/extensions/<id>.toml`) are started by the daemon and restarted after 1 s, 5 s, 30 s.
Switches live in `[extensions.<id>] enabled`; the Extensions command (shown once any extension is known)
lists state, toggles and restarts. Plan deviations: the extension's id is `ext` (an `id` field collides
with the envelope); the Extensions screen is its own command rather than a Settings section (Settings
entries are static); views are flat `Katniss/*View.qml` files.

## D40. **Visual direction and panel background** (agent's pick, human delegated, 2026-11-18)

No mockups were made: the direction is a refinement of the current look (calm near-solid surface, one hairline, accent only for
selection and focus, a card for the preview pane), with the Phase 13 work on legibility: captions, accent text and error text are
derived per theme to WCAG AA (`Theme.secondaryAlpha/accentText/urgentText`; `scripts/contrast-check.py`), and Settings → Panel
Background chooses Solid (0.98), Frosted (0.94, default) or Clear (0.80). Unapproved by the human until they sign off the gallery.

## Related approvals (2026-10-13)

- `wl-clipboard-rs` is **not** approved yet. Decide after spike L0.3 shows whether file paste needs
  a multi-MIME offer.
- Order of the extras: Omarchy commands → window switcher → clipboard OCR.
- `qmllint` for plugin QML stays a **local-only** check (no Omarchy tree in CI).
- No zbus. F7 stays on `gdbus monitor` + sysfs.
- No Jira logging.

## P-D43. An Island button may open an extension's view (agent, 2026-11-24, built at the human's request for Katniss's meeting review)
`IslandButton` gains an optional `opens: {ext, view_id, params?}`. Pressing the button still sends `island_action` to
subscribers, and the panel also navigates to that extension view (`ext_view_open` carries `params`). Additive: an older
panel ignores the field, no capability string. Katniss stays free of Katniss-specific code: the field is generic.

## P-D44. An IPC function opens an extension's view (agent, 2026-11-24)
`omarchy-shell katniss-panel ext <extension> <view>` navigates the panel to that extension view (same as running its command). Additive; Katniss
stays free of Katniss-specific code.

## P-D45. The Katniss design system is the UI spec (human, 2026-11-25; replaces the visual part of D40)
After an audit of every screen (about 150 offscreen captures of Katniss and Katniss's views), the human adopted the design system
a private Claude Design canvas (Claude Design; tokens, components, key map, motion, content rendering, protocol
v5, audit, plan) and decided, each as recommended:
- **D1** it is Katniss's UI spec: where it and UI-DESIGN.md disagree on looks, it wins; UI-DESIGN.md keeps behaviour.
- **D2** the panel sets its text in Inter (cv11, ss01) and data in JetBrains Mono, both installed on Omarchy; Omarchy's font is the
  fallback and its base size still scales everything.
- **D3** status tones (success, warning, danger, info) are fixed OKLCH hues, not the theme's ANSI colours; only their lightness
  steps per theme for contrast. The accent and neutrals follow the theme.
- **D4** one fixed window size (820 × 520 at base 12) for every view; no collapse on an empty query.
- **D5** extension protocol v5, additive: v4 extensions keep working.
- **D6** `pulldown-cmark` in `katniss-paneld` converts Markdown previews to blocks (new dependency, approved).
- **D7** Lucide (ISC) is the one icon set, vendored as SVGs under `ui/qml/Katniss/icons/lucide/` (approved).
- **D8** keys: Space always types (Quick Look is Ctrl+Y), New is Ctrl+Shift+N (Ctrl+N is always the next row), search kinds
  move with Tab (Ctrl+1…9 always run the selection's numbered actions).
- **D9** Ask adopts the Vercel AI SDK UI message-part vocabulary (status, text, sources, suggestions, finish, error), drawn by
  Katniss's own QML; no React, no web view.
Built in Phase 17 (EXECUTION-PLAN), one sub-phase per branch.
