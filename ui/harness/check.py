#!/usr/bin/env python3
"""L4 panel checks on the offscreen harness against `katniss-paneld --mock` (build katniss-paneld first):
    python3 -I ui/harness/check.py
Asserts the selection and rows the plugin's Panel shows for scripted input; screenshots land in
ui/harness/out/ for a look."""
import json, pathlib, re, subprocess, sys

here = pathlib.Path(__file__).resolve().parent
steps = [
    {"do": "ready"}, {"do": "open"},
    {"do": "type", "text": "fire", "wait": 700}, {"do": "log", "what": "fire"}, {"do": "shot", "name": "fire"},
    {"do": "type", "text": "notes", "wait": 700}, {"do": "log", "what": "notes"}, {"do": "shot", "name": "notes"},
    {"do": "type", "text": "fire", "wait": 700}, {"do": "actions", "wait": 300}, {"do": "log", "what": "app-actions"}, {"do": "shot", "name": "app-actions"},
    {"do": "type", "text": "5 ft to cm", "wait": 700}, {"do": "log", "what": "calc"}, {"do": "shot", "name": "calc"},
    {"do": "down", "wait": 200}, {"do": "log", "what": "calc-down"},
    {"do": "tab", "id": "doc", "wait": 600}, {"do": "log", "what": "doc-tab"},
    {"do": "clipboard", "wait": 700}, {"do": "log", "what": "clip"}, {"do": "shot", "name": "clip"},
    {"do": "down", "wait": 200}, {"do": "down", "wait": 200}, {"do": "down", "wait": 200}, {"do": "down", "wait": 500},
    {"do": "log", "what": "color"}, {"do": "shot", "name": "color"},
    {"do": "actions", "wait": 300}, {"do": "log", "what": "clip-actions"},
    {"do": "tab", "id": "image", "wait": 600}, {"do": "log", "what": "images"}, {"do": "shot", "name": "images"},
    {"do": "tab", "id": "link", "wait": 600}, {"do": "log", "what": "links"},
    {"do": "open", "wait": 600}, {"do": "log", "what": "back"},
    {"do": "open", "payload": {"view": "clipboard"}, "wait": 600}, {"do": "log", "what": "bar-summon"},
    {"do": "open", "wait": 400}, {"do": "tab", "id": "all", "wait": 300}, {"do": "type", "text": "clip", "wait": 700}, {"do": "log", "what": "cmd"}, {"do": "shot", "name": "command"},
    {"do": "enter", "wait": 700}, {"do": "log", "what": "cmd-open"}, {"do": "shot", "name": "command-clipboard"},
    {"do": "back", "wait": 600}, {"do": "log", "what": "cmd-back"},
    {"do": "type", "text": "notes", "wait": 700}, {"do": "log", "what": "drawn-files"},
    {"do": "command", "id": "clipboard", "wait": 800}, {"do": "log", "what": "drawn-clips"},
    # Pop to root (90 s by default): reopening soon keeps the view, query and selection.
    {"do": "down", "wait": 200}, {"do": "down", "wait": 300}, {"do": "log", "what": "pop-clip-before"},
    {"do": "close", "wait": 300}, {"do": "open", "wait": 700}, {"do": "log", "what": "pop-clip-kept"},
    {"do": "back", "wait": 600}, {"do": "type", "text": "fire", "wait": 700},
    {"do": "close", "wait": 300}, {"do": "open", "wait": 700}, {"do": "log", "what": "pop-search-kept"},
    {"do": "close", "wait": 300}, {"do": "age", "seconds": 91}, {"do": "open", "wait": 700}, {"do": "log", "what": "popped"},
    # Escape leaves a "code:" search: the query, then the Code tab, then the panel.
    {"do": "type", "text": "code: parse", "wait": 600}, {"do": "log", "what": "code-on"},
    {"do": "esc", "wait": 300}, {"do": "log", "what": "code-esc1"},
    {"do": "esc", "wait": 300}, {"do": "log", "what": "code-esc2"},
    {"do": "esc", "wait": 300}, {"do": "open", "wait": 600}, {"do": "log", "what": "code-reopen"},
    # Settings in the panel (D26): the command, a switch from the list, a choice with ←, the pane.
    {"do": "type", "text": "settings", "wait": 600}, {"do": "log", "what": "set-cmd"},
    {"do": "enter", "wait": 800}, {"do": "log", "what": "set-open"}, {"do": "shot", "name": "settings"},
    {"do": "type", "text": "battery", "wait": 300}, {"do": "enter", "wait": 600}, {"do": "log", "what": "set-batt"},
    {"do": "type", "text": "remember", "wait": 300}, {"do": "call", "target": "settings", "fn": "step", "args": [-1], "wait": 600}, {"do": "log", "what": "set-pop"},
    {"do": "type", "text": "search folders", "wait": 300}, {"do": "call", "target": "settings", "fn": "primary", "wait": 300}, {"do": "log", "what": "set-pane"},
    {"do": "call", "target": "detail", "fn": "removeAt", "args": [0], "wait": 200}, {"do": "log", "what": "set-armed"},
    {"do": "call", "target": "detail", "fn": "removeAt", "args": [0], "wait": 600}, {"do": "log", "what": "set-removed"}, {"do": "shot", "name": "settings-folders"},
    {"do": "call", "target": "detail", "fn": "done"}, {"do": "esc", "wait": 200}, {"do": "esc", "wait": 400}, {"do": "log", "what": "set-back"},
    # Lock Keyboard: never ↵ here, that would lock the real keyboard.
    {"do": "command", "id": "lock-keyboard", "wait": 600}, {"do": "log", "what": "lock-open"}, {"do": "shot", "name": "lock-keyboard"},
    {"do": "type", "text": "3m", "wait": 300}, {"do": "log", "what": "lock-typed"},
    {"do": "esc", "wait": 200}, {"do": "esc", "wait": 400}, {"do": "log", "what": "lock-back"},
    # Phase 9: system commands in the main list, a typed timer, a snippet keyword (mock: nothing runs).
    {"do": "type", "text": "night", "wait": 700}, {"do": "log", "what": "sys-night"},
    {"do": "type", "text": "shut", "wait": 700}, {"do": "enter", "wait": 300}, {"do": "log", "what": "sys-armed"}, {"do": "shot", "name": "sys-shutdown"},
    {"do": "enter", "wait": 500}, {"do": "log", "what": "sys-ran"},
    {"do": "open", "wait": 400}, {"do": "type", "text": "25m tea", "wait": 800}, {"do": "log", "what": "main-timer"}, {"do": "shot", "name": "main-timer"},
    {"do": "type", "text": ";sig", "wait": 800}, {"do": "log", "what": "main-snippet"},
    {"do": "type", "text": "", "wait": 200},
    # Timer view: presets and the two seeded timers, then a typed one.
    {"do": "command", "id": "timers", "wait": 800}, {"do": "log", "what": "timers"}, {"do": "shot", "name": "timers"},
    {"do": "type", "text": "10 tea", "wait": 600}, {"do": "log", "what": "timer-typed"},
    {"do": "esc", "wait": 200}, {"do": "esc", "wait": 400}, {"do": "log", "what": "timers-back"},
    # Process Monitor: CPU first, Tab to GPU, ↵ twice ends the busy app (the mock only forgets it).
    {"do": "command", "id": "procs", "wait": 2200}, {"do": "log", "what": "procs"}, {"do": "shot", "name": "procs"},
    {"do": "call", "target": "procs", "fn": "cycleSort", "args": [1], "wait": 1600}, {"do": "log", "what": "procs-gpu"},
    {"do": "call", "target": "procs", "fn": "cycleSort", "args": [-1], "wait": 1600},
    {"do": "enter", "wait": 300}, {"do": "log", "what": "procs-armed"},
    {"do": "enter", "wait": 2000}, {"do": "log", "what": "procs-killed"},
    {"do": "esc", "wait": 400}, {"do": "log", "what": "procs-back"},
    # Snippets: the seeded five; a snippet with a blank asks for it first.
    {"do": "command", "id": "snippets", "wait": 800}, {"do": "log", "what": "snippets"}, {"do": "shot", "name": "snippets"},
    {"do": "type", "text": "greet", "wait": 600}, {"do": "enter", "wait": 400}, {"do": "log", "what": "snippet-args"}, {"do": "shot", "name": "snippet-args"},
    {"do": "call", "target": "snippet", "fn": "escaped", "wait": 200}, {"do": "esc", "wait": 200}, {"do": "esc", "wait": 400},
    # Create Snippet saves through the daemon and lands in the list.
    {"do": "command", "id": "snippet-new", "wait": 600}, {"do": "log", "what": "snippet-new"}, {"do": "shot", "name": "snippet-new"},
    {"do": "call", "target": "editor", "fn": "load", "args": [{"name": "Address", "keyword": "!addr", "body": "1 Main St"}], "wait": 200},
    {"do": "call", "target": "editor", "fn": "submit", "wait": 1000}, {"do": "log", "what": "snippet-saved"},
    {"do": "esc", "wait": 200}, {"do": "esc", "wait": 400}, {"do": "open", "wait": 400},
    # Omarchy Commands (fixture scripts) and Pick Theme.
    {"do": "command", "id": "omarchy", "wait": 800}, {"do": "log", "what": "omarchy"},
    {"do": "esc", "wait": 400},
    {"do": "command", "id": "themes", "wait": 800}, {"do": "log", "what": "themes"}, {"do": "shot", "name": "themes"},
    {"do": "esc", "wait": 400},
    # Omarchy's menu (D35, the mock's slice of it; nothing runs).
    {"do": "type", "text": "install", "wait": 800}, {"do": "log", "what": "menu-main"}, {"do": "shot", "name": "menu-main"},
    {"do": "enter", "wait": 800}, {"do": "log", "what": "menu-install"}, {"do": "shot", "name": "menu-install"},
    {"do": "down", "wait": 100}, {"do": "down", "wait": 200}, {"do": "enter", "wait": 400}, {"do": "log", "what": "menu-browser"},
    {"do": "esc", "wait": 300}, {"do": "log", "what": "menu-up"},
    {"do": "type", "text": "aur", "wait": 400}, {"do": "log", "what": "menu-search"}, {"do": "shot", "name": "menu-search"},
    {"do": "type", "text": "", "wait": 200}, {"do": "esc", "wait": 300}, {"do": "log", "what": "menu-top"},
    {"do": "esc", "wait": 400}, {"do": "log", "what": "menu-back"},
    {"do": "type", "text": "lock", "wait": 800}, {"do": "log", "what": "menu-dup"},
    {"do": "type", "text": "aur", "wait": 800}, {"do": "log", "what": "menu-aur"},
    {"do": "command", "id": "menu", "wait": 800}, {"do": "log", "what": "menu-cmd"},
    {"do": "type", "text": "omarchy pkg", "wait": 300}, {"do": "type", "text": "package", "wait": 300}, {"do": "enter", "wait": 600}, {"do": "log", "what": "menu-ran"},
    {"do": "open", "wait": 400}, {"do": "log", "what": "island-state"},
    # P-D36: a view summoned directly is remembered for that summon only; Super+D lands on search.
    {"do": "close", "wait": 300}, {"do": "open", "payload": {"view": "clipboard"}, "wait": 600},
    {"do": "down", "wait": 200}, {"do": "log", "what": "direct-clip"},
    {"do": "close", "wait": 300}, {"do": "open", "wait": 700}, {"do": "log", "what": "direct-then-super"},
    {"do": "close", "wait": 300}, {"do": "open", "payload": {"view": "settings"}, "wait": 600},
    {"do": "close", "wait": 300}, {"do": "open", "payload": {"view": "settings"}, "wait": 600}, {"do": "log", "what": "direct-again"},
    {"do": "close", "wait": 300}, {"do": "open", "wait": 700}, {"do": "log", "what": "direct-again-super"},
    # D37 Home: pinned, running and recent on an empty field; pinning from Ctrl+K; moving a pin.
    {"do": "type", "text": "", "wait": 700}, {"do": "log", "what": "home"}, {"do": "shot", "name": "home"},
    {"do": "key-enter", "wait": 400}, {"do": "log", "what": "home-enter"},
    {"do": "open", "wait": 400}, {"do": "type", "text": "slack", "wait": 700}, {"do": "call", "target": "search", "fn": "togglePinned", "args": ["app:Slack", "Slack"], "wait": 400},
    {"do": "type", "text": "", "wait": 700}, {"do": "log", "what": "home-pinned"},
    {"do": "down", "wait": 100}, {"do": "down", "wait": 100}, {"do": "call", "target": "search", "fn": "movePinned", "args": [-1], "wait": 600}, {"do": "log", "what": "home-moved"},
    # 11.5: a short text naming an app caps the files below it; "Show all" lifts the cap.
    {"do": "type", "text": "sla", "wait": 900}, {"do": "log", "what": "short"},
    {"do": "call", "target": "search", "fn": "showAllFiles", "wait": 300}, {"do": "log", "what": "short-all"},
    {"do": "type", "text": "slac", "wait": 900}, {"do": "log", "what": "short-again"},
    # 11.1 view stack: Save as snippet from the clipboard, Esc returns there, then to the search.
    {"do": "type", "text": "", "wait": 300}, {"do": "command", "id": "clipboard", "wait": 700},
    {"do": "call", "fn": "openSnippetEditor", "args": [{"name": "n", "body": "b"}], "wait": 500}, {"do": "log", "what": "nav-edit"},
    {"do": "esc", "wait": 500}, {"do": "log", "what": "nav-edit-back"},
    {"do": "esc", "wait": 500}, {"do": "log", "what": "nav-clip-back"},
    # Ctrl+Shift+N creates a snippet even when the list is empty (Phase 17.B, D8: Ctrl+N alone always moves down).
    {"do": "command", "id": "snippets", "wait": 700}, {"do": "type", "text": "zzzz", "wait": 400}, {"do": "log", "what": "nav-none"},
    {"do": "key", "key": 78, "mods": 67108864, "wait": 300}, {"do": "log", "what": "nav-ctrl-n-plain"},
    {"do": "key", "key": 78, "mods": 100663296, "wait": 500}, {"do": "log", "what": "nav-ctrl-n"},
    {"do": "esc", "wait": 500}, {"do": "log", "what": "nav-ctrl-n-back"},
    # The query field's indexing badge (2026-11-26): what `status` says, as katniss-paneld sends it (a code pass shows only
    # once it has had work for 2 s, with cumulative numbers; between passes, and once a pass is done, nothing).
    {"do": "esc", "wait": 300}, {"do": "open", "wait": 400},
    {"do": "call", "fn": "harnessStatus", "args": [{"phase": "indexing", "main": {"done": 0, "total": 0}, "code": {"done": 30, "total": 120}}], "wait": 100}, {"do": "log", "what": "badge-code"},
    {"do": "call", "fn": "harnessStatus", "args": [{"phase": "indexing", "main": {"done": 2, "total": 8}, "code": {"done": 30, "total": 120}}], "wait": 100}, {"do": "log", "what": "badge-main-first"},
    {"do": "call", "fn": "harnessStatus", "args": [{"phase": "syncing", "main": {"done": 0, "total": 0}, "code": {"done": 0, "total": 0}}], "wait": 100}, {"do": "log", "what": "badge-sync-only"},
    {"do": "call", "fn": "harnessStatus", "args": [{"phase": "indexing", "main": {"done": 0, "total": 0}, "code": {"done": 120, "total": 120}}], "wait": 100}, {"do": "log", "what": "badge-code-done"},
    {"do": "call", "fn": "harnessStatus", "args": [{"phase": "idle", "main": {"done": 0, "total": 0}, "code": {"done": 30, "total": 120}}], "wait": 100}, {"do": "log", "what": "badge-idle"},
]
out = subprocess.run([str(here / "run.sh"), json.dumps(steps)], capture_output=True, text=True).stdout
# 11.4: ↵ typed in the same burst as the text, with the daemon's apps answer 60 ms late (twice: the type step asks twice), still
# launches the app the answer brings (not whatever was on screen).
slow = [{"do": "ready"}, {"do": "open"}, {"do": "type", "text": "notes", "wait": 700},
        {"do": "type", "text": "fire", "wait": 5}, {"do": "key-enter", "wait": 900}, {"do": "log", "what": "slow-enter"}]
import os
out += subprocess.run([str(here / "run.sh"), json.dumps(slow), str(here / "out-slow")], capture_output=True, text=True,
                      env=dict(os.environ, HARNESS_APPS_LATENCY_MS="60")).stdout
# Phase 12: the demo extension (tests/ext-demo/demo.py) against the mock: a prefix source, a view
# with chips, previews of each kind, a form, a stream, and the extension going away.
ext = [{"do": "ready"}, {"do": "open", "wait": 700}, {"do": "logext", "what": "x-connected"},
       {"do": "type", "text": "tasks", "wait": 800}, {"do": "logext", "what": "x-command"},
       {"do": "type", "text": "!hi there", "wait": 900}, {"do": "logext", "what": "x-prefix"}, {"do": "shot", "name": "x-prefix"},
       {"do": "type", "text": "", "wait": 300},
       {"do": "command", "id": "ext:demo:todos", "wait": 1000}, {"do": "logext", "what": "x-view"}, {"do": "shot", "name": "x-view"},
       {"do": "call", "target": "ext", "fn": "pickChip", "args": ["done"], "wait": 600}, {"do": "logext", "what": "x-chip-done"},
       {"do": "call", "target": "ext", "fn": "pickChip", "args": [""], "wait": 500},
       {"do": "type", "text": "finance", "wait": 1200}, {"do": "logext", "what": "x-filter"}, {"do": "shot", "name": "x-stream"},
       {"do": "type", "text": "", "wait": 500}, {"do": "logext", "what": "x-all"},
       {"do": "actions", "wait": 300}, {"do": "logext", "what": "x-actions"},
       # Phase 17.B: Esc closes the action panel first (a real ↵ inside it would have closed it too).
       {"do": "esc", "wait": 200},
       {"do": "enter", "wait": 700}, {"do": "logext", "what": "x-done"},
       # The form preview: the first row is "New todo".
       {"do": "type", "text": "new", "wait": 1000}, {"do": "logext", "what": "x-form"}, {"do": "shot", "name": "x-form"},
       {"do": "call", "target": "extform", "fn": "set", "args": ["text", "Write tests"], "wait": 100},
       {"do": "call", "target": "extform", "fn": "set", "args": ["due", "tomorrow"], "wait": 100},
       {"do": "call", "target": "extform", "fn": "send", "wait": 900}, {"do": "logext", "what": "x-saved"},
       {"do": "type", "text": "", "wait": 500}, {"do": "esc", "wait": 400}, {"do": "logext", "what": "x-back"},
       # Extensions: listed with their state, ↵ switches one off (the daemon drops it).
       # Settings → Panel Background changes the surface's opacity, and back.
       {"do": "call", "target": "client", "fn": "configSet", "args": [{"ui": {"panel_background": "solid"}}], "wait": 500}, {"do": "logext", "what": "x-solid"},
       {"do": "call", "target": "client", "fn": "configSet", "args": [{"ui": {"panel_background": "clear"}}], "wait": 500}, {"do": "logext", "what": "x-clear"},
       {"do": "call", "target": "client", "fn": "configSet", "args": [{"ui": {"panel_background": "frosted"}}], "wait": 500}, {"do": "logext", "what": "x-frosted"},
       {"do": "type", "text": "extens", "wait": 700}, {"do": "enter", "wait": 800}, {"do": "logext", "what": "x-list"},
       {"do": "enter", "wait": 900}, {"do": "logext", "what": "x-off"}]
out += subprocess.run([str(here / "run.sh"), json.dumps(ext), str(here / "out-ext")], capture_output=True, text=True,
                      env=dict(os.environ, HARNESS_EXT=str(here.parent.parent / "tests" / "ext-demo" / "demo.py"))).stdout
# Phase 14: what an extension can draw (tests/ext-demo/katniss_like.py): chips, counts, group counts, a properties
# block, a toast with Undo, and a form that ↵ saves with a date picker and a searchable project.
p14 = [{"do": "ready"}, {"do": "open"}, {"do": "command", "id": "ext:katniss:todos", "wait": 1200}, {"do": "logui", "what": "p14-open"},
       {"do": "down", "wait": 250}, {"do": "down", "wait": 250}, {"do": "down", "wait": 700}, {"do": "logui", "what": "p14-row"},
       {"do": "enter", "wait": 900}, {"do": "logui", "what": "p14-toast"},
       {"do": "up", "wait": 250}, {"do": "up", "wait": 250}, {"do": "up", "wait": 800},
       {"do": "logui", "what": "p14-form"}, {"do": "enter", "wait": 500}, {"do": "logui", "what": "p14-form-in"},
       {"do": "call", "target": "extform", "fn": "openPicker", "args": ["due", "fri"], "wait": 400}, {"do": "logui", "what": "p14-picker"}, {"do": "shot", "name": "p14-picker"}]
p14b = [{"do": "ready"}, {"do": "open"}, {"do": "command", "id": "ext:katniss:todos", "wait": 1200},
        {"do": "down", "wait": 250}, {"do": "down", "wait": 250}, {"do": "down", "wait": 700},
        {"do": "actions", "wait": 400}, {"do": "logui", "what": "p14-actions"}, {"do": "shot", "name": "p14-actions"}]
# An action that opens a form (Edit, from Ctrl+K or its key) must leave the form on screen: the search view's own preview pane
# must not also ask the extension and overwrite it with a plain preview.
p14c = [{"do": "ready"}, {"do": "open"}, {"do": "command", "id": "ext:katniss:todos", "wait": 1200},
        {"do": "down", "wait": 250}, {"do": "down", "wait": 700}, {"do": "logui", "what": "p14c-before"},
        {"do": "call", "target": "ext", "fn": "runAction", "args": ["edit"], "wait": 1200}, {"do": "logui", "what": "p14c-after"}]
out += subprocess.run([str(here / "run.sh"), json.dumps(p14c), str(here / "out-p14c")], capture_output=True, text=True,
                      env=dict(os.environ, HARNESS_EXT=str(here.parent.parent / "tests" / "ext-demo" / "katniss_like.py"))).stdout
out += subprocess.run([str(here / "run.sh"), json.dumps(p14b), str(here / "out-p14b")], capture_output=True, text=True,
                      env=dict(os.environ, HARNESS_EXT=str(here.parent.parent / "tests" / "ext-demo" / "katniss_like.py"))).stdout
out += subprocess.run([str(here / "run.sh"), json.dumps(p14), str(here / "out-p14")], capture_output=True, text=True,
                      env=dict(os.environ, HARNESS_EXT=str(here.parent.parent / "tests" / "ext-demo" / "katniss_like.py"))).stdout
# Phase 17.E (design system forms): Katniss's Jira edit (ScreenJiraEdit) draws its title and description, the priority as a
# segmented control with the current value selected, the status as a dropdown (one label given twice drawn once), number
# and duration fields; the action bar's primary is the submit; a field that can't be read says why under it; ↵ (the
# primary, with the form holding the keys) sends typed values.
p17e = [{"do": "ready"}, {"do": "open"}, {"do": "command", "id": "ext:katniss:jira", "wait": 1500}, {"do": "logui", "what": "p17e-list"},
        {"do": "call", "target": "extform", "fn": "logState", "args": ["p17e-form"]},
        {"do": "enter", "wait": 400}, {"do": "logui", "what": "p17e-in"},
        {"do": "call", "target": "extform", "fn": "openSelect", "args": ["status", ""], "wait": 300},
        {"do": "call", "target": "extform", "fn": "logState", "args": ["p17e-dd"]},
        {"do": "call", "target": "extform", "fn": "set", "args": ["points", "three"]}, {"do": "call", "target": "extform", "fn": "send", "wait": 400},
        {"do": "call", "target": "extform", "fn": "logState", "args": ["p17e-err"]}, {"do": "logui", "what": "p17e-err-ui"},
        {"do": "call", "target": "extform", "fn": "set", "args": ["points", "5"]}, {"do": "call", "target": "extform", "fn": "set", "args": ["estimate", "1.5h"]},
        {"do": "call", "target": "extform", "fn": "set", "args": ["priority", "high"]},
        {"do": "enter", "wait": 900}, {"do": "logui", "what": "p17e-sent"}]
out += subprocess.run([str(here / "run.sh"), json.dumps(p17e), str(here / "out-p17e")], capture_output=True, text=True,
                      env=dict(os.environ, HARNESS_EXT=str(here.parent.parent / "tests" / "ext-demo" / "katniss_like.py"))).stdout
# Phase 17.G (protocol v5) against katniss_like.py: a row action's `push` and an extension's `ext_push` push a `detail`
# view that Esc pops back to the exact row; the detail card spans the body (content 624 px, padding 20 × 28); the query
# filters a transcript live and ↵ sends it with the enter action; a toast with the same id updates in place; an Ask
# answer streams status → text → sources → suggestions → finish; Ctrl+2 opens source 2; → enters the reading zone (Tab
# walks citations, sources and chips, ↵ opens, Ctrl+A Ctrl+C copies everything, Esc or a typed character leave); a
# page form shows a readonly and a disabled field and asks before a change is dropped.
CTRL = 0x04000000
GK = {"right": 0x01000014, "left": 0x01000012, "tab": 0x01000001, "backtab": 0x01000002, "esc": 0x01000000, "enter": 0x01000004,
      "down": 0x01000015, "2": 0x32, "a": 0x41, "c": 0x43, "s": 0x53, "g": 0x47}
def key(k, mods=0, text=""):
    return {"do": "key", "key": GK[k], "mods": mods, "text": text, "wait": 300}
def rk(k, mods=0, text=""):
    return {"do": "readkey", "key": GK[k], "mods": mods, "text": text, "wait": 250}
p17g = [{"do": "ready"}, {"do": "open"}, {"do": "log", "what": "g-caps"},
  # Calls: push by an action's `push` (no round trip), pop back to the row.
  {"do": "command", "id": "ext:katniss:calls", "wait": 1200}, {"do": "logdetail", "what": "g-calls"}, {"do": "shot", "name": "calls"},
  {"do": "key-enter", "wait": 1200}, {"do": "logdetail", "what": "g-meeting"}, {"do": "shot", "name": "meeting"},
  {"do": "esc", "wait": 600}, {"do": "logdetail", "what": "g-back1"},
  # The second row: the action goes to the extension, which answers with ext_push.
  {"do": "down", "wait": 500}, {"do": "key-enter", "wait": 1300}, {"do": "logdetail", "what": "g-pushed2"},
  {"do": "type", "text": "royalty", "wait": 900}, {"do": "logdetail", "what": "g-filter"}, {"do": "shot", "name": "meeting-filter"},
  {"do": "key-enter", "wait": 600}, {"do": "logdetail", "what": "g-enter-query"},
  {"do": "type", "text": "", "wait": 700},
  key("s", CTRL), {"do": "logdetail", "what": "g-toast1"}, {"do": "wait", "wait": 900}, {"do": "logdetail", "what": "g-toast2"},
  key("right"), {"do": "logdetail", "what": "g-read"}, {"do": "shot", "name": "meeting-reading"},
  rk("esc"), {"do": "logdetail", "what": "g-read-esc"},
  {"do": "esc", "wait": 600}, {"do": "logdetail", "what": "g-back2"},
  # The note form: readonly, disabled, dirty guard.
  {"do": "down", "wait": 500}, {"do": "key-enter", "wait": 1300}, {"do": "logdetail", "what": "g-form"}, {"do": "shot", "name": "note-form"},
  {"do": "call", "target": "extform", "fn": "set", "args": ["note", "Scope royalties, then alert on the webhook."], "wait": 200},
  {"do": "esc", "wait": 500}, {"do": "logdetail", "what": "g-guard"}, {"do": "shot", "name": "note-guard"},
  {"do": "call", "fn": "harnessSheet", "args": [False], "wait": 400}, {"do": "logdetail", "what": "g-guard-cancel"},
  {"do": "esc", "wait": 500}, {"do": "call", "fn": "harnessSheet", "args": [True], "wait": 700}, {"do": "logdetail", "what": "g-guard-ok"},
  # Ask: thinking, stream, sources, Ctrl+2, reading zone.
  {"do": "open", "wait": 400}, {"do": "command", "id": "ext:katniss:ask", "wait": 700}, {"do": "logdetail", "what": "g-ask-mid"}, {"do": "shot", "name": "ask-thinking"},
  {"do": "wait", "wait": 2600}, {"do": "logdetail", "what": "g-ask-done"}, {"do": "shot", "name": "ask"},
  key("2", CTRL, "2"), {"do": "logdetail", "what": "g-ctrl2"},
  {"do": "type", "text": "", "wait": 300},
  key("right"), rk("tab"), {"do": "logdetail", "what": "g-tab1"}, {"do": "shot", "name": "ask-reading"},
  rk("tab"), rk("tab"), rk("tab"), rk("tab"), rk("tab"), {"do": "logdetail", "what": "g-tab6"}, rk("tab"), {"do": "logdetail", "what": "g-tab7"},
  rk("enter"), {"do": "logdetail", "what": "g-tab-enter"},
  rk("a", CTRL), rk("c", CTRL), {"do": "logdetail", "what": "g-copy"},
  rk("a", 0, "w"), {"do": "logdetail", "what": "g-typed"},
  # A follow-up: ↵ sends the question; the answer comes with the earlier turn above it and the field cleared.
  {"do": "type", "text": "And PayCo?", "wait": 300}, {"do": "key-enter", "wait": 3200}, {"do": "logdetail", "what": "g-followup"}, {"do": "shot", "name": "ask-followup"},
  # An ext_push with no session lands on what is on screen; Esc comes back to the answer.
  key("g", CTRL), {"do": "wait", "wait": 900}, {"do": "logdetail", "what": "g-sessionless"},
  {"do": "esc", "wait": 600}, {"do": "logdetail", "what": "g-sessionless-back"},
]
out += subprocess.run([str(here / "run.sh"), json.dumps(p17g), str(here / "out-p17g")], capture_output=True, text=True,
                      env=dict(os.environ, HARNESS_EXT=str(here.parent.parent / "tests" / "ext-demo" / "katniss_like.py"))).stdout
# ext-ui-4 (Phase 17 completion contract) against demo.py: `ext_view_state` (loading bar + list skeleton, status),
# the search accessory (dropdown by a real click and by Ctrl+K and keys, date by Ctrl+K and keys, status shown, Esc closes
# the popover first), a view-level action key, `bad_key` coming back to the extension, a grid (2D arrows, a click, ↵,
# Ctrl+→ detail), and a main-search hit whose ↵ pushes the grid (Esc and ⌫ back to the same query and hit).
QK = {"up": 0x01000013, "down": 0x01000015, "left": 0x01000012, "right": 0x01000014, "enter": 0x01000004, "esc": 0x01000000,
      "backspace": 0x01000003, "r": 0x52, "x": 0x58, "a": 0x41}
def qk(k, mods=0, text="", wait=300):
    return {"do": "key", "key": QK[k], "mods": mods, "text": text, "wait": wait}
q4 = [{"do": "ready"}, {"do": "open", "wait": 700}, {"do": "logq", "what": "q-caps"},
  {"do": "command", "id": "ext:demo:filters", "wait": 450}, {"do": "logq", "what": "q-loading"}, {"do": "shot", "name": "q-loading"},
  {"do": "wait", "wait": 1700}, {"do": "logq", "what": "q-loaded"}, {"do": "shot", "name": "q-filters"},
  {"do": "click", "what": "accessory", "wait": 400}, {"do": "logq", "what": "q-dd-open"}, {"do": "shot", "name": "q-dropdown-open"},
  {"do": "click", "what": "option", "index": 1, "wait": 900}, {"do": "logq", "what": "q-dd-mouse"},
  {"do": "actions", "wait": 300}, {"do": "logq", "what": "q-ctrlk"}, {"do": "shot", "name": "q-ctrlk"},
  {"do": "pick", "id": "accessory:group", "wait": 300}, {"do": "logq", "what": "q-dd-key-open"},
  qk("a", 0, "a"), {"do": "logq", "what": "q-dd-typed"},
  qk("up"), qk("enter", wait=900), {"do": "logq", "what": "q-dd-key"},
  {"do": "actions", "wait": 300}, {"do": "pick", "id": "accessory:group", "wait": 300},
  {"do": "esc", "wait": 300}, {"do": "logq", "what": "q-esc-popover"},
  {"do": "click", "what": "accessory", "wait": 300}, qk("esc"), {"do": "logq", "what": "q-esc-key"},
  qk("r", CTRL, wait=700), {"do": "logq", "what": "q-viewkey"},
  {"do": "actions", "wait": 300}, {"do": "pick", "id": "bad-key", "wait": 900}, {"do": "logq", "what": "q-badkey"},
  {"do": "open", "wait": 400}, {"do": "command", "id": "ext:demo:days", "wait": 900}, {"do": "logq", "what": "q-days"}, {"do": "shot", "name": "q-date-closed"},
  {"do": "actions", "wait": 300}, {"do": "pick", "id": "accessory:day", "wait": 300}, {"do": "logq", "what": "q-cal-open"}, {"do": "shot", "name": "q-date-open"},
  qk("left"), qk("enter", wait=900), {"do": "logq", "what": "q-day-picked"}, {"do": "shot", "name": "q-day-picked"},
  {"do": "actions", "wait": 300}, {"do": "pick", "id": "accessory:day", "wait": 300}, qk("x", 0, "x", 900), {"do": "logq", "what": "q-day-cleared"},
  {"do": "open", "wait": 400}, {"do": "type", "text": "shots", "wait": 1300}, {"do": "logq", "what": "q-search"},
  {"do": "call", "fn": "choose", "args": ["x:demo:g1", True], "wait": 300}, {"do": "logq", "what": "q-search-sel"}, {"do": "shot", "name": "q-search-hit"},
  {"do": "key-enter", "wait": 1200}, {"do": "logq", "what": "q-grid"}, {"do": "shot", "name": "q-grid"},
  qk("right"), {"do": "logq", "what": "q-g-right"}, qk("down"), {"do": "logq", "what": "q-g-down"}, qk("left"), {"do": "logq", "what": "q-g-left"},
  qk("up"), {"do": "logq", "what": "q-g-up"},
  {"do": "click", "what": "tile", "index": 2, "wait": 400}, {"do": "logq", "what": "q-g-click"},
  {"do": "key-enter", "wait": 700}, {"do": "logq", "what": "q-g-enter"},
  qk("right", CTRL, wait=1000), {"do": "logq", "what": "q-g-detail"}, {"do": "shot", "name": "q-grid-detail"},
  {"do": "readkey", "key": QK["esc"], "mods": 0, "text": "", "wait": 400}, {"do": "logq", "what": "q-g-detail-closed"},
  {"do": "esc", "wait": 1500}, {"do": "logq", "what": "q-back"}, {"do": "shot", "name": "q-back-to-search"},
  {"do": "key-enter", "wait": 1200}, {"do": "logq", "what": "q-grid-again"},
  qk("backspace", wait=1500), {"do": "logq", "what": "q-back-bs"},
  # A view opened straight from the Island (its Review button) keeps the launcher's home under it: Esc goes there, then closes.
  {"do": "close", "wait": 300}, {"do": "open", "wait": 600},
  {"do": "call", "fn": "openExtFromHome", "args": [{"ext": "demo", "view_id": "filters", "params": {}}], "wait": 1200}, {"do": "logq", "what": "q-home-open"},
  {"do": "esc", "wait": 900}, {"do": "logq", "what": "q-home-back"},
  {"do": "esc", "wait": 600}, {"do": "logext", "what": "q-home-closed"},
]
out += subprocess.run([str(here / "run.sh"), json.dumps(q4), str(here / "out-q4")], capture_output=True, text=True,
                      env=dict(os.environ, HARNESS_EXT=str(here.parent.parent / "tests" / "ext-demo" / "demo.py"))).stdout
# 11.12: Ctrl+G in the Process Monitor keeps the selected process selected under the other grouping.
grp = [{"do": "ready"}, {"do": "open"}, {"do": "command", "id": "procs", "wait": 2200}, {"do": "down", "wait": 200}, {"do": "log", "what": "grp-before"},
       {"do": "call", "target": "procs", "fn": "toggleGroup", "wait": 1800}, {"do": "log", "what": "grp-after"},
       {"do": "call", "target": "procs", "fn": "toggleGroup", "wait": 1800}, {"do": "log", "what": "grp-back"}]
out += subprocess.run([str(here / "run.sh"), json.dumps(grp), str(here / "out-grp")], capture_output=True, text=True).stdout
# Phase 17.B (design system: shell and key map) against the demo extension: Esc closes the action panel before anything
# else, an action with `confirm` asks with a sheet (Esc cancels, ↵ runs), each chip has its own empty text, an
# extension toast carries its style, and Ctrl+K on a row with no actions opens nothing.
ds = [{"do": "ready"}, {"do": "open"}, {"do": "command", "id": "ext:demo:todos", "wait": 1200},
      {"do": "type", "text": "finance", "wait": 700}, {"do": "logext", "what": "ds-row"},
      {"do": "actions", "wait": 300}, {"do": "logext", "what": "ds-actions"},
      {"do": "esc", "wait": 300}, {"do": "logext", "what": "ds-actions-esc"},
      {"do": "call", "target": "ext", "fn": "runAction", "args": ["forget"], "wait": 400}, {"do": "logext", "what": "ds-sheet"}, {"do": "shot", "name": "ds-sheet"},
      {"do": "esc", "wait": 400}, {"do": "logext", "what": "ds-sheet-esc"},
      {"do": "call", "target": "ext", "fn": "runKey", "args": ["ctrl+delete"], "wait": 400}, {"do": "logext", "what": "ds-sheet-key"},
      {"do": "call", "fn": "harnessSheet", "args": [True], "wait": 900}, {"do": "logext", "what": "ds-forgot"},
      {"do": "type", "text": "", "wait": 500},
      {"do": "call", "target": "ext", "fn": "pickChip", "args": ["later"], "wait": 900}, {"do": "logext", "what": "ds-later"}, {"do": "shot", "name": "ds-later"},
      {"do": "actions", "wait": 300}, {"do": "logext", "what": "ds-later-actions"}]
out += subprocess.run([str(here / "run.sh"), json.dumps(ds), str(here / "out-ds")], capture_output=True, text=True,
                      env=dict(os.environ, HARNESS_EXT=str(here.parent.parent / "tests" / "ext-demo" / "demo.py"))).stdout
# 11.12 mouse: real pointer events through QtTest: click selects, double click runs, outside closes.
out += subprocess.run([str(here / "run.sh"), "[]", str(here / "out-mouse")], capture_output=True, text=True,
                      env=dict(os.environ, HARNESS_CLICKS="1")).stdout
states = {}
for line in out.splitlines():
    m = re.search(r"HARNESS (\S+) (\{.*\})", line)
    if m:
        states[m.group(1)] = json.loads(m.group(2))
# `--golden FILE` records every state the steps logged; `--compare FILE` diffs against a recording
# (the panel split, PHASE11-PLAN 11.1, must leave every state byte-identical).
volatile = ("closedAgo", "appsGen", "calcGen", "appsAnswered", "calcAnswered", "drawn", "err", "caps")
def steady(all_states):
    # `drawn` lists transient delegates, and a countdown moves between runs: both are checked above.
    # A config reply carries the request id, which moves whenever the panel asks one more thing.
    for st in all_states.values():
        if isinstance(st.get("cfg"), dict):
            st["cfg"].pop("id", None)
            st["cfg"].pop("extensions", None)
            if isinstance(st["cfg"].get("ui"), dict):
                st["cfg"]["ui"].pop("panel_background", None)
    clean = lambda v: re.sub(r"\|\d+:\d\d$", "|T", v) if isinstance(v, str) else v
    return {k: {f: ([clean(x) for x in v] if f == "desk" else v) for f, v in st.items() if f not in volatile} for k, st in all_states.items()}
if "--golden" in sys.argv:
    path = pathlib.Path(sys.argv[sys.argv.index("--golden") + 1])
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(steady(states), indent=1, sort_keys=True) + "\n")
    print(f"recorded {len(states)} states in {path}")
    sys.exit(0)
noise = [l for l in out.splitlines() if "HARNESS" not in l and not re.search(r"Cannot open: file:///tmp/katniss-panel-mock|undefined member", l)]

checks = [
    ("strong app match is row 0 and selected", lambda s: s["fire"]["selection"] == "app:firefox" and s["fire"]["rows"][:2] == ["hdr:apps", "app:firefox"]),
    ("weak app match follows the files", lambda s: s["notes"]["rows"] == ["hdr:documents", "b64:L3RtcC9ub3Rlc/8udHh0", "hdr:apps", "app:obsidian"] and s["notes"]["type"] == "row"),
    ("calculator card is selected", lambda s: s["calc"]["selection"] == "calc:" and s["calc"]["calc"] == "152.4 cm"),
    ("↓ leaves the card only when there is a row", lambda s: s["calc-down"]["selection"] == "calc:"),
    ("a kind tab drops the launcher sources", lambda s: s["doc-tab"]["calc"] is None and not any(r.startswith("app:") for r in s["doc-tab"]["rows"])),
    ("clipboard view: pinned first, first item selected", lambda s: s["clip"]["view"] == "clipboard" and s["clip"]["rows"][:2] == ["hdr:pinned", "clip:808"] and s["clip"]["selection"] == "clip:808"),
    ("↓ skips headers", lambda s: s["color"]["selection"] == "clip:810"),
    ("app actions: open, desktop actions, pin, hide", lambda s: s["app-actions"]["actions"] == ["open", "action:new-window", "action:new-private-window", "pin", "hide"]),
    ("clip actions for a color", lambda s: s["clip-actions"]["actions"] == ["paste", "copy", "pin", "delete", "clear", "pause"]),
    ("Images chip: a grid without headers", lambda s: s["images"]["grid"] is True and s["images"]["rows"] == ["clip:808"] and s["images"]["selection"] == "clip:808"),
    ("Links chip filters", lambda s: s["links"]["rows"] == ["clip:811"] and s["links"]["selection"] == "clip:811"),
    ("opening again returns to search", lambda s: s["back"]["view"] == "search"),
    ("'clip' puts the Clipboard History command first and selects it", lambda s: s["cmd"]["rows"][:2] == ["hdr:commands", "cmd:clipboard"] and s["cmd"]["selection"] == "cmd:clipboard"),
    ("Enter on it opens the history inside the panel", lambda s: s["cmd-open"]["view"] == "clipboard" and s["cmd-open"]["fromSearch"] is True and s["cmd-open"]["selection"] == "clip:808"),
    ("Back returns to the search, query and selection restored", lambda s: s["cmd-back"]["view"] == "search" and s["cmd-back"]["query"] == "clip" and s["cmd-back"]["selection"] == "cmd:clipboard"),
    ("the search list draws file rows", lambda s: "notes\ufffd.txt" in s["drawn-files"]["drawn"]),
    ("after the switch the clipboard list draws clips, never files", lambda s: s["drawn-clips"]["drawn"][:2] == ["Screenshot 1920×1200", "Refund policy: items may be returned within 30 days"] and not any("notes" in d for d in s["drawn-clips"]["drawn"])),
    ("reopened within 90 s: the clipboard view, its selection kept", lambda s: s["pop-clip-kept"]["view"] == "clipboard" and s["pop-clip-kept"]["selection"] == s["pop-clip-before"]["selection"] and s["pop-clip-before"]["selection"] != "clip:808"),
    ("reopened within 90 s: the search and its selection kept", lambda s: s["pop-search-kept"]["view"] == "search" and s["pop-search-kept"]["query"] == "fire" and s["pop-search-kept"]["selection"] == "app:firefox"),
    ("'code:' picks the Code tab", lambda s: s["code-on"]["tab"] == "code" and s["code-on"]["codeMode"] is True),
    ("Esc clears the query first, staying on Code", lambda s: s["code-esc1"]["query"] == "" and s["code-esc1"]["tab"] == "code"),
    ("Esc again returns to All", lambda s: s["code-esc2"]["tab"] == "all" and s["code-esc2"]["codeMode"] is False),
    ("Esc closes; reopening soon is All, not Code", lambda s: s["code-reopen"]["tab"] == "all" and s["code-reopen"]["codeMode"] is False),
    ("reopened after 90 s: a blank search (Home)", lambda s: s["popped"]["view"] == "search" and s["popped"]["query"] == "" and s["popped"]["phase"] == "home"),
    ("the summon payload opens the clipboard view", lambda s: s["bar-summon"]["view"] == "clipboard" and s["bar-summon"]["selection"] == "clip:808"),
    ("'settings' finds the Katniss Settings command", lambda s: s["set-cmd"]["selection"] == "cmd:settings"),
    ("Enter on it opens Settings: every section, the shortcut first", lambda s: s["set-open"]["view"] == "settings" and s["set-open"]["selection"] == "set:hotkey" and "hdr:Index & Storage" in s["set-open"]["rows"]),
    ("Enter on a switch flips it from the list", lambda s: s["set-batt"]["setting"] == "battery" and s["set-batt"]["cfg"]["index_on_battery"] is True and not s["set-batt"]["detailFocus"]),
    ("← on a choice steps it down", lambda s: s["set-pop"]["cfg"]["ui"]["pop_to_root_seconds"] == 60 and s["set-pop"]["cfg"]["ui"]["reduce_motion"] is False),
    ("Enter on a folder list hands the keys to the pane", lambda s: s["set-pane"]["detailFocus"] is True and s["set-pane"]["items"][0] == "entry:~/Desktop" and s["set-pane"]["items"][-1] == "add"),
    ("⌫ once only arms; twice removes the folder", lambda s: "~/Desktop" in s["set-armed"]["cfg"]["roots"] and "~/Desktop" not in s["set-removed"]["cfg"]["roots"]),
    ("Esc from Settings goes back to the search it came from", lambda s: s["set-back"]["view"] == "search" and s["set-back"]["query"] == "settings"),
    ("Lock Keyboard lists the durations", lambda s: s["lock-open"]["view"] == "keylock" and s["lock-open"]["rows"][:3] == ["lock:15", "lock:30", "lock:60"] and s["lock-open"]["selection"] == "lock:15"),
    ("a typed duration is offered and selected", lambda s: s["lock-typed"]["rows"] == ["lock:180"] and s["lock-typed"]["selection"] == "lock:180"),
    ("Esc from Lock Keyboard goes back", lambda s: s["lock-back"]["view"] == "search"),
    ("'night' finds Toggle Night Light with its state", lambda s: s["sys-night"]["selection"] == "cmd:sys:night-light" and s["sys-night"]["accessory"] == "Off"),
    ("↵ on Shut Down only arms it", lambda s: s["sys-armed"]["selection"] == "cmd:sys:shut-down" and s["sys-armed"]["armed"] == "cmd:sys:shut-down" and s["sys-armed"]["opened"] is True),
    ("↵ again runs it and closes the panel", lambda s: s["sys-ran"]["opened"] is False and s["sys-ran"]["armed"] == ""),
    ("'25m tea' offers Start Timer first", lambda s: s["main-timer"]["rows"][:2] == ["hdr:commands", "cmd:timer-start"] and s["main-timer"]["selection"] == "cmd:timer-start"),
    ("a snippet keyword puts that snippet first", lambda s: s["main-snippet"]["rows"][:2] == ["hdr:snippets", "snip:1"] and s["main-snippet"]["selection"] == "snip:1"),
    ("Timer: presets, then the running and paused timers", lambda s: s["timers"]["view"] == "timers" and s["timers"]["desk"][0].startswith("tnew:1|") and "timer:1|Tea|" in "".join(s["timers"]["desk"]) and any(r.startswith("timer:2|Stretch|") for r in s["timers"]["desk"])),
    ("a typed '10 tea' is offered and selected", lambda s: s["timer-typed"]["selection"] == "tnew:typed" and s["timer-typed"]["title"] == "Start 10:00 · tea"),
    ("Esc from Timer goes back", lambda s: s["timers-back"]["view"] == "search"),
    ("Process Monitor: grouped by app, the busiest first", lambda s: s["procs"]["view"] == "procs" and s["procs"]["rows"][0] == "app:app-ghostty-surface-transient-9.scope"),
    ("Tab sorts by GPU: the worker first", lambda s: s["procs-gpu"]["procSort"] == "gpu" and s["procs-gpu"]["rows"][0] == "app:katniss-paneld.service"),
    ("↵ once arms End", lambda s: s["procs-armed"]["procArmed"] == "app:app-ghostty-surface-transient-9.scope"),
    ("↵ twice ends it: gone from the list", lambda s: "app:app-ghostty-surface-transient-9.scope" not in s["procs-killed"]["rows"] and s["procs-killed"]["procArmed"] == ""),
    ("Esc from Process Monitor goes back", lambda s: s["procs-back"]["view"] == "search"),
    ("Snippets lists the five", lambda s: s["snippets"]["view"] == "snippets" and len(s["snippets"]["rows"]) == 5),
    ("↵ on a snippet with a blank asks for it", lambda s: s["snippet-args"]["selection"] == "snip:3" and s["snippet-args"]["snippetEditing"] is True and s["snippet-args"]["opened"] is True),
    ("Create Snippet opens the form", lambda s: s["snippet-new"]["view"] == "snippet-edit"),
    ("saving lands in Snippets with the new one", lambda s: s["snippet-saved"]["view"] == "snippets" and len(s["snippet-saved"]["rows"]) == 6),
    ("Omarchy Commands: summary scripts, not hidden or arg-only ones", lambda s: [r.split("|")[0] for r in s["omarchy"]["desk"]] == ["omarchy:omarchy-theme-bg-next", "omarchy:omarchy-toggle-idle", "omarchy:omarchy-update"] and s["omarchy"]["desk"][2].endswith("|Terminal")),
    ("Pick Theme marks the current one", lambda s: len(s["themes"]["rows"]) == 4 and "theme:Tokyo Night|Tokyo Night|Current" in s["themes"]["desk"]),
    ("'install' leads with Omarchy's Install submenu", lambda s: s["menu-main"]["rows"][:2] == ["hdr:commands", "cmd:menu:install"] and s["menu-main"]["selection"] == "cmd:menu:install"),
    ("↵ opens the menu there: Install's rows", lambda s: s["menu-install"]["view"] == "menu" and s["menu-install"]["menuNode"] == "install" and [r.split("|")[0] for r in s["menu-install"]["desk"]] == ["menu:install.package", "menu:install.aur", "menu:install.browser"]),
    ("↵ on a submenu goes one level down", lambda s: s["menu-browser"]["menuNode"] == "install.browser" and s["menu-browser"]["desk"] == ["menu:install.browser.firefox|Firefox|"]),
    ("Esc goes back up a level", lambda s: s["menu-up"]["view"] == "menu" and s["menu-up"]["menuNode"] == "install"),
    ("typing searches the whole menu, with the path", lambda s: s["menu-search"]["desk"][0] == "menu:install.aur|AUR|" and s["menu-search"]["selection"] == "menu:install.aur"),
    ("Esc from Install reaches the top, apps left out", lambda s: s["menu-top"]["menuNode"] == "root" and s["menu-top"]["desk"][0].startswith("menu:style|") and not any(r.startswith("menu:apps|") for r in s["menu-top"]["desk"])),
    ("Esc at the top goes back to the search", lambda s: s["menu-back"]["view"] == "search"),
    ("a menu row a system command covers shows once", lambda s: "cmd:sys:lock-screen" in s["menu-dup"]["rows"] and "cmd:menu:system.lock" not in s["menu-dup"]["rows"]),
    ("an action is offered in the main list, never leading", lambda s: "cmd:menu:install.aur" in s["menu-aur"]["rows"]),
    ("Omarchy Menu opens the top", lambda s: s["menu-cmd"]["view"] == "menu" and s["menu-cmd"]["menuNode"] == "root"),
    ("↵ on an action runs it and closes", lambda s: s["menu-ran"]["opened"] is False),
    ("↵ waits for a late apps answer, then launches it", lambda s: s["slow-enter"]["opened"] is False and s["slow-enter"]["lastOpened"] == "app:firefox"),
    ("a directly summoned view opens", lambda s: s["direct-clip"]["view"] == "clipboard"),
    ("Super+D after a direct summon: the main search, blank", lambda s: s["direct-then-super"]["view"] == "search" and s["direct-then-super"]["query"] == "" and s["direct-then-super"]["phase"] == "home"),
    ("the same direct summon within 90 s: that view again", lambda s: s["direct-again"]["view"] == "settings"),
    ("…and Super+D still lands on search", lambda s: s["direct-again-super"]["view"] == "search"),
    ("Home: Pinned, Running, Recent; the first pin selected", lambda s: s["home"]["phase"] == "home" and s["home"]["rows"][:3] == ["hdr:pinned", "app:firefox", "cmd:clipboard"] and "hdr:running" in s["home"]["rows"] and "hdr:recent" in s["home"]["rows"] and s["home"]["selection"] == "app:firefox"),
    ("Home: Recent leaves out pinned apps", lambda s: s["home"]["rows"].count("app:firefox") == 1),
    ("Home: ↵ on an empty field launches the first pin", lambda s: s["home-enter"]["lastOpened"] == "app:firefox" and s["home-enter"]["opened"] is False),
    ("Home: Pin to Home adds it last", lambda s: s["home-pinned"]["rows"][:4] == ["hdr:pinned", "app:firefox", "cmd:clipboard", "app:Slack"]),
    ("Home: Ctrl+Shift+↑ moves a pin up", lambda s: s["home-moved"]["rows"][:4] == ["hdr:pinned", "app:firefox", "app:Slack", "cmd:clipboard"]),
    ("short launch text: the app first, 3 files, then Show all", lambda s: s["short"]["rows"][:2] == ["hdr:apps", "app:Slack"] and s["short"]["rows"][-5:] == ["hdr:files", "/tmp/slack-export-1.pdf", "/tmp/slack-export-2.pdf", "/tmp/slack-export-3.pdf", "\u0000more-files"] and s["short"]["selection"] == "app:Slack"),
    ("Show all lists every file", lambda s: "/tmp/slack-export-5.pdf" in s["short-all"]["rows"] and "\u0000more-files" not in s["short-all"]["rows"]),
    ("a new text caps again", lambda s: "\u0000more-files" in s["short-again"]["rows"]),
    ("Save as snippet opens the editor on top of the clipboard", lambda s: s["nav-edit"]["view"] == "snippet-edit"),
    ("Esc from that editor returns to the clipboard, then the search", lambda s: s["nav-edit-back"]["view"] == "clipboard" and s["nav-clip-back"]["view"] == "search"),
    ("Ctrl+Shift+N creates a snippet from an empty Snippets list; Ctrl+N alone does not", lambda s: s["nav-none"]["rows"] == [] and s["nav-ctrl-n-plain"]["view"] == "snippets" and s["nav-ctrl-n"]["view"] == "snippet-edit" and s["nav-ctrl-n-back"]["view"] == "snippets"),
    ("an extension's command is in the main list and its source is known", lambda s: "demo:connected" in s["x-connected"]["exts"] and "cmd:ext:demo:todos" in s["x-command"]["rows"]),
    ("a prefix makes the field that source's, with only its rows", lambda s: s["x-prefix"]["phase"] == "ext" and s["x-prefix"]["crumb"] == "Echo" and s["x-prefix"]["placeholder"] == "Say something" and s["x-prefix"]["rows"] == ["hdr:x:demo:echo", "x:demo:e1", "x:demo:e2"]),
    ("p14: the view opens on its default chip with counts on the chips", lambda s: s["p14-open"]["filter"] == "open" and s["p14-open"]["counts"] == {"open": 7, "waiting": 1, "done": 12, "suggested": 84}),
    ("p14: group headers count their rows and Overdue is drawn in warn", lambda s: s["p14-open"]["headers"] == ["Overdue:2:warn", "Today:2:", "This week:2:", "No date:1:"]),
    ("p14: a row carries several chips and the circle glyph", lambda s: s["p14-row"]["accessories"] == ["AD-1479:blue", "Today:accent"] and s["p14-row"]["glyph"] == "circle"),
    ("p14: a properties block comes with the preview", lambda s: s["p14-row"]["preview"] == "markdown" and s["p14-row"]["previewTitle"] == "Review PR 1479 blockers" and "Jira=AD-1479" in s["p14-row"]["properties"]),
    ("p14: Ctrl+K shows the number keys", lambda s: "snooze-tomorrow:ctrl 1" in s["p14-actions"]["actions"] and "snooze-week:ctrl 2" in s["p14-actions"]["actions"]),
    ("p14: Done raises a toast with Undo on Ctrl+Z", lambda s: s["p14-toast"]["toast"] == "Marked done" and s["p14-toast"]["toastAction"] == "undo" and s["p14-toast"]["toastKeys"] == "ctrl+z"),
    ("p14: Edit from the actions leaves the form showing (one preview pane asks, not two)", lambda s: s["p14c-before"]["preview"] == "markdown" and s["p14c-after"]["preview"] == "form"),
    ("p14: the New row shows the form, and ↵ steps into it; the action bar's primary is the form's submit throughout", lambda s: s["p14-form"]["preview"] == "form" and s["p14-form"]["formFocus"] is False and s["p14-form"]["footer"][0] == "↵ Add todo" and s["p14-form-in"]["formFocus"] is True and s["p14-form-in"]["footer"][0] == "↵ Add todo"),
    ("p14: the date field opens a calendar on the day the words mean", lambda s: s["p14-picker"]["picker"] == "due" and s["p14-picker"]["pickerDay"] == (__import__("datetime").date.today() + __import__("datetime").timedelta(days=(4 - __import__("datetime").date.today().weekday()) % 7 or 7)).isoformat()),
    ("17.E: a form draws the preview's title and description above its fields", lambda s: s["p17e-form"]["title"] == "Edit AD-2320" and s["p17e-form"]["description"] == "Nothing goes to Jira until you press ↵ on the change."),
    ("17.E: a choice of five is a segmented control showing the current value selected", lambda s: (lambda f: f["mode"] == "segmented" and f["shown"] == "Medium" and f["options"] == ["Highest", "High", "Medium", "Low", "Lowest"])(s["p17e-form"]["fields"][2])),
    ("17.E: more is a dropdown showing the current value; a repeated label is drawn once; it opens on its list", lambda s: (lambda f, d: f["mode"] == "dropdown" and f["shown"] == "In Progress" and f["options"].count("In Progress") == 1 and len(f["options"]) == 6 and d["popover"] is True and d["focused"] is True)(s["p17e-form"]["fields"][1], s["p17e-dd"]["fields"][1])),
    ("17.E: number, duration, date, tags and toggle fields draw their values; a date says what it understood; optional is said", lambda s: [(f["id"], f["mode"], f["shown"], f["understood"], f["optional"]) for f in s["p17e-form"]["fields"][3:9]] == [("points", "number", "3", "", False), ("estimate", "duration", "16h", "", False), ("remaining", "duration", "12h", "", False), ("due", "date", "2026-11-27", "Fri 27 Nov", True), ("labels", "tags", "auth, web", "", True), ("notify", "toggle", True, "", False)] and s["p17e-form"]["fields"][9]["help"].startswith("Markdown is fine")),
    ("17.E: the action bar's primary is the form's submit label (and Actions), before and inside the form; the form draws no button", lambda s: s["p17e-list"]["footer"] == ["↵ Prepare the change", "ctrl K Actions"] and s["p17e-in"]["footer"] == ["↵ Prepare the change", "ctrl K Actions"] and s["p17e-in"]["formFocus"] is True and s["p17e-form"]["submit"] == "Prepare the change"),
    ("17.E: a field that can't be read stops the submit and says why under itself", lambda s: s["p17e-err"]["fields"][3]["error"] == "Not a number" and s["p17e-err"]["fields"][3]["focused"] is True and s["p17e-err-ui"]["toast"] == ""),
    ("17.E: ↵ with the form holding the keys sends typed values: numbers as numbers, durations as 1h 30m, toggles and tags", lambda s: s["p17e-sent"]["toast"].startswith("Prepared ") and (lambda v: v["points"] == 5 and v["estimate"] == "1h 30m" and v["remaining"] == "12h" and v["priority"] == "high" and v["status"] == "3" and v["notify"] is True and v["labels"] == ["auth", "web"] and v["due"] == "2026-11-27")(json.loads(s["p17e-sent"]["toast"][len("Prepared "):]))),
    ("the extension's view opens with its rows grouped", lambda s: s["x-view"]["view"] == "ext" and s["x-view"]["crumb"] == "Todos" and s["x-view"]["rows"] == ["xh:Open", "x:demo:t1", "x:demo:t2", "xh:Done", "x:demo:t3"] and s["x-view"]["status"] == "2 open" and s["x-view"]["selection"] == "x:demo:t1"),
    ("a chip filters in the extension", lambda s: s["x-chip-done"]["rows"] == ["xh:Done", "x:demo:t3"] and s["x-chip-done"]["filter"] == "done"),
    ("typing in the view goes to the extension", lambda s: s["x-filter"]["rows"] == ["xh:Open", "x:demo:t2"]),
    ("Ctrl+K lists the row's actions", lambda s: s["x-actions"]["actions"] == ["done", "snooze"]),
    ("↵ runs the first action: the row moves to Done", lambda s: s["x-done"]["status"] == "1 open" and s["x-done"]["rows"] == ["xh:Open", "x:demo:t2", "xh:Done", "x:demo:t1", "x:demo:t3"]),
    ("a markdown preview arrives for the selection", lambda s: s["x-view"]["preview"] == "markdown"),
    ("a text preview streams and finishes", lambda s: s["x-filter"]["preview"] == "text" and "Friday." in s["x-filter"]["stream"] and s["x-filter"]["streaming"] is False),
    ("the first row opens a form", lambda s: s["x-form"]["selection"] == "x:demo:new" and s["x-form"]["preview"] == "form"),
    ("submitting the form saves: and a toast", lambda s: s["x-saved"]["toast"] == "Saved Write tests"),
    ("Esc leaves the extension's view", lambda s: s["x-back"]["view"] == "search"),
    ("Panel Background: solid 0.98, clear 0.80, frosted 0.94", lambda s: (s["x-solid"]["panelAlpha"], s["x-clear"]["panelAlpha"], s["x-frosted"]["panelAlpha"]) == (0.98, 0.8, 0.94)),
    ("Ctrl+G keeps the process selected under the other grouping, and back", lambda s: s["grp-before"]["title"] == s["grp-after"]["title"] == s["grp-back"]["title"] and s["grp-after"]["selection"] != s["grp-before"]["selection"] and s["grp-back"]["selection"] == s["grp-before"]["selection"] and bool(s["grp-before"]["title"])),
    ("a click selects the row under the pointer and doesn't run it", lambda s: s["click"]["after"] != s["click"]["before"] and s["click"]["opened"] is True and s["click"]["after"] != ""),
    ("a double click runs it and closes the panel", lambda s: s["dblclick"]["opened"] is False and s["dblclick"]["lastOpened"] == s["dblclick"]["picked"]),
    ("a click outside the card closes the panel", lambda s: s["outside"]["opened"] is False),
    ("Extensions lists the demo as connected", lambda s: s["x-list"]["view"] == "extensions" and s["x-list"]["desk"] == ["extn:demo|Demo 0.1|Connected"]),
    ("↵ turns it off: the daemon drops it", lambda s: s["x-off"]["desk"] == ["extn:demo|Demo 0.1|Off"] and s["x-off"]["exts"] == ["demo:disabled"]),
    ("17.B: Ctrl+K opens the actions, and Esc closes them before it touches the query or the view", lambda s: s["ds-actions"]["actionsOpen"] is True and s["ds-actions-esc"]["actionsOpen"] is False and s["ds-actions-esc"]["view"] == "ext" and s["ds-actions-esc"]["filter"] == s["ds-row"]["filter"]),
    ("17.B: an action with confirm asks first; Esc cancels and nothing runs", lambda s: s["ds-sheet"]["sheet"] is True and "Forget" in s["ds-sheet"]["sheetTitle"] and s["ds-sheet-esc"]["sheet"] is False and "x:demo:t2" in s["ds-sheet-esc"]["rows"]),
    ("17.B: its key asks too, and confirming runs it (the row goes, a success toast says so)", lambda s: s["ds-sheet-key"]["sheet"] is True and s["ds-forgot"]["sheet"] is False and "x:demo:t2" not in s["ds-forgot"]["rows"] and s["ds-forgot"]["toast"] == "Forgot it" and s["ds-forgot"]["toastStyle"] == "success"),
    ("17.B: an empty chip says why with its own text", lambda s: s["ds-later"]["rows"] == [] and s["ds-later"]["empty"] == "Nothing for later"),
    ("17.B: Ctrl+K with nothing selected opens nothing", lambda s: s["ds-later-actions"]["actionsOpen"] is False),
    ("17.G: hello advertises ext-ui-3", lambda s: "ext-ui-3" in s["g-caps"]["caps"]),
    ("17.G: a row action's push opens a detail view on top, no round trip", lambda s: s["g-meeting"]["crumb"] == "Meeting" and s["g-meeting"]["layout"] == "detail" and s["g-meeting"]["depth"] == 1 and s["g-meeting"]["back"] == "Back" and s["g-meeting"]["title"].startswith("Orbit")),
    ("17.G: Esc pops back to the same row", lambda s: s["g-back1"]["crumb"] == "Calls" and s["g-back1"]["depth"] == 0 and s["g-back1"]["selection"] == "x:katniss:m1" and s["g-calls"]["selection"] == "x:katniss:m1"),
    ("17.G: ext_push from the extension pushes too, and pops back to its row", lambda s: s["g-pushed2"]["title"] == "Weekly sync" and s["g-pushed2"]["depth"] == 1 and s["g-back2"]["crumb"] == "Calls" and s["g-back2"]["selection"] == "x:katniss:m2"),
    ("17.G: a detail view is drawn full width (no list, card 808, content 624, padding 20 x 28), the field live", lambda s: s["g-meeting"]["listShown"] is False and s["g-meeting"]["cardWidth"] >= 800 and s["g-meeting"]["contentWidth"] == 624 and s["g-meeting"]["padX"] == 28 and s["g-meeting"]["padY"] == 20 and s["g-meeting"]["fieldShown"] is True and s["g-meeting"]["blocks"][-1] == "transcript"),
    ("17.G: typing filters the transcript (hits drawn) and the status says so", lambda s: s["g-filter"]["query"] == "royalty" and s["g-filter"]["hits"] == 2 and s["g-filter"]["status"] == "2 matches in the transcript" and s["g-meeting"]["hits"] == 0),
    ("17.G: ↵ with text runs the enter action with the query", lambda s: s["g-enter-query"]["toast"] == "Opening in Obsidian at \u201croyalty\u201d"),
    ("17.G: a toast with the same id replaces the visible one in place", lambda s: s["g-toast1"]["toast"] == "Sharing the notes\u2026" and s["g-toast1"]["toastStyle"] == "progress" and s["g-toast2"]["toast"] == "Shared the notes" and s["g-toast2"]["toastStyle"] == "success" and s["g-toast2"]["toastId"] == "share" and s["g-toast2"]["toastInPlace"] is True),
    ("17.G: an answer thinks first (spinner and status), the question above it", lambda s: s["g-ask-mid"]["thinking"]["phase"] == "active" and s["g-ask-mid"]["streaming"] is True and s["g-ask-mid"]["question"] == "Which payment providers do we use?"),
    ("17.G: stream parts drawn: text, 3 sources, 2 suggestions, citations; finish collapses the status", lambda s: s["g-ask-done"]["thinking"] == {"phase": "done", "text": "Read 12 notes in 2.1 s"} and s["g-ask-done"]["streaming"] is False and s["g-ask-done"]["stops"] == {"cite": 4, "source": 3, "suggest": 2} and s["g-ask-done"]["status"] == "Answered in 2.1 s \u00b7 3 sources \u00b7 sonnet" and s["g-ask-done"]["footer"][0] == "\u21b5 Follow up"),
    ("17.G: Ctrl+2 opens source 2", lambda s: s["g-ctrl2"]["toast"] == "Opened source 2: Subscription method picker"),
    ("17.G: → enters the reading zone; Esc gives the keys back", lambda s: s["g-read"]["reading"] is True and s["g-read-esc"]["reading"] is False and s["g-read-esc"]["crumb"] == "Meeting"),
    ("17.G: Tab walks citations, then sources; ↵ opens the focused source", lambda s: s["g-tab1"]["stop"] == "cite:cite:1" and s["g-tab6"]["stop"] == "source:2" and s["g-tab7"]["stop"] == "source:3" and s["g-tab-enter"]["toast"] == "Opened source 3: Play Billing sync and refunds"),
    ("17.G: Ctrl+A then Ctrl+C copies the whole detail as plain text", lambda s: s["g-copy"]["allSelected"] is True and s["g-copy"]["copied"].startswith("Which payment providers do we use?\n\nYou use Stripe,") and "[1] Paygate provider with webhooks and refunds \u00b7 PR \u00b7 25 Aug" in s["g-copy"]["copied"]),
    ("17.G: a typed character leaves the reading zone into the query", lambda s: s["g-typed"]["reading"] is False and s["g-typed"]["query"] == "w"),
    ("17.G: a follow-up draws the earlier turn above (blocks_before, a folded mail) and clears the field", lambda s: s["g-followup"]["question"] == "And PayCo?" and s["g-followup"]["before"] == ["turn", "paragraph", "mail:collapsed"] and s["g-followup"]["query"] == "" and s["g-followup"]["streaming"] is False),
    ("17.G: an ext_push without a session pushes onto the view on screen; Esc returns", lambda s: s["g-sessionless"]["crumb"] == "Meeting" and s["g-sessionless"]["depth"] == 1 and s["g-sessionless-back"]["crumb"] == "Ask Katniss" and s["g-sessionless-back"]["question"] == "And PayCo?"),
    ("17.G: a page form shows a readonly value and a disabled field", lambda s: s["g-form"]["formPage"] is True and s["g-form"]["form"]["fields"][0]["mode"] == "readonly" and s["g-form"]["form"]["fields"][0]["shown"].startswith("Orbit") and s["g-form"]["form"]["fields"][1]["disabled"] is True and s["g-form"]["footer"] == ["\u21b5 Save note", "esc Back"]),
    ("17.G: dirty_guard: leaving a changed form asks; Cancel stays, Discard pops to the row", lambda s: s["g-guard"]["sheet"] is True and s["g-guard"]["sheetTitle"] == "Discard your changes?" and s["g-guard"]["crumb"] == "Meeting note" and s["g-guard-cancel"]["sheet"] is False and s["g-guard-cancel"]["crumb"] == "Meeting note" and s["g-guard-ok"]["crumb"] == "Calls" and s["g-guard-ok"]["selection"] == "x:katniss:m3"),
    ("ext-ui-4: hello advertises ext-ui-4", lambda s: "ext-ui-4" in s["q-caps"]["caps"]),
    ("ext-ui-4: ext_view_state loading: the loading bar, a list skeleton instead of the empty state, its status", lambda s: s["q-loading"]["loading"] is True and s["q-loading"]["skeleton"] is True and s["q-loading"]["empty"] is False and s["q-loading"]["rows"] == [] and s["q-loading"]["status"] == "Reading the process list\u2026"),
    ("ext-ui-4: loading false ends both; the status ext_view_state sent replaces the view's", lambda s: s["q-loaded"]["loading"] is False and s["q-loaded"]["skeleton"] is False and s["q-loaded"]["status"] == "3 apps" and len(s["q-loaded"]["rows"]) == 3),
    ("ext-ui-4: the dropdown accessory sits in the query band with its value", lambda s: s["q-loaded"]["accessory"]["kind"] == "dropdown" and s["q-loaded"]["accessory"]["text"] == "Apps" and s["q-loaded"]["accessory"]["width"] > 0 and s["q-loaded"]["accessory"]["open"] is False),
    ("ext-ui-4: a click opens its menu (current value checked); a click on an option sends it and the extension answers", lambda s: s["q-dd-open"]["accessory"]["menu"] is True and s["q-dd-open"]["accessory"]["items"] == ["Apps*", "Processes"] and s["q-dd-mouse"]["accessory"]["open"] is False and s["q-dd-mouse"]["accessory"]["value"] == "procs" and s["q-dd-mouse"]["accessory"]["text"] == "Processes" and s["q-dd-mouse"]["toast"] == "Grouped by processes" and s["q-dd-mouse"]["status"] == "5 processes" and len(s["q-dd-mouse"]["rows"]) == 5),
    ("ext-ui-4: Ctrl+K lists it as \u201cGroup\u2026\u201d in its own group, after ↵ and above the copy action, the view's own actions after", lambda s: s["q-ctrlk"]["actions"] == ["show:Show details:\u21b5", "accessory:group:Group\u2026:", "copy-name:Copy the name:ctrl shift C", "refresh:Refresh:ctrl R", "bad-key:Try a key outside the pool:"]),
    ("ext-ui-4: choosing it opens the menu; a typed letter stays out of the query; ↑ ↵ pick from the keyboard", lambda s: s["q-dd-key-open"]["accessory"]["open"] is True and s["q-dd-key-open"]["actionsOpen"] is False and s["q-dd-typed"]["query"] == "" and s["q-dd-typed"]["accessory"]["open"] is True and s["q-dd-key"]["accessory"]["value"] == "apps" and s["q-dd-key"]["toast"] == "Grouped by apps" and s["q-dd-key"]["status"] == "3 apps"),
    ("ext-ui-4: Esc closes the open popover first (the view and query stay), by escapeStep and by the key", lambda s: s["q-esc-popover"]["accessory"]["open"] is False and s["q-esc-popover"]["view"] == "ext" and s["q-esc-popover"]["stack"] == 1 and s["q-esc-key"]["accessory"]["open"] is False and s["q-esc-key"]["view"] == "ext"),
    ("Esc in a view opened straight from the Island goes back to the launcher's home (the search, with its rows) and the next Esc closes", lambda s: s["q-home-open"]["view"] == "ext" and s["q-home-open"]["stack"] == 1 and s["q-home-back"]["view"] == "search" and s["q-home-back"]["stack"] == 0 and len(s["q-home-back"]["rows"]) > 0 and s["q-home-closed"]["opened"] is False),
    ("ext-ui-4: a view-level action runs from its key (Ctrl+R) with no row", lambda s: s["q-viewkey"]["toast"] == "Refreshed"),
    ("ext-ui-4: an ext_update with a key outside the pool comes back bad_key, naming the key and the view", lambda s: s["q-badkey"]["toast"].startswith("Refused: bad_key (view filters: action quit claims ctrl+q")),
    ("ext-ui-4: a date accessory shows its label; Ctrl+K \u201cPick a day\u2026\u201d opens the calendar on today", lambda s: s["q-days"]["accessory"]["kind"] == "date" and s["q-days"]["accessory"]["text"] == "Pick a day" and s["q-days"]["empty"] is True and s["q-cal-open"]["accessory"]["calendar"] is True and s["q-cal-open"]["accessory"]["cursor"] == __import__("datetime").date.today().isoformat()),
    ("ext-ui-4: ← ↵ picks yesterday: sent as YYYY-MM-DD, drawn as a short day, the status from ext_view_state", lambda s: (lambda y: s["q-day-picked"]["accessory"]["value"] == y.isoformat() and s["q-day-picked"]["toast"] == "Day " + y.isoformat() and s["q-day-picked"]["status"] == "Meetings on " + y.isoformat() and s["q-day-picked"]["rows"] == ["x:demo:d1", "x:demo:d2"] and s["q-day-picked"]["accessory"]["text"] == y.strftime("%a ") + str(y.day) + y.strftime(" %b"))(__import__("datetime").date.today() - __import__("datetime").timedelta(days=1))),
    ("ext-ui-4: X clears the date: null is sent, status null restores the view's own", lambda s: s["q-day-cleared"]["accessory"]["value"] is None and s["q-day-cleared"]["toast"] == "Day cleared" and s["q-day-cleared"]["status"] == "" and s["q-day-cleared"]["rows"] == []),
    ("ext-ui-4: a global source's hit is in the main search", lambda s: "x:demo:g1" in s["q-search"]["rows"] and s["q-search-sel"]["selection"] == "x:demo:g1"),
    ("ext-ui-4: ↵ on it pushes its view (primary action's push): a grid of tiles with a status accessory", lambda s: s["q-grid"]["view"] == "ext" and s["q-grid"]["crumb"] == "Screenshots" and s["q-grid"]["layout"] == "grid" and s["q-grid"]["stack"] == 1 and s["q-grid"]["grid"]["cols"] == 4 and s["q-grid"]["grid"]["count"] == 7 and s["q-grid"]["selection"] == "x:demo:s1" and s["q-grid"]["accessory"]["kind"] == "status" and s["q-grid"]["accessory"]["text"] == "7 screenshots"),
    ("ext-ui-4: the status accessory is not an action", lambda s: s["q-grid"]["actions"] == []),
    ("ext-ui-4: grid arrows move in 2D: → a tile, ↓ a row of four, ← a tile, ↑ a row", lambda s: (s["q-g-right"]["selection"], s["q-g-down"]["selection"], s["q-g-left"]["selection"], s["q-g-up"]["selection"]) == ("x:demo:s2", "x:demo:s6", "x:demo:s5", "x:demo:s1")),
    ("ext-ui-4: a click selects a tile; ↵ runs its primary action", lambda s: s["q-g-click"]["selection"] == "x:demo:s3" and s["q-g-enter"]["toast"] == "Opened s3"),
    ("ext-ui-4: Ctrl+→ opens the tile's detail beside a 3-column grid, in reading focus; Esc closes it", lambda s: s["q-g-detail"]["grid"]["detail"] is True and s["q-g-detail"]["grid"]["cols"] == 3 and s["q-g-detail"]["reading"] is True and s["q-g-detail"]["previewTitle"] == "Screenshot 3" and s["q-g-detail-closed"]["grid"]["detail"] is False and s["q-g-detail-closed"]["grid"]["cols"] == 4 and s["q-g-detail-closed"]["reading"] is False),
    ("ext-ui-4: Esc returns to the search with its query and the hit selected", lambda s: s["q-back"]["view"] == "search" and s["q-back"]["query"] == "shots" and s["q-back"]["selection"] == "x:demo:g1" and s["q-back"]["stack"] == 0),
    ("ext-ui-4: ⌫ on the empty field does the same", lambda s: s["q-grid-again"]["layout"] == "grid" and s["q-back-bs"]["view"] == "search" and s["q-back-bs"]["query"] == "shots" and s["q-back-bs"]["selection"] == "x:demo:g1"),
    ("badge: a code pass reads \"Indexing code 25%\" from katniss-paneld's cumulative numbers", lambda s: s["badge-code"]["badge"] == "Indexing code 25%"),
    ("badge: the main index's pass comes first", lambda s: s["badge-main-first"]["badge"] == "Indexing 25%"),
    ("badge: a sync that found nothing, a finished pass and idle show nothing (no 0 % flash)", lambda s: (s["badge-sync-only"]["badge"], s["badge-code-done"]["badge"], s["badge-idle"]["badge"]) == ("", "", "")),
    ("the island holds the seeded timers", lambda s: s["island-state"]["island"] == ["timer:1", "timer:2"] and s["island-state"]["opened"] is True),
]
failed = 0
if "--compare" in sys.argv:
    want = json.loads(pathlib.Path(sys.argv[sys.argv.index("--compare") + 1]).read_text())
    have = steady(states)
    for k in sorted(want):
        if want.get(k) != have.get(k):
            failed += 1
            diff = {f: (want.get(k, {}).get(f), have.get(k, {}).get(f)) for f in set(want.get(k, {})) | set(have.get(k, {})) if want.get(k, {}).get(f) != have.get(k, {}).get(f)}
            print("GOLDEN DIFF " + k + " " + json.dumps(diff))
# The design-system lint (scripts/ds-lint.py): no colour, font, duration or radius literals in the panel's QML.
_lint = subprocess.run([sys.executable, "-I", str(here.parent.parent / "scripts" / "ds-lint.py")], capture_output=True, text=True)
checks.append(("design system: no colour, font, duration or radius literals (scripts/ds-lint.py)" + ("" if _lint.returncode == 0 else "\n" + _lint.stdout.rstrip()),
               lambda s: _lint.returncode == 0))
for name, check in checks:
    try:
        ok = check(states)
    except KeyError as e:
        ok = False
        name += f" (no state {e})"
    print(("ok   " if ok else "FAIL ") + name)
    failed += not ok
if noise:
    print("QML warnings/errors:\n  " + "\n  ".join(noise))
    failed += 1
if failed:
    print(json.dumps(states, indent=1))
sys.exit(1 if failed else 0)
