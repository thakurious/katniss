# Self-care: she can mend and change herself, and you can always go back (A31, D65)

Planned and built 2026-12-01, branch `t3/thread-organize-self-heal`. The human's ask: "the assistant can self-heal and
self-modify, with a proper backup and everything, so that if anything goes wrong I can roll back. During a conversation,
if something is broken or I need something built, she should do it live in front of me." This is the design; the build
follows it (status at the end).

## 1. The rule in one sentence

She may **repair** her own running parts on her own; she may **change** what runs only after taking a snapshot, with
your yes on what will change, and with an automatic way back; and **nothing she does can reach the machinery that takes
it back**.

Everything below is that sentence made checkable.

## 2. What a change is, and what we back up

A **change** is anything that alters what runs: a new build of her binaries, new QML, a unit file, her config, or a
repair that restarts something. A **snapshot** is a verified, restorable copy of "what runs" at one moment.

**Where:** `~/.local/share/katniss/safe/` (mode 0700), content-addressed so unchanged files cost nothing (the disk is
98 % full; a snapshot of unchanged binaries adds a manifest, not 55 MB):

```
safe/blobs/<ab>/<sha256>        every file once, whatever the number of snapshots holding it
safe/snapshots/<id>/manifest.json   what, where, mode, sha256, size, why, who, the source commit, the db schema
safe/snapshots/<id>/manifest.tsv    the same as `sha256<TAB>mode<TAB>path` for the shell fallback (§6)
safe/changes/<id>.json          a change's record (§4)
safe/journal.jsonl              append-only: every snapshot, apply, restore, rollback, with who asked
safe/last-good                  the id of the newest snapshot a change survived probation under (§5)
safe/rollback.sh                the fallback that needs only sh, sha256sum, cp, systemctl (§6)
```

**What a snapshot holds** (the *code* scope; each is a path list in `[safe]` config, with these defaults):

| Part | Files | Why |
|---|---|---|
| binaries | `~/.local/bin/katniss*` (daemon, CLI, panel daemon, GPU worker, voice helpers) | the thing that breaks |
| units | `~/.config/systemd/user/katniss*` (hers only) | how it starts |
| her config | `~/.config/katniss/*` (config, settings, client files) | settings she changed |
| the screen | the QML the shell loads (`<repo>/ui/qml`, `ui/omarchy-plugin`; 1.8 MB) | it is live from the checkout, not installed |

The **data** scope adds `katniss.sqlite` (a consistent copy by SQLite's own backup, never the live file). It is part of a
snapshot taken **before applying a build** (a new build may migrate the schema forward and an old binary cannot open a
newer database), and of a snapshot you ask for as "everything". Restoring **code** never touches the database; restoring
**data** is a separate, louder yes (it throws away what happened since).

**Never in a snapshot or a restore:** the vault, models and voices (large, not hers to roll), secrets (the LiteLLM key,
tokens), another program's files (`~/.config/hypr`, `~/.config/omarchy`, the lock screen), the user's repositories
(only the QML paths above, copied, never `git checkout`-ed).

**Retention:** `katniss heal prune` keeps the 8 newest snapshots, every one a change was made under in the last 7 days, and
`last-good`, always. Pruning removes manifests, then blobs no manifest names. A snapshot younger than 24 h is never
pruned. (Pruning is a command, not yet scheduled.)

## 3. What she may do alone, what needs your yes, what she never does

| Tier | What | How it is gated |
|---|---|---|
| **Read** | `heal_status` (backups, which is last good, how what runs differs from it, the changes and where each is, what happened last), `heal_diagnose` (her units, disk left, the warnings her daemon logged lately) | runs |
| **Alone** (local, undoable) | `heal_snapshot` ("back everything up"); `heal_change_verify` (runs the gate in the change's own worktree: it only reads and builds there); `heal_change_abandon`; her existing `jobs_retry` for a failed job | runs, then says what it did |
| **Your yes** (a preview you confirm; the model never confirms) | `heal_restart_self` (it ends this turn); `heal_rollback`; `heal_change_start`; `heal_apply` | one preview each, with what will change and the backup it can go back to |
| **Your yes, twice** | changing **source code**: `heal_change_start` (what and where: a worktree on a `self/…` branch of her project, off the *local* main, never your checkout) and `heal_apply` (the diff, the gate's result) are two separate yeses | enforced by the daemon: `heal_apply` refuses to make a preview for a change the gate has not passed, and checks again at your yes |
| **Never** (refused with a code, not previewable) | editing the safe machinery itself (`crates/katniss-safe`, `rollback.sh`, `crates/katnissd/src/selfcare*`, `crates/katniss/src/heal*`, the gate's command list) as part of a change; touching `~/.config/hypr`, `~/.config/omarchy`, others' units, the lock screen, secrets, the vault outside her regions; deleting `last-good` or a snapshot under 24 h; pushing or publishing; turning the watchdog off | the diff is checked by path before a change can be verified (`guard::check_diff`), the restore and apply can only write to places `Layout::allows` names, and the ops that would do these aren't capabilities |

Why this split: a repair of her own parts can't leave you worse off than a restart would, and the snapshot makes even that
undoable; a change that alters *what she is* must show you what, and must be reversible by something that she did not write.

## 4. "Build me something" and "fix this", live

You say "the console flickers when I resize it, fix it" or "I need a routine that does X". She does it in front of you,
in steps she narrates (each step is an event the console shows):

1. **Understand.** She reads what she can (`heal_diagnose`, memory, the logs). If it is a repair, she goes to §3's *alone*
   row. If it needs new code, she says so and asks for the yes to start.
2. **Start** (`heal_change_start {goal, project?}`; preview, your yes): a **change record** is made
   (`proposed`), a *code* snapshot is taken (`snapshotted`), and a coding thread starts through her existing coding-thread
   ability, in its own worktree on `self/<slug>` from `main`, with a fixed preamble the host adds (work only in this
   worktree; do not touch the safe machinery; run fmt, clippy and the tests; finish with a summary). She follows it and
   tells you what it finds (the existing watch).
3. **Verify** (`heal_change_verify {change}`; runs, no yes: it only reads and builds in the worktree): the **gate**,
   streamed step by step: the path guard on the diff (nothing in §3's *never* row), `cargo fmt --check`,
   `cargo clippy -D warnings`, `cargo test` for the crates touched, a release build of the binaries into a staging
   folder, `qmllint` and the harness check when QML changed. Any failure ends in `failed` with the step's output; nothing
   is staged. All green: `verified`, with the staged files' hashes. (A repair-only change skips the build.)
4. **Apply** (`heal_apply {change}`; preview, your yes; only proposable when `verified`): the preview says what changes
   (diffstat, which parts: binaries/QML/units/config), the gate's result, and **the snapshot it will go back to**. On yes,
   the apply protocol (§5) runs.
5. **Probation, then good.** After a healthy start the change stays on probation for 10 minutes (§5); then it is
   `confirmed good` and its snapshot becomes `last-good`'s successor. If it isn't healthy, it has already rolled itself back.

At any time after step 4, "roll it back" (`heal_rollback`) puts the snapshot back: the same protocol, the other way, and
itself a change (it takes a snapshot of what it replaces first, so a rollback can be rolled back).

## 5. The apply protocol and the automatic way back

Run by the **`katniss` CLI as its own process** (`katniss heal apply <change>`), started detached by the daemon after your
yes, because the daemon is among the things it restarts:

1. Take the **pre-change snapshot** (code + data), verify every blob's hash.
2. **Stage** the new files next to their targets (`<name>.katniss-new`), same filesystem, mode set, hash checked.
3. **Stop** the daemon's unit(s), **rename** each staged file over its target (atomic per file), **start** them.
4. **Health:** the daemon answers `status` within 30 s and its unit is `active`; the panel daemon likewise; for QML, the
   shell's log shows no Katniss error after the reload (best effort; it never blocks a rollback).
5. Unhealthy at any point → **restore the pre-change snapshot**, start, check again, record `rolled_back` with the
   reason, send a desktop notification. A failed restore is recorded `restore_failed` and the notification says where
   `rollback.sh` is.
6. Healthy → `on_probation` for 10 minutes; the process stays and re-checks every 5 s. Three failed checks in a row, or
   the unit failing, during probation → step 5. Probation passed → `confirmed`, `last-good` points at the pre-change
   snapshot's successor (a snapshot of the new, now-trusted state).

A **watchdog** (`katniss heal watch`, one pass, idempotent, from a user timer every 2 minutes that you install with
`katniss heal install-watchdog`): if the daemon has been down for 3 passes and what is on disk differs from `last-good`,
it restores `last-good` and notifies you; if what is on disk *is* `last-good` it only restarts and notifies. Nothing else
ever restores on its own.

## 6. When she is the thing that broke

Rollback must work with her dead, so it has three independent paths:

1. **`katniss heal restore <id>`** (or `last-good`): the CLI, no daemon needed.
2. **`~/.local/share/katniss/safe/rollback.sh [id]`**: a POSIX shell script written beside the store (and into every
   snapshot's folder), using only `sh`, `sha256sum`, `cp`, `mv` and `systemctl`, reading `manifest.tsv`. It works even if
   the `katniss` binary itself is the broken one.
3. **By voice or by typing**: "roll back", "go back to before the update", "restore the one from this morning" →
   `heal_status` (the list, with times in words) → `heal_rollback` (preview, your yes).

## 7. Voice and the registry (D40)

Every op above is a socket op with typed arguments, a capability entry (words for the model, class, undo, examples),
a `said` sentence and a closed set of error codes; her tool names say "backup"/"update"/"change", never a product; one
fake-model test per capability; and golden tests for the protocol with a fake host (units, health). New error codes:
`not_verified`, `forbidden_path`, `snapshot_missing`, `snapshot_corrupt`, `probation`.

## 8. What this is not

- Not self-*approval*: she can never confirm her own preview, and the apply cannot be proposed before the gate passed.
- Not a place for her to rewrite her rules: the §3 *never* row is checked by path against every diff.
- Not a backup of your data: the vault and your repositories are yours and untouched.
- Not magic: a change that passes the gate and is healthy for 10 minutes can still be wrong; that is what "roll it back"
  is for, and why the snapshot is kept for a week.

## 9. Build status (2026-12-01)

Built and tested, **not installed and not enabled** (installing replaces binaries and the QML the shell runs, and the
watchdog timer is a unit: both are yours to start, see PROGRESS):

- `crates/katniss-safe`: store, snapshots, restore, drift, prune, guard, change record and states, the gate (on a
  `Runner`), the apply protocol with probation, the person-asked rollback (itself undoable), the watchdog pass,
  `rollback.sh`. 25 tests on a sandbox "home" with a fake machine whose health depends on the files on disk.
- `katniss heal status|snapshot|check|drift|restore|verify|apply|watch|prune|change|install-watchdog`: works with the
  daemon down.
- `heal_*` ops (9), their capability entries (so her tools are generated), the `self` integration whose confirm starts
  the CLI detached, tests with no machine behind them.

Not built (said plainly): repairs beyond restarting her daemon (a failed job already has `jobs_retry`; restarting the panel
daemon and clearing her caches aren't ops: her tool list is at its 70 kB budget, and systemd already restarts the panel
on failure); the QML check beyond `qmllint` (the offscreen harness isn't in the gate); a QML
**deletion** in a change isn't applied (the apply writes files; only a restore removes added ones); she is told a
verify finished by a desktop notification and `heal_status`, not yet by an A18 announcement; the thread's own summary
isn't yet read back into the change record.
