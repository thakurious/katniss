#!/usr/bin/env python3
"""A demo Katniss extension, stdlib only (see EXTENSIONS.md): a `Todos` view with chips, a `!` source
that streams two answers, a markdown preview, a streamed text preview, a form, and an action.

ext-ui-4 (Phase 17 completion contract): a `Filters` view with a dropdown search accessory, `ext_view_state` loading
and status, and a view-level action (Ctrl+R) plus one that tries a key outside the pool and toasts the `bad_key` it
gets back; a `Days` view with a date accessory; a `Screenshots` grid (tiles with local images, a status accessory)
that a global source's hit in the main search pushes (type "shots"). Round 2: a `Work log` view with scopes and a date
accessory: a picked day selects no scope (`ext_view_state {scope: null, empty: {...}}`); a scope tab restores the
declared empty text (`empty: null`); its rows carry two tags, one long enough that the pair must shrink and elide.
A `Notes` detail view (layout `detail`) with a transcript whose segments the query marks as hits.

    demo.py [socket]      default $XDG_RUNTIME_DIR/panel/katniss-paneld.sock
"""
import datetime, json, os, socket, struct, sys, threading, time, zlib

path = sys.argv[1] if len(sys.argv) > 1 else os.path.join(os.environ.get("XDG_RUNTIME_DIR", "/tmp"), "katniss-panel", "katniss-paneld.sock")
s = socket.socket(socket.AF_UNIX)
s.connect(path)
rfile = s.makefile("r")
lock = threading.Lock()
next_id = [0]


def send(obj):
    next_id[0] += 1
    obj["id"] = next_id[0]
    with lock:
        s.sendall((json.dumps(obj) + "\n").encode())


todos = [
    {"id": "t1", "title": "Send revised mapping to Ronan", "subtitle": "from Weekly sync · due Fri", "group": "Open", "state": "open",
     "icon": "doc", "accessory": {"text": "Fri", "tone": "warn"},
     "actions": [{"id": "done", "label": "Mark done", "keys": "enter"}, {"id": "snooze", "label": "Snooze to tomorrow"}]},
    {"id": "t2", "title": "Ask finance about the invoice", "subtitle": "from 1:1 · no date", "group": "Open", "state": "open",
     "icon": "text", "actions": [{"id": "done", "label": "Mark done", "keys": "enter"},
                                 {"id": "forget", "label": "Forget it", "keys": "ctrl+delete", "style": "destructive",
                                  "confirm": {"title": "Forget “Ask finance about the invoice”?", "message": "It is gone for good.", "confirm_label": "Forget"}}]},
    {"id": "t3", "title": "Book the offsite venue", "subtitle": "done last week", "group": "Done", "state": "done",
     "icon": "folder", "accessory": {"text": "Done", "tone": "ok"}, "actions": [{"id": "reopen", "label": "Reopen", "keys": "enter"}]},
    {"id": "new", "title": "New todo", "subtitle": "Ctrl+N", "group": "", "state": "open", "icon": "snippet", "actions": []},
]
sessions = {}
streams = {}
# ext-ui-4: what each session shows (its view) and the accessory values.
views_of = {}
group_by = ["apps"]
day = [None]
replies = {}


def png(path, w, h, rgb):
    """A small vertical-gradient PNG (stdlib only), so the grid has real local images to draw."""
    raw = b"".join(b"\x00" + bytes([min(255, int(c * (0.55 + 0.45 * y / h))) for _ in range(w) for c in rgb]) for y in range(h))
    def chunk(tag, data):
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)
    with open(path, "wb") as f:
        f.write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(raw)) + chunk(b"IEND", b""))


shots_dir = os.path.join(os.environ.get("XDG_RUNTIME_DIR", "/tmp"), "katniss-panel-demo-shots-%d" % os.getpid())
os.makedirs(shots_dir, exist_ok=True)
SHOT_COLORS = [(122, 162, 247), (158, 206, 106), (247, 118, 142), (224, 175, 104), (187, 154, 247), (125, 207, 255)]
shots = []
for i in range(7):
    img = None
    if i < len(SHOT_COLORS):
        img = os.path.join(shots_dir, "shot-%d.png" % (i + 1))
        png(img, 96, 72, SHOT_COLORS[i])
    r = {"id": "s%d" % (i + 1), "title": "Screenshot %d" % (i + 1), "subtitle": "%d Nov · 1920×1200" % (20 + i), "icon": "image",
         "actions": [{"id": "open", "label": "Open", "keys": "enter"}, {"id": "copy", "label": "Copy the image", "keys": "ctrl+shift+c"}]}
    if img:
        r["image"] = img
    shots.append(r)
APPS = [("firefox", "Firefox", "3 processes"), ("ghostty", "Ghostty", "2 processes"), ("katniss-paneld", "katniss-paneld", "1 process")]
PROCS = [("p1", "firefox", "pid 812"), ("p2", "firefox-bin", "pid 813"), ("p3", "ghostty", "pid 901"), ("p4", "zsh", "pid 902"), ("p5", "katniss-paneld", "pid 77")]


def rows_for(text="", chip=""):
    out = []
    for t in todos:
        if t["id"] == "new" and (text.lower() != "new" or chip):
            continue
        if chip and t["state"] != chip:
            continue
        if text and text.lower() not in t["title"].lower():
            continue
        out.append(t)
    # Open first, as a real view would group them.
    out.sort(key=lambda t: (t["id"] != "new", t["state"] != "open"))
    return [{k: v for k, v in t.items() if k != "state"} for t in out]


def filter_rows():
    src = APPS if group_by[0] == "apps" else PROCS
    return [{"id": i, "title": t, "subtitle": sub, "icon": "activity",
             "actions": [{"id": "show", "label": "Show details", "keys": "enter"}, {"id": "copy-name", "label": "Copy the name", "keys": "ctrl+shift+c"}]}
            for i, t, sub in src]


def day_rows():
    if not day[0]:
        return []
    return [{"id": "d1", "title": "Standup", "subtitle": day[0] + " · 10:00", "icon": "calendar", "actions": [{"id": "open", "label": "Open", "keys": "enter"}]},
            {"id": "d2", "title": "Katniss review", "subtitle": day[0] + " · 15:30", "icon": "calendar", "actions": [{"id": "open", "label": "Open", "keys": "enter"}]}]


LOG = [("w1", "Reviewed the Katniss keymap", "today", "10:12"), ("w2", "Paired on the Island", "today", "14:40"),
       ("w3", "Wrote the release notes", "week", "Mon 16:05"), ("w4", "Fixed the tag eliding", "week", "Tue 11:20"),
       ("w5", "Planned Phase 18", "all", "2 Nov")]
# Two tags per row; w1's second is long, w2's pair is too wide for the row's 45 % (they shrink and elide, never clip).
LOG_TAGS = {"w1": [{"text": "Failed", "tone": "warn"}, {"text": "Needs another look", "tone": "accent"}],
            "w2": [{"text": "Synced to Obsidian", "tone": "ok"}, {"text": "Waiting for review", "tone": "blue"}],
            "w3": [{"text": "Done", "tone": "ok"}]}
log_day = [None]


def log_rows(scope):
    if log_day[0]:
        return []
    want = {"today": ["today"], "week": ["today", "week"]}.get(scope, ["today", "week", "all"])
    return [{"id": i, "title": t, "subtitle": when, "icon": "clock", "accessories": LOG_TAGS.get(i, []),
             "actions": [{"id": "open", "label": "Open", "keys": "enter"}, {"id": "copy-line", "label": "Copy the line", "keys": "ctrl+1"}]}
            for i, t, sc, when in LOG if sc in want]


NOTES = [("00:04", "Ana", 1, "Two things today: the keymap and the tags."),
         ("01:12", "Ben", 2, "Every view goes through the same key router now."),
         ("02:30", "Ana", 1, "And the tags shrink instead of clipping mid-word."),
         ("03:05", "Ben", 2, "The keymap check presses every global key in every view."),
         ("04:40", "Ana", 1, "Then the tags in the work log show the eliding."),
         ("05:15", "Ben", 2, "Ship it after the gallery."),
         ("06:02", "Ana", 1, "One more pass on the keymap docs.")]


def notes_detail(n, query=""):
    q = query.strip().lower()
    segs, hits = [], 0
    for t, who, idx, text in NOTES:
        hit = bool(q) and q in text.lower()
        hits += hit
        segs.append({"t": t, "speaker": who, "speaker_index": idx, "html": text, "hit": hit})
    blocks = [{"type": "heading", "level": 2, "html": "Summary"},
              {"type": "paragraph", "html": "The keymap moves into one router; the row tags elide. " * 6},
              {"type": "heading", "level": 2, "html": "Transcript"},
              {"type": "transcript", "segments": segs},
              {"type": "paragraph", "html": "Notes end here. " * 20}]
    send({"op": "ext_view_detail", "view_session": n, "status": ("%d matches" % hits) if q else "7 lines",
          "actions": [{"id": "open-notes", "label": "Open the notes", "keys": "enter"},
                      {"id": "copy-notes", "label": "Copy the transcript", "keys": "ctrl+1"}],
          "preview": {"type": "markdown", "title": "Keymap sync", "subtitle": "Thu 26 Nov · 6 min", "markdown": "(blocks)", "blocks": blocks}})


def push_view(n):
    view = views_of.get(n, "todos")
    if view == "notes":
        notes_detail(n, (sessions.get(n) or {}).get("text", ""))
        return
    if view == "worklog":
        q = sessions.get(n) or {"filter": ""}
        send({"op": "ext_view_rows", "view_session": n, "rows": log_rows(q["filter"] or "today")})
        return
    if view == "filters":
        rows = filter_rows()
        send({"op": "ext_view_rows", "view_session": n, "rows": rows})
        noun = "apps" if group_by[0] == "apps" else "processes"
        send({"op": "ext_view_state", "view_session": n, "loading": False, "status": "%d %s" % (len(rows), noun)})
        return
    if view == "days":
        send({"op": "ext_view_rows", "view_session": n, "rows": day_rows()})
        return
    if view == "shots":
        send({"op": "ext_view_rows", "view_session": n, "rows": shots, "status": "%d screenshots" % len(shots)})
        return
    q = sessions.get(n)
    if q is not None:
        rows = rows_for(q["text"], q["filter"])
        open_n = sum(1 for t in todos if t["state"] == "open" and t["id"] != "new")
        send({"op": "ext_view_rows", "view_session": n, "rows": rows, "status": f"{open_n} open"})


def stream(stream_id):
    for word in ["…", " The", " mapping", " is", " due", " Friday."]:
        time.sleep(0.05)
        send({"op": "ext_text", "stream_id": stream_id, "delta": word})
    send({"op": "ext_text", "stream_id": stream_id, "done": True})


hello_id = next_id[0] + 1
send({"op": "hello", "protocol": 4, "client": "extension", "pid": os.getpid()})
send({"op": "ext_register", "ext": "demo", "name": "Demo", "version": "0.1", "icon": "timer",
      "commands": [{"id": "todos", "name": "Todos", "subtitle": "Action items from meetings", "keywords": ["tasks", "action items"], "opens_view": "todos", "icon": "text"},
                   {"id": "ping", "name": "Ping Demo", "action": "ping"}],
      "sources": [{"id": "echo", "name": "Echo", "prefix": "!", "placeholder": "Say something", "deadline_ms": 500},
                  {"id": "albums", "name": "Demo albums", "global": True, "deadline_ms": 500}],
      "views": [{"id": "todos", "title": "Todos", "placeholder": "Filter todos", "layout": "list-preview",
                 "chips": [{"id": "open", "label": "Open"}, {"id": "done", "label": "Done"}, {"id": "later", "label": "Later"}],
                 "empty": {"title": "Nothing to do", "subtitle": "Action items from meetings land here",
                           "by_chip": {"later": {"title": "Nothing for later", "subtitle": "Snoozed todos wait here"}}}}]})
# ext-ui-4 views, only when this Katniss speaks it (else the demo stays a v5 demo).
EXT4_VIEWS = [
    {"id": "filters", "title": "Filters", "icon": "activity", "placeholder": "Filter", "layout": "list-detail",
     "search_accessory": {"kind": "dropdown", "id": "group", "label": "Group", "value": "apps",
                          "options": [{"id": "apps", "label": "Apps"}, {"id": "procs", "label": "Processes"}]},
     "actions": [{"id": "refresh", "label": "Refresh", "keys": "ctrl+r", "icon": "refresh-cw"},
                 {"id": "bad-key", "label": "Try a key outside the pool"}],
     "empty": {"title": "Nothing running"}},
    {"id": "days", "title": "Days", "icon": "calendar", "placeholder": "Filter the day", "layout": "list",
     "search_accessory": {"kind": "date", "id": "day", "label": "Pick a day", "value": None},
     "empty": {"title": "Pick a day", "subtitle": "Ctrl+K → Pick a day…"}},
    {"id": "shots", "title": "Screenshots", "icon": "image", "placeholder": "Filter screenshots", "layout": "grid",
     "search_accessory": {"kind": "status", "text": "%d screenshots" % len(shots), "icon": "image"}},
    {"id": "worklog", "title": "Work log", "icon": "clock", "placeholder": "Filter the log", "layout": "list-detail",
     "scopes": [{"id": "today", "label": "Today"}, {"id": "week", "label": "This week"}, {"id": "all", "label": "All"}],
     "default_scope": "today",
     "search_accessory": {"kind": "date", "id": "logday", "label": "Pick a day", "value": None},
     "empty": {"title": "Nothing logged", "subtitle": "Work you log shows here"}},
    {"id": "notes", "title": "Notes", "icon": "mic", "placeholder": "Filter the transcript", "layout": "detail"},
]

ext4 = [False]
bad_update = [0]


def register_ext4():
    send({"op": "ext_update", "commands": [
        {"id": "todos", "name": "Todos", "subtitle": "Action items from meetings", "keywords": ["tasks", "action items"], "opens_view": "todos", "icon": "text"},
        {"id": "ping", "name": "Ping Demo", "action": "ping"},
        {"id": "filters", "name": "Demo Filters", "opens_view": "filters", "icon": "activity"},
        {"id": "days", "name": "Demo Days", "opens_view": "days", "icon": "calendar"},
        {"id": "worklog", "name": "Demo Work log", "opens_view": "worklog", "icon": "clock"},
        {"id": "notes", "name": "Demo Notes", "opens_view": "notes", "icon": "mic"}],
        "views": [{"id": "todos", "title": "Todos", "placeholder": "Filter todos", "layout": "list-preview",
                   "chips": [{"id": "open", "label": "Open"}, {"id": "done", "label": "Done"}, {"id": "later", "label": "Later"}],
                   "empty": {"title": "Nothing to do", "subtitle": "Action items from meetings land here",
                             "by_chip": {"later": {"title": "Nothing for later", "subtitle": "Snoozed todos wait here"}}}}] + EXT4_VIEWS})


def slow_open(n):
    # A slow fetch: the loading bar (and the list skeleton) until the rows come.
    time.sleep(1.6)
    push_view(n)


for line in rfile:
    msg = json.loads(line)
    ev = msg.get("event")
    if ev is None and msg.get("id") == hello_id and "ext-ui-4" in (msg.get("capabilities") or []):
        ext4[0] = True
        register_ext4()
        continue
    if ev is None and msg.get("id") == bad_update[0] and not msg.get("ok", True):
        err = msg.get("error") or {}
        send({"op": "ext_toast", "text": "Refused: %s (%s)" % (err.get("code"), err.get("message", "")[:60]), "style": "failure"})
        continue
    if ev == "ext_query":
        rid, text = msg["request_id"], msg["text"]
        if msg.get("source_id") == "albums":
            # A global source: one hit for "shots", whose ↵ pushes the Screenshots grid (ext-ui-4, push from search).
            hit = [{"id": "g1", "title": "Screenshots album", "subtitle": "%d screenshots" % len(shots), "icon": "image",
                    "actions": [{"id": "open-grid", "label": "Open the album", "keys": "enter", "push": {"view_id": "shots", "params": {"from": "search"}}},
                                {"id": "copy", "label": "Copy the album name", "keys": "ctrl+shift+c"}]}] if ext4[0] and "shots" in text.lower() else []
            send({"op": "ext_rows", "request_id": rid, "done": True, "rows": hit})
            continue
        send({"op": "ext_rows", "request_id": rid, "rows": [{"id": "e1", "title": "You said: " + text, "subtitle": "echo", "icon": "text", "actions": [{"id": "copy", "label": "Copy", "keys": "enter"}]}]})
        send({"op": "ext_rows", "request_id": rid, "done": True, "rows": [{"id": "e2", "title": "Reversed: " + text[::-1], "icon": "text"}]})
    elif ev == "ext_view_open":
        n = msg["view_session"]
        sessions[n] = {"text": "", "filter": ""}
        views_of[n] = msg.get("view_id") or "todos"
        if views_of[n] == "filters":
            send({"op": "ext_view_state", "view_session": n, "loading": True, "status": "Reading the process list…"})
            threading.Thread(target=slow_open, args=(n,), daemon=True).start()
            continue
        push_view(n)
    elif ev == "ext_view_query":
        n = msg["view_session"]
        sessions[n] = {"text": msg.get("text") or "", "filter": msg.get("filter") or ""}
        if views_of.get(n) == "worklog" and log_day[0] and sessions[n]["filter"]:
            # A scope tab chosen again: the day goes, the declared empty text comes back.
            log_day[0] = None
            send({"op": "ext_view_state", "view_session": n, "empty": None,
                  "search_accessory": dict(next(v for v in EXT4_VIEWS if v["id"] == "worklog")["search_accessory"])})
        push_view(n)
    elif ev == "ext_view_close":
        sessions.pop(msg["view_session"], None)
        views_of.pop(msg["view_session"], None)
    elif ev == "ext_preview_request":
        rid, row = msg["request_id"], msg["row_id"]
        if row.startswith("s") and row[1:].isdigit():
            shot = next((x for x in shots if x["id"] == row), None)
            p = {"type": "markdown", "title": shot["title"] if shot else row,
                 "properties": [{"label": "Taken", "value": shot["subtitle"] if shot else ""}, {"label": "File", "value": os.path.basename(shot.get("image", "")) or "none"}],
                 "markdown": "A screenshot from the demo album. **↵** opens it."}
        elif row in ("firefox", "ghostty", "katniss-paneld") or row.startswith("p"):
            p = {"type": "markdown", "markdown": "## " + row + "\n\nGrouped by " + ("apps" if group_by[0] == "apps" else "processes") + "."}
        elif row == "t1":
            p = {"type": "markdown", "markdown": "## Send revised mapping\n\nFrom **Weekly sync**, due Friday.\n\n- Metrix fields\n- Owner: Ronan", "footer": "Weekly sync · 14 Nov"}
        elif row == "t2":
            p = {"type": "text", "stream_id": "s-" + str(rid), "initial": "Thinking"}
            streams[rid] = p["stream_id"]
            threading.Thread(target=lambda sid=p["stream_id"]: (time.sleep(0.1), stream(sid)), daemon=True).start()
        elif row == "new":
            p = {"type": "form", "fields": [{"id": "text", "label": "Todo", "kind": "text", "required": True}, {"id": "due", "label": "Due", "kind": "date"},
                                              {"id": "project", "label": "Project", "kind": "choice", "value": "a", "options": [{"id": "a", "label": "Katniss"}, {"id": "b", "label": "Katniss"}]}],
                 "submit": {"id": "save", "label": "Save"}}
        else:
            p = {"type": "markdown", "markdown": "No notes for this one."}
        send({"op": "ext_preview", "request_id": rid, "preview": p})
    elif ev == "ext_action":
        act, row, form = msg["action_id"], msg["row_id"], msg.get("form")
        n = msg.get("view_session")
        if row == "accessory":
            # ext-ui-4: the search accessory changed; `value` is the option id, YYYY-MM-DD or null.
            if act == "group":
                group_by[0] = msg.get("value") or "apps"
                send({"op": "ext_toast", "text": "Grouped by " + ("apps" if group_by[0] == "apps" else "processes")})
            elif act == "logday":
                # A picked day: no scope tab selected, and an empty text that names the day.
                log_day[0] = msg.get("value")
                if n is not None and log_day[0]:
                    d = datetime.date.fromisoformat(log_day[0])
                    send({"op": "ext_view_state", "view_session": n, "scope": None,
                          "empty": {"title": "Nothing logged on " + d.strftime("%a ") + str(d.day) + d.strftime(" %b"),
                                    "subtitle": "Pick another day, or Tab back to a scope", "icon": "calendar"}})
                elif n is not None:
                    send({"op": "ext_view_state", "view_session": n, "scope": "today", "empty": None})
            elif act == "day":
                day[0] = msg.get("value")
                send({"op": "ext_toast", "text": "Day " + (day[0] or "cleared")})
                if n is not None:
                    send({"op": "ext_view_state", "view_session": n, "status": ("Meetings on " + day[0]) if day[0] else None})
            if n is not None:
                push_view(n)
            continue
        if act == "refresh" and row == "" and n is not None:
            send({"op": "ext_toast", "text": "Refreshed", "style": "success"})
            push_view(n)
            continue
        if act == "bad-key":
            bad_update[0] = next_id[0] + 1
            send({"op": "ext_update", "views": [{"id": "filters", "title": "Filters", "actions": [{"id": "quit", "label": "Quit", "keys": "ctrl+q"}]}]})
            continue
        if act in ("open", "show") and row:
            send({"op": "ext_toast", "text": "Opened " + row})
            continue
        for t in todos:
            if t["id"] == row and act in ("done", "reopen"):
                t["state"] = "done" if act == "done" else "open"
                t["group"] = "Done" if act == "done" else "Open"
                t["actions"] = [{"id": "reopen" if act == "done" else "done", "label": "Reopen" if act == "done" else "Mark done", "keys": "enter"}]
        if act == "forget":
            todos[:] = [t for t in todos if t["id"] != row]
            send({"op": "ext_toast", "text": "Forgot it", "style": "success"})
        if act == "save" and form:
            todos.insert(0, {"id": "n%d" % len(todos), "title": form["text"], "subtitle": "due " + (form.get("due") or "—") + " · " + form.get("project", ""), "group": "Open", "state": "open", "icon": "doc",
                             "actions": [{"id": "done", "label": "Mark done", "keys": "enter"}]})
            send({"op": "ext_toast", "text": "Saved " + form["text"]})
        for n in list(sessions):
            push_view(n)
