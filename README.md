# Katniss

Katniss is the agent layer of an [Omarchy](https://omarchy.org) desktop, and a voice assistant that speaks for it. It is
three things that share one memory and one design system:

- **Memory** (`katnissd`, `katniss`): a local daemon that logs your technical work (git commits, pushes, pull requests,
  Claude Code / Codex / opencode / Cursor sessions) and your meetings (recorded from a button, transcribed on the machine),
  and builds a searchable memory, an Obsidian vault, a daily Daybook and todos from them with Claude. Optional
  connectors read Slack, Jira, Gmail and LinkedIn. It also serves that memory to any coding agent over MCP.
- **Panel** (`katniss-paneld`, `katniss-panel`, `ui/`): the desktop's launcher, file search (on-device multimodal
  search, a Linux port of [DigUp](https://github.com/ARahim3/DigUp)), clipboard history, calculator, timers, process
  monitor and the "Island" under the bar, drawn by Quickshell/QML as an Omarchy shell plugin.
- **Voice** (`native/`): speech in (whisper.cpp, Parakeet) and out (several local TTS engines). Everything you can do
  with the panel or the CLI can also be done by voice.

**Your data stays on your machine.** Nothing in this repository is personal data, and the program keeps all of it
locally (`~/.local/share/katniss`, `~/.local/share/katniss-panel`, `~/.config/katniss`). Secrets are redacted before
any model call, vault write or index write; window titles never leave the machine; transcription is local. The
language model is reached through your own logged-in Claude Code CLI (`claude -p`), never through an API key. See
`docs/PLAN.md` §0.3 and §1.6 for the rules.

> **Status.** Katniss was built and measured on one machine: Intel Core Ultra 7 258V, Arc 140V (Vulkan via Mesa ANV),
> 32 GB RAM, Omarchy on Arch with Hyprland 0.56 (Lua config) and omarchy-shell (Quickshell 0.3.x, Qt 6.11). It targets
> Omarchy only. Other hardware should work wherever Vulkan does, but is untested; performance budgets in the docs were
> measured on the machine above. Expect rough edges and read `katniss doctor`.

## What you need

| | |
|---|---|
| System | Omarchy (Arch Linux), Hyprland 0.56 with the Lua config, omarchy-shell (Quickshell 0.3.x), PipeWire |
| Build | A Rust toolchain (`rustup`; the repo pins `stable` in `rust-toolchain.toml`), `cmake`, `ninja`, `vulkan-headers`, `git` |
| Runtime packages | `quickshell`, `hyprland`, `libvips`, `poppler`, `tesseract` + `tesseract-data-eng`, `ffmpeg`, `qt6-base`, `qt6-declarative`, `wl-clipboard`, `wtype` |
| GPU | A Vulkan-capable GPU for the embedding worker (CPU also builds, slower) |
| Disk | About 1 GB for the search model; more for speech models |
| For the memory daemon | `git`, [`gh`](https://cli.github.com) signed in (the GitHub collector), and the [Claude Code](https://claude.com/claude-code) CLI signed in with your own account |
| Optional | whisper.cpp + a speech model (meetings, voice in), sherpa-onnx (who spoke), a TTS engine (voice out), Tailscale (phone), Node.js and Python 3 (UI checks) |

## Get it running

These steps follow the scripts, units and `--help` of this repository. Run `katniss doctor` after each stage: it names
what is missing and how to fix it.

### 1. Get the code and build

```bash
git clone --recurse-submodules https://github.com/thakurious/katniss.git
cd katniss
scripts/build-llama.sh          # the GPU embedding worker (llama.cpp, pinned tag, Vulkan)
cargo build --release
```

`--recurse-submodules` matters: `upstream/` (DigUp) is needed by the worker build.

### 2. The panel (launcher, search, clipboard, Island)

```bash
target/release/katniss-panel setup --from-tree "$PWD"
omarchy restart shell
```

`setup` installs `katniss-panel`, `katniss-paneld` and `katniss-worker` into `~/.local/bin`, the omarchy-shell plugin, the
`Super+D` bind and the `katniss-paneld.socket` user unit. Every config file it touches is backed up first as
`<file>.bak.*-<timestamp>`. `--no-enable` writes the files without enabling anything. Press **Super+D**, pick the folders
to search, and the search model downloads once (`scripts/download-models.sh` fetches it ahead of time).

```bash
target/release/katniss-panel doctor      # what is wrong, and how to fix it
target/release/katniss-panel uninstall   # remove the plugin, bind and units (--purge also deletes the index)
```

### 3. The memory daemon

```bash
install -Dm755 target/release/katnissd target/release/katniss -t ~/.local/bin
mkdir -p ~/.config/systemd/user
cp packaging/katnissd.service packaging/katnissd.socket ~/.config/systemd/user/
systemctl --user daemon-reload
systemctl --user enable --now katnissd.socket
katniss status
katniss doctor
```

The daemon is socket-activated and starts on first use. Configuration lives in `~/.config/katniss/config.toml` and
`settings.toml` (`katniss config --help` and `katniss settings` show the keys). A bad `config.toml` makes the
daemon exit with status 78 and `katniss doctor` explains the line.

### 4. Connect it

```bash
katniss setup panel          # show the work views (todos, meetings, day, ask…) in the panel
katniss setup mcp --help     # register `katniss mcp` with Claude Code, Codex, Cursor or opencode
katniss setup keys           # optional: SUPER+ALT+R record, SUPER+ALT+M mark a moment
```

Each `setup` command shows what it will write and asks first; files are backed up before they change. Slack, Jira, Gmail
and LinkedIn are off until you turn them on (`katniss integrations`, `katniss gmail`, `katniss social`; see
`docs/SOURCES.md` and `docs/SOCIAL-SETUP.md`).

### 5. Optional parts

- **Meetings and voice in.** Build whisper.cpp with Vulkan, put its libraries and the model in
  `~/.local/share/katniss/whisper` and `~/.local/share/katniss/models` (`docs/DECISIONS.md` D13 lists the pinned
  versions), then run `native/hear.sh`. `native/build.sh` adds speaker segmentation.
- **Voice out.** `native/tts.sh`, `native/qwen-tts.sh`, `native/chatterbox-tts.sh`, `native/phonon-tts.sh` set up the
  engines; `katniss voice` lists and chooses voices. `docs/VOICE.md` has the rules every feature follows.
- **Phone.** `docs/PHONE.md`: the gateway service, Tailscale and pairing.
- **A root helper.** `katniss setup root` installs one root-owned program and one sudoers line so named maintenance
  actions need no password. It shows the script and stops unless you pass `--yes`.

## The command line

`katniss --help` lists everything: `status`, `doctor`, `todo`, `time`, `meeting`, `ask`, `assistant`, `search`, `day`,
`standup`, `projects`, `features`, `integrations`, `settings`, `voice`, `mcp`, and more. `katniss-panel` has the
panel's own tools (`search`, `index`, `apps`, `calc`, `clip`, `timer`, `island`). Add `--json` to the memory commands for
machine-readable output.

## Layout

| Part | Where |
|---|---|
| Memory daemon and libraries | `crates/katnissd`, `crates/katniss-{core,collect,llm,connect,index,vault,audio,hands,keep,safe}` |
| CLI and MCP server | `crates/katniss` |
| Panel daemon and tools | `crates/katniss-paneld`, `crates/katniss-panel-{core,proto,cli,link}`, `upstream/` (DigUp, read-only) |
| Phone gateway, root helper | `crates/katniss-gateway`, `crates/katniss-root` |
| Panel UI (QML) | `ui/` (module `Katniss`, `ui/omarchy-plugin`, `ui/app`, `ui/phone`, offscreen `ui/harness`) |
| Native code | `cpp/` (embedding worker), `native/` (speech in and out) |
| Design system | `design/` |
| Docs | `docs/` (`PLAN`, `DECISIONS`, `VOICE`, `CAPABILITIES`, `MCP`, `PHONE`, …) and `docs/panel/` |
| Packaging | `packaging/` (systemd units, PKGBUILD, Hyprland snippets) |

## Develop

```bash
cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings
cargo test -p katniss-core                 # test the crate you changed; CI runs the whole workspace
node scripts/extmodel-test.mjs             # and the one JS model test that covers the QML/JS you touched
python3 -I ui/harness/check.py             # offscreen UI checks
```

- Tests never call a language model: they use a fake server and recorded responses.
- Every feature is a socket op with a capability entry, so it can be driven by voice and by script (`docs/VOICE.md`).
- Every screen follows `design/` (`scripts/ds-lint.py` fails on literal colours, sizes and durations).
- `CLAUDE.md` holds the rules for contributors and coding agents: read it before sending a change.
- A local, git-ignored `PROGRESS.md` is the maintainer's development log; some docs refer to it. It is not part of this
  repository, and neither is anything that came from a real mailbox, workspace or recording: fixtures here are synthetic
  or redacted.

## Uninstall

`katniss-panel uninstall --purge` removes the panel, its units and its data. For the daemon:
`systemctl --user disable --now katnissd.socket katnissd.service`, delete `~/.local/bin/katniss*` and, if you want the
memory gone, `~/.local/share/katniss` and `~/.config/katniss`.

## License

MIT, see `LICENSE`. Third-party components and their licenses are in `NOTICE.md`.
