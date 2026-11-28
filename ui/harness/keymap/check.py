#!/usr/bin/env python3
"""Phase 17.Q round 2: the keymap check (design system → Keyboard, "Verification"). Every view is driven through every
global key by real key events (QtTest) on the offscreen panel against `katniss-paneld --mock` and the demo extension
(tests/ext-demo/demo.py), and each key is checked against its documented meaning in the view it was pressed in (or a
documented "nothing" where it doesn't apply). Quick Look (its own window) runs in this folder's shell.
    python3 -I ui/harness/keymap/check.py [out-dir]        (build katniss-paneld first)
Also checked: no view offers an action on a key outside the global keys and the View keys pool; the reading zone's
Shift+arrows select across blocks; ↑↓ from a detail view's query walk a transcript's hits; no QML warnings."""
import json, os, pathlib, re, subprocess, sys, concurrent.futures

here = pathlib.Path(__file__).resolve().parent
harness = here.parent
repo = harness.parent.parent
outdir = pathlib.Path(sys.argv[1]) if len(sys.argv) > 1 else harness / "out" / "keymap"

CTRL, SHIFT = 0x04000000, 0x02000000
K = {"up": 0x01000013, "down": 0x01000015, "left": 0x01000012, "right": 0x01000014, "pageup": 0x01000016, "pagedown": 0x01000017,
     "home": 0x01000010, "end": 0x01000011, "enter": 0x01000004, "escape": 0x01000000, "tab": 0x01000001, "backtab": 0x01000002,
     "backspace": 0x01000003, "delete": 0x01000007, "space": 0x20, "comma": 0x2c, "1": 0x31,
     **{c: ord(c.upper()) for c in "kneczywpgr"}}
# The global keys (02-keyboard.md "Global keys"), as (name, key, modifiers).
GLOBAL = [("down", "down", 0), ("up", "up", 0), ("ctrl+n", "n", CTRL), ("ctrl+p", "p", CTRL), ("pagedown", "pagedown", 0),
          ("pageup", "pageup", 0), ("end", "end", 0), ("home", "home", 0), ("enter", "enter", 0), ("ctrl+enter", "enter", CTRL),
          ("shift+enter", "enter", SHIFT), ("ctrl+k", "k", CTRL), ("ctrl+1", "1", CTRL), ("tab", "tab", 0),
          ("shift+tab", "backtab", SHIFT), ("ctrl+e", "e", CTRL), ("ctrl+c", "c", CTRL), ("ctrl+shift+c", "c", CTRL | SHIFT),
          ("ctrl+delete", "delete", CTRL), ("ctrl+z", "z", CTRL), ("ctrl+y", "y", CTRL), ("ctrl+,", "comma", CTRL),
          ("right", "right", 0), ("ctrl+right", "right", CTRL), ("escape", "escape", 0), ("backspace", "backspace", 0),
          ("ctrl+w", "w", CTRL), ("space", "space", 0)]
KEYS = {n: (K[k], m) for n, k, m in GLOBAL}
POOL = ["ctrl+shift+n", "ctrl+d", "ctrl+t", "ctrl+l", "ctrl+r", "ctrl+s", "ctrl+shift+p", "ctrl+g", "ctrl+up", "ctrl+down"]
BINDABLE = set(["enter", "ctrl+enter", "shift+enter", "ctrl+e", "ctrl+c", "ctrl+shift+c", "ctrl+delete", "ctrl+z", "ctrl+y", ""]
               + ["ctrl+%d" % i for i in range(1, 10)] + POOL)


def fresh(*then):
    """A fresh panel (pop to root forgotten), then the view's own steps."""
    return [{"do": "close", "wait": 120}, {"do": "age", "seconds": 1000, "wait": 10}, {"do": "open", "wait": 350}, *then]


def cmd(cid, wait=800):
    return {"do": "command", "id": cid, "wait": wait}


# The views (02-keyboard.md "Every view is covered"): how to land in each, what its detail zone is (→ / Ctrl →),
# and which keys it must never get (↵ in Lock Keyboard would lock the real keyboard).
VIEWS = {
    "search": dict(setup=fresh({"do": "type", "text": "notes", "wait": 800}), detail=None),
    "home": dict(setup=fresh({"do": "type", "text": "", "wait": 800}), detail=None),
    "clipboard": dict(setup=fresh(cmd("clipboard")), detail=None),
    "snippets": dict(setup=fresh(cmd("snippets")), detail=None),
    "timers": dict(setup=fresh(cmd("timers")), detail=None),
    "procs": dict(setup=fresh(cmd("procs", 1600)), detail=None),
    "settings": dict(setup=fresh(cmd("settings")), detail="form"),
    "menu": dict(setup=fresh(cmd("menu")), detail=None),
    "themes": dict(setup=fresh(cmd("themes", 900)), detail=None),
    "keylock": dict(setup=fresh(cmd("lock-keyboard", 600)), detail=None, skip=["enter", "ctrl+enter", "shift+enter"]),
    "extensions": dict(setup=fresh(cmd("extensions")), detail=None),
    "ext-list": dict(setup=fresh(cmd("ext:demo:worklog", 1100)), detail="reading"),
    "ext-detail": dict(setup=fresh(cmd("ext:demo:notes", 1100)), detail="reading"),
    "ext-form": dict(setup=fresh(cmd("ext:demo:todos", 1000), {"do": "type", "text": "new", "wait": 1000},
                                 {"do": "key-enter", "wait": 500}), detail=None, form=True),
    "ext-grid": dict(setup=fresh({"do": "type", "text": "shots", "wait": 1300}, {"do": "call", "fn": "choose", "args": ["x:demo:g1", True], "wait": 200},
                                 {"do": "key-enter", "wait": 1300}), detail="grid"),
}
# Keys pressed one after another from one setup (each leaves the view where it was); every other key gets a fresh setup.
CHAIN = ["down", "up", "ctrl+n", "ctrl+p", "pagedown", "pageup", "end", "home", "space", "tab", "shift+tab", "ctrl+k", "ctrl+z"]


def press(what, name):
    k, m = KEYS[name]
    return {"do": "press", "what": what, "key": k, "mods": m, "wait": 220}


def script(view, cfg):
    s = list(cfg["setup"])
    for i, name in enumerate(CHAIN):
        s.append(press(f"km:{view}:{name}", name))
        if name == "space" and not cfg.get("form"):
            s.append({"do": "type", "text": "", "wait": 400})
            s += cfg["setup"][-1:] if view == "search" else []
        if name == "ctrl+k":
            s.append(press(f"km:{view}:ctrl+k-again", "ctrl+k"))
    for name in [n for n, _, _ in GLOBAL if n not in CHAIN]:
        if name in cfg.get("skip", []):
            continue
        s += cfg["setup"]
        s.append(press(f"km:{view}:{name}", name))
        # The reading / form zone: Esc gives the keys back to the query.
        if name in ("right", "ctrl+right") and cfg["detail"]:
            s.append(press(f"km:{view}:{name}-esc", "escape"))
    s.append({"do": "wait", "wait": 300})
    return s


# The extras: pool keys with their meaning, the reading zone's selection, transcript hits from the query, the
# no-scope state and a custom empty text (contract §7), and pictures of the tags eliding.
def extras():
    s = []
    # Pool keys: Ctrl+G groups the Process Monitor, Ctrl+Shift+N makes a snippet, Ctrl+R in Extensions, an unbound one.
    s += fresh(cmd("procs", 1600)) + [{"do": "press", "what": "pool:procs:ctrl+g", "key": K["g"], "mods": CTRL, "wait": 400}]
    s += fresh(cmd("snippets")) + [{"do": "press", "what": "pool:snippets:ctrl+shift+n", "key": K["n"], "mods": CTRL | SHIFT, "wait": 400}]
    s += fresh(cmd("ext:demo:worklog", 1100)) + [{"do": "press", "what": "pool:ext:ctrl+d", "key": ord("D"), "mods": CTRL, "wait": 300}]
    s += fresh(cmd("ext:demo:filters", 2200)) + [{"do": "press", "what": "pool:ext:ctrl+r", "key": K["r"], "mods": CTRL, "wait": 600}]
    # A detail view's query walks a transcript's hits with ↑↓ (and leaves the reading zone alone).
    s += fresh(cmd("ext:demo:notes", 1100), {"do": "type", "text": "keymap", "wait": 1200}, {"do": "logkeys", "what": "hits:start"})
    s += [press("hits:down1", "down"), {"do": "shot", "name": "detail-query-hits"}, press("hits:down2", "down"), press("hits:down3", "down"), press("hits:up", "up")]
    # Reading: Shift+↓ twice selects across lines/blocks from the top of what is on screen; Ctrl+C copies it.
    s += fresh(cmd("ext:demo:notes", 1100), {"do": "press", "what": "sel:read", "key": K["right"], "mods": 0, "wait": 250})
    s += [{"do": "press", "what": "sel:shift-down1", "key": K["down"], "mods": SHIFT, "wait": 200},
          {"do": "press", "what": "sel:shift-down2", "key": K["down"], "mods": SHIFT, "wait": 200}, {"do": "shot", "name": "reading-shift-select"},
          {"do": "press", "what": "sel:shift-right", "key": K["right"], "mods": SHIFT, "wait": 200},
          {"do": "press", "what": "sel:shift-up", "key": K["up"], "mods": SHIFT, "wait": 200},
          {"do": "press", "what": "sel:copy", "key": K["c"], "mods": CTRL, "wait": 250},
          {"do": "press", "what": "sel:esc", "key": K["escape"], "mods": 0, "wait": 250}]
    # Contract §7: a picked day selects no scope and shows the day's empty text; a scope tab brings both back.
    s += fresh(cmd("ext:demo:worklog", 1100), {"do": "logkeys", "what": "scope:start"}, {"do": "shot", "name": "tags"},
               {"do": "actions", "wait": 300}, {"do": "pick", "id": "accessory:logday", "wait": 300},
               {"do": "key", "key": K["left"], "mods": 0, "wait": 200}, {"do": "key", "key": K["enter"], "mods": 0, "wait": 1000},
               {"do": "logkeys", "what": "scope:none"}, {"do": "shot", "name": "no-scope-empty"})
    s += [press("scope:tab", "tab"), {"do": "wait", "wait": 900}, {"do": "logkeys", "what": "scope:back"}]
    return s


def run(name, steps):
    env = dict(os.environ, HARNESS_EXT=str(repo / "tests" / "ext-demo" / "demo.py"), HARNESS_TIMEOUT="600")
    r = subprocess.run([str(harness / "run.sh"), json.dumps(steps), str(outdir / name)], capture_output=True, text=True, env=env)
    return r.stdout


groups = [["search", "home", "clipboard", "snippets"], ["timers", "procs", "settings", "menu"],
          ["themes", "keylock", "ext-grid", "extensions"], ["ext-list", "ext-detail", "ext-form"]]
jobs = {f"g{i}": [{"do": "ready"}] + sum((script(v, VIEWS[v]) for v in g), []) for i, g in enumerate(groups)}
jobs["extras"] = [{"do": "ready"}] + extras()
outdir.mkdir(parents=True, exist_ok=True)
with concurrent.futures.ThreadPoolExecutor(max_workers=len(jobs)) as pool:
    outs = dict(zip(jobs, pool.map(lambda kv: run(*kv), jobs.items())))
out = "\n".join(outs.values())
# Quick Look: its own window, every global key.
look_env = dict(os.environ, KEYMAP_LOOK_KEYS=json.dumps([{"name": n, "key": KEYS[n][0], "mods": KEYS[n][1]} for n, _, _ in GLOBAL]
                                                     + [{"name": "left", "key": K["left"], "mods": 0}]),
                WAYLAND_DISPLAY="", QT_QPA_PLATFORM="offscreen:configfile=" + str(harness / "screens.json"))
look = subprocess.run(["timeout", "60", "quickshell", "-p", str(here)], capture_output=True, text=True, env=look_env)
out += "\n" + look.stdout + look.stderr

st = {}
for line in out.splitlines():
    m = re.search(r"HARNESS (\S+) (\{.*\})", line)
    if m:
        st[m.group(1)] = json.loads(m.group(2))
harmless = ("window masks", "QTestRootObject", "windowShown", "Totals:", "Config:", "PASS   :", "Start testing", "Finished testing",
            "********", "Cannot open: file:///tmp/katniss-panel-mock", "undefined member")
noise = [l for l in out.splitlines() if l.strip() and "HARNESS" not in l and not any(h in l for h in harmless)
         and re.search(r"ERROR|WARN|TypeError|ReferenceError|Error|FAIL", l)]


# ---- The documented meaning of each global key, from the state before (b) and after (a). ----
def moved(b, step):
    ids = b["ids"]
    if not ids:
        return b["selection"]
    i = ids.index(b["selection"]) if b["selection"] in ids else -1
    return ids[max(0, min(len(ids) - 1, i + step))]


def same_place(b, a):
    return a["opened"] and a["view"] == b["view"] and a["depth"] == b["depth"]


def nothing(b, a):
    return a["last"] in ("", "nothing") and same_place(b, a) and a["selection"] == b["selection"] and a["query"] == b["query"]


def expect(view, cfg, name, b, a):
    """(ok, what the key should have done)."""
    detail_layout = b["layout"] == "detail"
    form = cfg.get("form")
    if form and name not in ("ctrl+w", "ctrl+k", "escape", "tab", "shift+tab"):
        # A form has the keys: its fields take ↑↓, ↵ (submit), typing…; nothing global happens.
        return (a["opened"] and a["view"] == b["view"] and b["zone"] == "form"), "the form's own (a field has the keys)"
    step = b["rowStep"]
    if name in ("down", "up", "ctrl+n", "ctrl+p"):
        if detail_layout and name in ("down", "up"):
            return a["last"] in ("scroll", "hit") and same_place(b, a), "scrolls the detail (or walks the query's hits)"
        if detail_layout:
            return nothing(b, a), "nothing (a detail view has no rows)"
        d = step if name in ("down", "ctrl+n") else -step
        return a["selection"] == moved(b, d) and same_place(b, a), f"selection {'next' if d > 0 else 'previous'} row ({moved(b, d)})"
    if name in ("pagedown", "pageup"):
        if detail_layout:
            return a["last"] == "scroll" and a["scrollY"] != b["scrollY"] or a["last"] == "scroll", "scrolls the detail a page"
        d = step * b["pageRows"] * (1 if name == "pagedown" else -1)
        return a["selection"] == moved(b, d) and same_place(b, a), f"a page of rows ({moved(b, d)})"
    if name in ("home", "end"):
        if b["query"] or not b["ids"]:
            return a["selection"] == b["selection"] and same_place(b, a), "nothing for the list (the caret moves / no rows)"
        want = b["ids"][0 if name == "home" else -1]
        return a["selection"] == want, f"{'first' if name == 'home' else 'last'} row ({want})"
    if name == "space":
        typed = len(a["query"]) == len(b["query"]) + 1 and a["query"].count(" ") == b["query"].count(" ") + 1
        return typed and same_place(b, a), "types a space (never Quick Look)"
    if name in ("tab", "shift+tab"):
        if form:
            return a["zone"] == "form" and same_place(b, a), "next / previous field"
        sc = b["scopes"]
        if not sc:
            return a["last"] == "nothing" and a["scope"] == b["scope"] and same_place(b, a), "nothing (no scope tabs)"
        at = sc.index(b["scope"]) if b["scope"] in sc else (-1 if name == "tab" else 0)
        want = sc[(at + (1 if name == "tab" else -1)) % len(sc)]
        return a["scope"] == want and same_place(b, a), f"{'next' if name == 'tab' else 'previous'} scope tab ({want}, wraps)"
    if name == "ctrl+k":
        return a["actionsOpen"] == (b["actionCount"] > 0), "opens the action panel" if b["actionCount"] else "nothing (no actions)"
    if name == "ctrl+k-again":
        return not a["actionsOpen"] and same_place(b, a), "closes the action panel" if b["actionsOpen"] else "nothing"
    if name == "ctrl+1":
        if "ctrl+1" in b["actionKeys"]:
            return a["last"] == "numbered", "runs the selection's action 1"
        return nothing(b, a), "nothing (no numbered action)"
    if name in ("ctrl+e", "ctrl+shift+c"):
        meaning = {"ctrl+e": "edit", "ctrl+shift+c": "copy-link"}[name]
        if name in b["actionKeys"]:
            return a["last"] == meaning, f"runs the selection's {name} action ({meaning})"
        return nothing(b, a), f"nothing (nothing to {'edit' if name == 'ctrl+e' else 'link'})"
    if name == "ctrl+y":
        if view == "search" and b["selection"].startswith("b64:"):
            return a["last"] == "quick-look", "Quick Look the file"
        if "ctrl+y" in b["actionKeys"]:
            return a["last"] == "quick-look", "runs the selection's Ctrl+Y action"
        return nothing(b, a), "nothing (no file or image)"
    if name == "ctrl+z":
        return nothing(b, a), "nothing (no toast offers Undo)"
    if name == "ctrl+c":
        if b["selection"] or detail_layout:
            return a["last"] == "copy" and (a["opened"] or view == "clipboard"), "copies the selection's primary text"
        return nothing(b, a), "nothing (no selection)"
    if name == "ctrl+delete":
        return a["last"] == "remove", "removes the selection (or asks first, or nothing to remove)"
    if name == "enter":
        return a["last"] == "primary" and a["lastOpened"] == b["selection"], "the primary action"
    if name == "ctrl+enter":
        return a["last"] == "secondary", "the secondary action"
    if name == "shift+enter":
        return a["last"] == "tertiary", "the tertiary action (when there is one)"
    if name == "ctrl+,":
        return a["view"] == "settings" and a["opened"], "Agents and integrations"
    if name in ("right", "ctrl+right"):
        d = cfg["detail"]
        if name == "right" and b["rowStep"] > 1 and not b["query"] and d != "grid":
            return a["selection"] == moved(b, 1) and same_place(b, a), "the next tile (a grid's → on an empty query)"
        if d == "grid":
            if name == "right":
                return a["selection"] == moved(b, 1), "the next tile (a grid's → on an empty query)"
            return a["gridDetail"] is True and a["last"] == "detail", "opens the tile's detail beside the grid"
        if d and not (name == "right" and b["query"]):
            return a["zone"] == d and a["last"] == "detail", f"the detail takes the keys ({d})"
        return a["zone"] == "query" and a["selection"] == b["selection"] and same_place(b, a), "nothing (no detail to read)"
    if name in ("right-esc", "ctrl+right-esc"):
        if b["zone"] in ("reading", "form"):
            return a["zone"] == "query" and same_place(b, a), "Esc leaves the zone"
        if b["gridDetail"]:
            return not a["gridDetail"] and same_place(b, a), "Esc closes the grid's detail"
        return True, "(no zone to leave)"
    if name == "escape":
        if b["zone"] == "form":
            return a["zone"] == "query" and same_place(b, a), "leaves the form (keeps the draft)"
        if b["query"]:
            return a["query"] == "" and same_place(b, a), "clears the query"
        if b["scope"] != b["homeScope"] and b["scopes"]:
            return a["scope"] == b["homeScope"] and same_place(b, a), "back to the default scope"
        if b["depth"] > 0:
            return a["opened"] and (a["depth"] < b["depth"] or a["view"] != b["view"]), "pops the view"
        return not a["opened"], "closes Katniss"
    if name == "backspace":
        if b["query"]:
            return a["query"] == b["query"][:-1], "deletes a character"
        if b["depth"] > 0:
            return a["opened"] and (a["depth"] < b["depth"] or a["view"] != b["view"]) and a["last"] == "pop", "pops the view"
        return nothing(b, a), "nothing (a root view)"
    if name == "ctrl+w":
        return not a["opened"], "closes Katniss"
    return False, "no expectation"


rows, failed, cells = [], 0, 0
for view, cfg in VIEWS.items():
    names = list(CHAIN) + ["ctrl+k-again"] + [n for n, _, _ in GLOBAL if n not in CHAIN and n not in cfg.get("skip", [])]
    names += [n + "-esc" for n in ("right", "ctrl+right") if cfg["detail"]]
    for name in names:
        b, a = st.get(f"km:{view}:{name}:pre"), st.get(f"km:{view}:{name}:post")
        cells += 1
        if b is None or a is None:
            ok, what = False, "no state logged"
        else:
            try:
                ok, what = expect(view, cfg, name, b, a)
            except (KeyError, IndexError, ValueError) as e:
                ok, what = False, f"check failed: {e!r}"
        if not ok:
            failed += 1
            print(f"FAIL {view:10} {name:14} want: {what}\n     before: {json.dumps({k: b[k] for k in ('view', 'zone', 'selection', 'query', 'scope', 'depth', 'actionKeys')}) if b else None}"
                  f"\n     after:  {json.dumps({k: a[k] for k in ('view', 'zone', 'last', 'selection', 'query', 'scope', 'depth', 'opened', 'actionsOpen', 'toast')}) if a else None}")
        rows.append((view, name, ok, what, a["last"] if a else ""))
    for skipped in cfg.get("skip", []):
        rows.append((view, skipped, True, "not pressed: ↵ here locks the real keyboard (primary = Lock)", ""))

# Quick Look.
LOOK = {"escape": ("closed",), "space": ("closed",), "left": ("step", -1), "right": ("step", 1), "enter": ("open",),
        "ctrl+enter": ("reveal",), "ctrl+c": ("copy",), "ctrl+w": ("closed",)}
for name in [n for n, _, _ in GLOBAL] + ["left"]:
    s = st.get(f"look:{name}")
    cells += 1
    want = LOOK.get(name, ("nothing",))
    if s is None:
        ok = False
    elif want[0] == "closed":
        ok = s["closed"] and not s["steps"]
    elif want[0] == "step":
        ok = s["steps"] == [want[1]] and not s["closed"]
    elif want[0] == "open":
        ok = s["sent"] == ["open:/home/me/Documents/lease-agreement-2024.pdf"] and s["closed"]
    elif want[0] in ("reveal", "copy"):
        ok = s["sent"] == [want[0] + ":/home/me/Documents/lease-agreement-2024.pdf"] and not s["closed"]
    else:
        ok = not s["closed"] and not s["steps"] and not s["sent"]
    if not ok:
        failed += 1
        print(f"FAIL quicklook  {name:14} want: {want} got: {s}")
    rows.append(("quicklook", name, ok, " ".join(map(str, want)), ""))

# No view offers an action on a key outside the global keys and the pool (a view that binds one fails here).
bad = sorted({(k.split(":")[1], key) for k, s in st.items() if k.startswith("km:") for key in s.get("actionKeys", []) if key not in BINDABLE})
extra = [
    ("no view offers an action on a key outside the global keys and the View keys pool", not bad),
    ("pool: Ctrl+G toggles the Process Monitor's grouping", lambda: st["pool:procs:ctrl+g:post"]["last"] == "view:ctrl+g" and st["pool:procs:ctrl+g:post"]["toast"] in ("Every process", "Grouped by app")),
    ("pool: Ctrl+Shift+N in Snippets opens a new snippet", lambda: st["pool:snippets:ctrl+shift+n:post"]["view"] == "snippet-edit"),
    ("pool: a pool key nothing binds does nothing", lambda: st["pool:ext:ctrl+d:post"]["last"] == "nothing" and st["pool:ext:ctrl+d:post"]["view"] == "ext"),
    ("pool: an extension's view-level Ctrl+R runs (Refreshed)", lambda: st["pool:ext:ctrl+r:post"]["last"] == "view:ctrl+r"),
    ("hits: the query marks 3 hits and the first is current", lambda: st["hits:start"]["hitCount"] == 3 and st["hits:start"]["hitAt"] == 0),
    ("hits: ↓ from the query goes to the next hit, clamped at the last", lambda: [st[f"hits:down{i}:post"]["hitAt"] for i in (1, 2, 3)] == [1, 2, 2]
     and all(st[f"hits:down{i}:post"]["last"] == "hit" and st[f"hits:down{i}:post"]["zone"] == "query" for i in (1, 2, 3))),
    ("hits: ↑ goes back one", lambda: st["hits:up:post"]["hitAt"] == 1),
    ("reading: → enters, Shift+↓ selects a line, again extends it across blocks", lambda: st["sel:read:post"]["zone"] == "reading"
     and len(st["sel:shift-down1:post"]["selected"]) > 0 and len(st["sel:shift-down2:post"]["selected"]) > len(st["sel:shift-down1:post"]["selected"])
     and st["sel:shift-down2:post"]["zone"] == "reading"),
    ("reading: Shift+→ adds a character, Shift+↑ takes a line back", lambda: len(st["sel:shift-right:post"]["selected"]) == len(st["sel:shift-down2:post"]["selected"]) + 1
     and len(st["sel:shift-up:post"]["selected"]) < len(st["sel:shift-right:post"]["selected"])),
    ("reading: Ctrl+C copies the selection; Esc leaves reading", lambda: st["sel:copy:post"]["copied"] == st["sel:shift-up:post"]["selected"]
     and st["sel:esc:post"]["zone"] == "query"),
    ("§7: the work log opens on its default scope with the declared empty text", lambda: st["scope:start"]["scope"] == "today" and st["scope:start"]["emptyTitle"] == "Nothing logged"),
    ("§7: a picked day: no scope tab selected and the extension's empty text", lambda: st["scope:none"]["scope"] == "" and st["scope:none"]["showEmpty"]
     and st["scope:none"]["emptyTitle"].startswith("Nothing logged on ")),
    ("§7: Tab picks a scope again: the declared empty text is back", lambda: st["scope:back"]["scope"] == "today" and st["scope:back"]["emptyTitle"] == "Nothing logged"),
    ("tags: a too-wide pair shrinks and elides (≥ 36 px each, never clipped), the rest stay whole",
     lambda: all(int(w) == 0 or int(w) >= 36 for t in st["scope:start"]["tags"] for w in re.findall(r":(\d+)", t.split("|", 1)[1]))
     and any(",".join(t.split("|", 1)[1:]).count(":") == 2 for t in st["scope:start"]["tags"])),
]
for name, check in extra:
    try:
        ok = check() if callable(check) else check
    except (KeyError, IndexError, TypeError, ValueError) as e:
        ok, name = False, name + f" (no state {e!r})"
    print(("ok   " if ok else "FAIL ") + name)
    failed += not ok
if bad:
    print("  keys outside the pool:", bad)

views = sorted({r[0] for r in rows})
print(f"keymap: {len(views)} views × {len(GLOBAL)} global keys (+ Ctrl+K again, Esc out of a zone): {cells} cells, "
      f"{sum(1 for r in rows if not r[2])} failing; {len(extra)} extra checks")
table = outdir / "keymap.txt"
table.write_text("\n".join(f"{v:11} {n:15} {'ok  ' if ok else 'FAIL'} {w}  [{last}]" for v, n, ok, w, last in rows) + "\n")
print(f"the table: {table}")
if noise:
    print("QML warnings/errors:\n  " + "\n  ".join(noise[:40]))
    failed += 1
sys.exit(1 if failed else 0)
