# Katniss

The agent layer of this Omarchy laptop, and its voice assistant. Katniss logs every piece of technical work (commits,
pushes, PRs, Claude Code / Codex / opencode / Cursor / T3 Code sessions) and every meeting (recorded from a bar button,
transcribed locally), builds a searchable memory, an Obsidian map, a daily Daybook and todos with Claude, and is the
desktop's launcher, search, clipboard, timers and Island (Super+D). She answers by voice, as the system itself.

One project (D47): the memory (`katnissd`, `katniss`), the panel (`katniss-paneld`, `ui/`, formerly Trowel, a Linux port
of [DigUp](https://github.com/ARahim3/DigUp) in `upstream/`), and the voice (`native/`).

Start with [`CLAUDE.md`](CLAUDE.md), then [`PROGRESS.md`](PROGRESS.md), then [`docs/PLAN.md`](docs/PLAN.md). Decisions:
[`docs/DECISIONS.md`](docs/DECISIONS.md); the panel's plans and protocol: [`docs/panel/`](docs/panel/README.md).
