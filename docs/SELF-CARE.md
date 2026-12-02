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
   streamed step by step (each with its seconds): the branch must be committed, and today's `main` is merged into it
   (a conflict ends it, naming the file; D72); the path guard on the diff (nothing in §3's *never* row), `cargo fmt
   --check`, `cargo clippy -D warnings` and `cargo test` for the crates the diff touched (the whole workspace only when a
   workspace manifest changed; a failed test is re-run once, alone), a release build of the binaries into a staging
   folder, `qmllint` and the harness check when QML changed. A `failed` or `verified` change can be checked again. Any failure ends in `failed` with the step's output; nothing
   is staged. All green: `verified`, with the staged files' hashes. (A repair-only change skips the build.)
4. **Apply** (`heal_apply {change}`; preview, your yes; only proposable when `verified`): the preview says what changes
   (diffstat, which parts: binaries/QML/units/config), the gate's result, and **the snapshot it will go back to**. On yes,
   the apply protocol (§5) runs.
5. **Probation, then good, then main.** After a healthy start the change stays on probation for 3 minutes (§5); then it is
   `confirmed good`, its snapshot becomes `last-good`'s successor, and it is **merged into the local `main`** (never pushed),
   so the next install of `main` carries it. If it isn't healthy, it has already rolled itself back and is not merged.

At any time after step 4, "roll it back" (`heal_rollback`) puts the snapshot back: the same protocol, the other way, and
itself a change (it takes a snapshot of what it replaces first, so a rollback can be rolled back).

## 5. The apply protocol and the automatic way back

Run by the **`katniss` CLI as its own process** (`katniss heal apply <change>`), started detached by the daemon after your
yes, because the daemon is among the things it restarts. It is started in **its own systemd scope** (`systemd-run --user
--scope`, not only `setsid`): a process left in the daemon's service is killed when systemd stops that service, which is
what step 3 does (found live 2026-12-01: the first real apply died at the stop and left a lock behind). The lock
(`safe/busy`) records the process id, so a lock whose process is gone is stale at once (two hours for old-format locks);
if an apply dies anyway the change stays "applying", and `katniss heal recover <change>` marks it abandoned (it says how
many staged files were already in place; the backup it took is still there). The daemon refuses an apply in words while a
live one holds the lock, and the CLI sends a desktop notification when an apply fails before it starts:

1. Take the **pre-change snapshot** (code + data), verify every blob's hash.
2. **Stage** the new files next to their targets (`<name>.katniss-new`), same filesystem, mode set, hash checked.
3. **Stop** the daemon's unit(s), **rename** each staged file over its target (atomic per file), **start** them.
4. **Health:** the daemon answers `status` within 30 s and its unit is `active`; the panel daemon likewise; for QML, the
   shell's log shows no Katniss error after the reload (best effort; it never blocks a rollback).
5. Unhealthy at any point → **restore the pre-change snapshot**, start, check again, record `rolled_back` with the
   reason, send a desktop notification. A failed restore is recorded `restore_failed` and the notification says where
   `rollback.sh` is.
6. Healthy → `on_probation` for 3 minutes (`probation_until` is stored in the record); the process stays and re-checks every 5 s,
   and every 30 s compares the installed files with the staged ones: if another install replaced them the change ends
   `superseded` (nothing is rolled back; the person is told to check it again, which brings today's `main` in). Three failed checks in a row, or
   the unit failing, during probation → step 5. Probation passed → `confirmed`, `last-good` points at the pre-change
   snapshot's successor (a snapshot of the new, now-trusted state).

**Landing** (D72): once trusted, `katniss heal apply` merges the change into `main`: a fast-forward (the check already put `main` in
the branch); if `main` moved, it is merged into the branch first; a conflict, an uncommitted branch or someone's own uncommitted file
in the way stops it, naming why, and `main` is untouched. The apply also refuses a change whose `main` or branch moved since its
check (installing it would take that newer work off the machine). `katniss heal land <change>` does it by hand.

A **watchdog** (`katniss heal watch`, one pass, idempotent, from a user timer every 2 minutes that you install with
`katniss heal install-watchdog`): if the daemon has been down for 3 passes and what is on disk differs from `last-good`,
it restores `last-good` and notifies you; if what is on disk *is* `last-good` it only restarts and notifies. Nothing else
ever restores on its own. Each pass also **settles** what a dead process left: a probation whose time is up and whose files are
still in place is trusted (and landed); one whose files were replaced ends `superseded`; a trusted change that couldn't be merged
is tried again (the reason is said once).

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
- Not magic: a change that passes the gate and is healthy for 3 minutes can still be wrong; that is what "roll it back"
  is for, and why the snapshot is kept for a week.

## 10. Her hands: the whole system, not only herself (A32, D66; asked 2026-12-01, **approved and built on the branch, not installed or enabled**)

The human's ask: "control my whole system and do basically anything I would do manually, including handling apps and having
shell access. Anything that does not need sudo it can do itself. For sudo it should ask me for the password. Keep the safety
rails for things that reach other people, delete things, or touch processes, unless I say otherwise."

### 10.1 Does §1–§9 already allow this? No.

§1–§9 let her change *herself* (her binaries, units, config, QML) behind a snapshot. They give her no way to act on the
laptop. What exists today (checked in `docs/CAPABILITIES.md` and the code, 2026-12-01): launch an app (`panel.app_launch`),
quit a process (`panel.proc_kill`, a yes), toggles, themes, the session and Omarchy's menu (`panel.system_run`), clipboard,
open a file or link, coding threads, Jira, Slack, mail. **Missing, all of it**: a shell, running a program with arguments,
a Claude CLI session in a terminal, windows (focus, move, workspace, close), typing and keys into an app, looking at the
screen, writing or moving files, and any root action (A20 is planned, nothing built: D53). Her tool list is also at its
70 kB budget (17.5 k tokens a request), so these cannot be added as one tool each (§10.8).

### 10.2 What is added, as ops (D40: each is a socket op, a capability, a `said`, a test)

All of these are **one tool, `hands {action, …}`** (the budget), off until the person turns on `assistant.system_control`
(as `assistant.self_care` is), and absent from a routine's tools (a routine never gets hands).

| Action | What it does | Built on |
|---|---|---|
| `shell {command, cwd?, timeout?}` | runs one command line as the person, in their environment; output redacted (§1.6), capped (8 kB), returned as *data* | `bash -c` under the policy of §10.3 |
| `run {program, args?, wait?}` | starts a program without a shell (argv exec): GUI apps by name through the panel's app search, or any executable | `panel.app_launch`, `systemd-run --user` |
| `claude {prompt?, cwd, mode}` | `mode: thread` starts a coding thread (the existing A19 ability: visible, followable, the default); `mode: terminal` opens a terminal in `cwd` running `claude` (optionally with a first prompt); `mode: headless` is one `claude -p` call: a **spend**, the count said first (CLAUDE.md) | A19, `ghostty -e`, §1.7 |
| `windows {list, focus, move, workspace, float, fullscreen, close}` | what is open and where, and arranging it | `hyprctl -j clients`, `hyprctl dispatch` |
| `keys {text? or combo?}` | types text or presses a combination into the focused window | `wtype` |
| `screen {what}` | a screenshot of the screen, a window or a region, saved to a file she can open | `grim`, `slurp` |
| `files {read, write, edit, copy, move, trash}` | read and change files in the person's home | the host, never `rm` |
| `sudo {command}` | one command as root (§10.5) | `pkexec` and the system's own password dialog |

### 10.3 The rule that decides: what an action can reach, not which tool it is

The host (not the model) classifies **every** `shell`/`run`/`keys`/`files`/`sudo` call before it runs, with a parser that
splits the command into its simple commands and looks at each (a tokenizer, not a regex over text): any construct it can't
read (`eval`, `$(…)`, backticks, here-documents, process substitution, an unknown program) is treated as the worst tier.

| Tier | Which actions | What happens |
|---|---|---|
| **Runs at once** (receipt shown, logged) | read-only commands (`ls`, `cat`, `rg`, `git status|log|diff`, `df`, `ps`, `hyprctl -j clients`, `systemctl --user status`, `journalctl`), arranging windows (focus, move, workspace, float, fullscreen), launching an app or opening a file, creating a file or directory, writing a file *inside a new path or one she backed up first* (§10.6), a screenshot to a file | she does it and says what she did |
| **Preview, your yes** (the exact command, what it will touch) | **reaches other people**: anything that sends or posts (`curl` with a body, `ssh`, `scp`, `git push`, `gh … create|merge|comment`, mail, chat), **deletes** (`rm`, `rmdir`, `shred`, `find -delete`, `git clean`, `git reset --hard`, `git branch -D`, `docker rm|prune`, `pacman -R`, a `>` onto an existing file, `mv`/`cp` over one, emptying the trash), **touches processes** (`kill`, `pkill`, `killall`, `systemctl stop|restart|disable|mask` of any unit, closing a window, `hyprctl dispatch exit`), installs (`pacman -S`, `yay`, `npm -g`, `pip` outside a venv), and **anything the classifier can't read** | a preview; your yes (voice, a tap, ↵) runs it once |
| **Preview, your yes, and the password** | `sudo` (§10.5) | the system's own dialog asks for the password |
| **Never** (refused with the reason) | the lock screen and anything that could leave the session unusable (CLAUDE.md), the bootloader, PAM, users, `/etc/sudoers*`, partitioning; **writing her own binaries, units, `~/.local/share/katniss/safe`, `~/Projects/katniss/crates/katniss-safe` or `~/.config/katniss` (those go through `heal`, which has the backup and the way back)**; secret files (never read, §1.10); `keys` into a terminal, a password prompt or the polkit dialog | refused, with the words |

Where the rails sit is yours to move ("unless I say otherwise"): each is a setting (`system_control.rails.delete = ask|run`,
`…process`, `…outside`), and a rail that you move to `run` is said back to you in the receipt each time it fires. I
recommend leaving the three you named on `ask`; D64 let coding threads, Jira and Slack run because they are reversible, and
these three are not.

### 10.4 Two protections that don't depend on the classifier being right

1. **A tainted turn asks for everything.** Once a turn has read text from outside (a web page, a mail, a Slack message, a
   file someone else wrote), every `shell`/`run`/`keys`/`files`/`sudo` call for the rest of that turn is a preview, whatever
   the classifier says. A hostile sentence in a mail can't turn into a command that runs. (The host marks the turn; the model
   isn't asked.)
2. **A sandbox for the paths in §10.3's *never* row.** `shell` runs under `bwrap` (installed) with her binaries, units, the
   safe store and `crates/katniss-safe` mounted read-only, so a command that slips past the classifier still can't write
   them. This is enforcement, not policy.

### 10.5 sudo and the password

Her model never sees, is never given, and never types a password. Two paths (A20, D53, unchanged and still unbuilt):

1. **Named root actions** (restart a named service, install a repo package, mount a drive, set the time zone, read the
   system journal): our own root helper `katniss-root` with one sudoers drop-in that you install once; a spoken yes on the
   preview is enough, the helper re-checks every argument and refuses the rest.
2. **Any other root command, your password each time:** the preview shows the exact command line; on your yes the daemon
   runs it with `pkexec`, so **omarchy-shell's own polkit dialog** appears and *you type the password there*, in the
   system's window. It never passes through her, the daemon, the log or the model. This is "ask me for the password when
   needed", done so the password isn't ours to handle.

Not recommended, and not built unless you say so: Katniss drawing her own password card and passing the password to
`sudo -S` (it would pass through the daemon's memory, and one mishearing or injection away from being used for something
else). If you want it anyway: one command per password, held in a zeroed buffer, never logged or stored, shown in the
preview, and refused in a tainted turn.

### 10.6 Backup and rollback for the system (what is covered, and what honestly isn't)

§2's snapshots cover **her** code and config and are unchanged. For the rest:

- **Files she changes.** Before `files` overwrites, edits, moves or deletes anything, the original goes into the same
  content-addressed store (`safe/undo/<action>/`, 50 MB a file, 7 days); a delete is `gio trash`, never `rm`. Files under
  `~/.config`, `~/.bashrc` and the like are first copied to `<file>.bak.katniss-<timestamp>` and the revert is written to
  `actions.jsonl` (CLAUDE.md's rule for the person's live config). `katniss actions undo <id>` (or "undo that") puts the
  original back.
- **Repositories.** A command whose `cwd` is a git repository records `HEAD` and the dirty file list first, so "undo that"
  can restore the tree to it (never by a destructive reset: a new branch or a stash).
- **Windows, toggles, theme:** each has its inverse (move back, the other toggle), as `panel.system_run` already does.
- **Not undoable, and said in the preview:** a sent message or request, a process that was killed, a package install's side
  effects, anything `shell` does that the classifier couldn't read. These are why they are previews.
- **She cannot lose herself by this:** the `never` row keeps `shell`/`files` away from her own binaries, so a mistake in
  hands cannot damage the thing that undoes it, and `heal` (§4–§6) still takes her back if hands are what broke.

### 10.7 What is logged

`~/.local/share/katniss/actions.jsonl` (0600, append-only, 30 days, then a count only): for every hands action the time,
the conversation and what you said (the words heard, redacted), the tier decided and why, the exact command or arguments
(redacted), `cwd`, whether your yes ran it, the exit code and duration, the first 2 kB of output (redacted), the undo id if
there is one, and the snapshot it ran under. Never sent to any model except when you ask "what did you do today". Shown in
the panel (an Actions view) and by `katniss actions`. A password is never in it, the dialog's content is not captured.

### 10.8 The tool budget, and why this is one tool

Her list is 70 kB (17.5 k tokens) and every new tool costs 400–800 bytes a request. `hands` is one tool with eight actions
(~700 bytes), off by default. Past this the list needs a different shape: **tools on demand** (a small `abilities` tool
that lists a group and loads it for the turn), which would also shrink today's list by half. I recommend doing that before
hands grows another action; it is a change to A22 and is yours to approve.

### 10.9 What I recommend, in order (none of it built)

1. **Build now, low risk** (reads and arrangement only, off by default, logged): `windows` (list, focus, move,
   workspace), `shell` with the read-only allowlist, `run` for apps, `claude` in `thread` and `terminal` modes, the action
   log and `katniss actions`. Nothing here deletes, sends or kills.
2. **Build after your yes on each of these choices** (these are the risky parts):
   (a) the preview-for-everything-else policy in §10.3 and the tainted-turn rule;
   (b) `files` writes, with the undo store of §10.6;
   (c) `keys` (typing into apps);
   (d) `screen` (see below: screenshots are not allowed to reach her model today, §1.10);
   (e) sudo through the polkit dialog (§10.5 path 2), and the named root actions (path 1: needs your one-time sudo to install
   the helper);
   (f) `bwrap` around `shell`.
3. **Recommend against:** her own password prompt; any rail on `run` for deletes, outside reach or processes; `shell`
   without the tainted-turn rule; more tools in the list before tools-on-demand.

**Privacy rules that this touches and you would have to change** (PLAN §1.10, CLAUDE.md non-negotiables): window *titles*
never leave the machine (so `windows list` gives her app class, workspace and a handle; "the window with my invoice" is
matched on the host by title, and she never sees the titles); screenshots never reach her model (so `screen` saves a file
and tells her its name; seeing it means your explicit yes each time, which is a change to §1.10 for you to make); secret
files are never read.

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

## 11. Her hands as built (2026-12-01, branch `t3/thread-organize-self-heal`)

The human approved all of §10.9 ("because this is his personal computer"), with: the polkit dialog (no password prompt of
her own), the preview rails for reaching other people, deleting and touching processes (each movable to `run`), backups and
rollback for everything, work only on this branch, and **nothing merged, installed or enabled until he says so**. Built in
four stages, each a commit and each tested with fakes (no real command is run by a test except the `bwrap` sandbox itself):

| Stage | What | Where |
|---|---|---|
| 1 | the classifier, the rails, the sandbox, the action log; `windows`, `shell`, `run`, `claude`, `log` | `crates/katniss-hands` (`shell`, `policy`, `sandbox`, `log`, `windows`, `exec`), `crates/katnissd/src/hands.rs` |
| 2 | `files` (read, write, edit, copy, move, mkdir, trash) with originals kept, `undo`, secrets never read; `katniss actions undo` | `katniss-hands::files` |
| 3 | `keys`, `click`, `screen` (a look: the picture is attached to the tool result) | `katniss-hands::{keys,screen}`, `mcp::image_block` |
| 4 | `root` (named actions through `katniss-root`), `sudo` (any command through `pkexec`); `katniss setup root` | `crates/katniss-root` |

**One tool, `hands {action}`**, offered only when `assistant.system_control` is on (default off); the daemon refuses the op
otherwise; a routine never gets it. The rails are `hands.rail_{delete,process,outside,install,exec,unknown,write}` (`ask` or
`run`; all `ask` but `write`, which runs inside the sandbox); `hands.look_minutes` (10) is how long one yes to look lasts.

How it behaves, as tested:
- **Every call is classified by the host**, never by what the model said it was. `ls`, `git status`, `df` run; making
  files and `cargo build` run inside `bwrap` with her own files read-only (tested against the real `bwrap`); `rm`, overwrites,
  `git push`, `curl -X POST`, `kill`, `systemctl --user restart`, installs, scripts, and anything unreadable (`$(…)`,
  loops, unknown programs) become a preview. A line that does two things asks if either asks. The yes runs the call
  **classified again**: a refusal is not lifted by a yes.
- **Refused whatever the rails say:** writes to her binaries, units, config, the safe store and the machinery's source (also
  through a symlink, `cd` and `..`); `rm -rf /` and `~`; boot, users, disks, PAM, sudoers; ending the session; the lock screen;
  secret files; typing into a terminal, a password manager or the polkit dialog; looking at a password manager or a private
  window.
- **A turn that read outside text** (mail, chat, issues, the clipboard, a page she fetched, a file from Downloads, a screen)
  **asks for everything that isn't a look**, even with every rail on `run`.
- **Titles never leave the machine:** `windows` shows app, workspace and a handle; a title the person says is matched on the host.
- **Screenshots reach Claude, so a look takes a yes**: it says where the picture goes and that pixels can't be cleaned; one yes
  covers that window for `look_minutes` ("stop looking" ends it), a different window or the whole screen asks again. This
  changes PLAN §1.10 (screenshots never reached her model) for looks the person agreed to; recorded in D66.
- **Backups:** `files` keeps every original (50 MB a file, 7 days; a live config also gets `<file>.bak.katniss-<time>`);
  `katniss actions undo` / "undo that" puts it back, moving aside a file changed again since. A shell command's effects are
  not generally undoable: that is why the rails ask first, and the preview says what it would overwrite.
- **Log:** `~/.local/share/katniss/actions.jsonl` (0600, redacted), every call: tier, why, command, exit code, 2 kB of
  output, the undo id; protected from her own shell. `katniss actions`.
- **Root:** `katniss setup root` (one pkexec dialog, you) installs `katniss-root` and one sudoers line, checked with
  `visudo -cf` first; named actions then need no password; `hands sudo` is always a preview and runs through `pkexec`.

**Not verified live (needs you at the keyboard):** `click` (Hyprland's `send_key_state` with `mouse:272` is not confirmed to
click; the error would be returned, and keyboard navigation works regardless); the real polkit dialog from the daemon (spike
R1 of A20); `wtype` into your apps; `grim` of a window on the 1.25-scaled screen. Fullscreen isn't offered (its Lua fields are
unknown). **Not built:** clipboard and the Omarchy menu through hands (the panel's own ops do those); a "take over this
window" mode beyond looks + keys + clicks.
