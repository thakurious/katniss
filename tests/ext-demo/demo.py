#!/usr/bin/env python3
"""A demo Trowel extension, stdlib only (see EXTENSIONS.md): a `Todos` view with chips, a `!` source
that streams two answers, a markdown preview, a streamed text preview, a form, and an action.

    demo.py [socket]      default $XDG_RUNTIME_DIR/trowel/troweld.sock
"""
import json, os, socket, sys, threading, time

path = sys.argv[1] if len(sys.argv) > 1 else os.path.join(os.environ.get("XDG_RUNTIME_DIR", "/tmp"), "trowel", "troweld.sock")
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


def push_view(n):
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


send({"op": "hello", "protocol": 4, "client": "extension", "pid": os.getpid()})
send({"op": "ext_register", "ext": "demo", "name": "Demo", "version": "0.1", "icon": "timer",
      "commands": [{"id": "todos", "name": "Todos", "subtitle": "Action items from meetings", "keywords": ["tasks", "action items"], "opens_view": "todos", "icon": "text"},
                   {"id": "ping", "name": "Ping Demo", "action": "ping"}],
      "sources": [{"id": "echo", "name": "Echo", "prefix": "!", "placeholder": "Say something", "deadline_ms": 500}],
      "views": [{"id": "todos", "title": "Todos", "placeholder": "Filter todos", "layout": "list-preview",
                 "chips": [{"id": "open", "label": "Open"}, {"id": "done", "label": "Done"}, {"id": "later", "label": "Later"}],
                 "empty": {"title": "Nothing to do", "subtitle": "Action items from meetings land here",
                           "by_chip": {"later": {"title": "Nothing for later", "subtitle": "Snoozed todos wait here"}}}}]})

for line in rfile:
    msg = json.loads(line)
    ev = msg.get("event")
    if ev == "ext_query":
        rid, text = msg["request_id"], msg["text"]
        send({"op": "ext_rows", "request_id": rid, "rows": [{"id": "e1", "title": "You said: " + text, "subtitle": "echo", "icon": "text", "actions": [{"id": "copy", "label": "Copy", "keys": "enter"}]}]})
        send({"op": "ext_rows", "request_id": rid, "done": True, "rows": [{"id": "e2", "title": "Reversed: " + text[::-1], "icon": "text"}]})
    elif ev == "ext_view_open":
        sessions[msg["view_session"]] = {"text": "", "filter": ""}
        push_view(msg["view_session"])
    elif ev == "ext_view_query":
        sessions[msg["view_session"]] = {"text": msg.get("text") or "", "filter": msg.get("filter") or ""}
        push_view(msg["view_session"])
    elif ev == "ext_view_close":
        sessions.pop(msg["view_session"], None)
    elif ev == "ext_preview_request":
        rid, row = msg["request_id"], msg["row_id"]
        if row == "t1":
            p = {"type": "markdown", "markdown": "## Send revised mapping\n\nFrom **Weekly sync**, due Friday.\n\n- Metrix fields\n- Owner: Ronan", "footer": "Weekly sync · 14 Nov"}
        elif row == "t2":
            p = {"type": "text", "stream_id": "s-" + str(rid), "initial": "Thinking"}
            streams[rid] = p["stream_id"]
            threading.Thread(target=lambda sid=p["stream_id"]: (time.sleep(0.1), stream(sid)), daemon=True).start()
        elif row == "new":
            p = {"type": "form", "fields": [{"id": "text", "label": "Todo", "kind": "text", "required": True}, {"id": "due", "label": "Due", "kind": "date"},
                                              {"id": "project", "label": "Project", "kind": "choice", "value": "a", "options": [{"id": "a", "label": "Almanac"}, {"id": "b", "label": "Trowel"}]}],
                 "submit": {"id": "save", "label": "Save"}}
        else:
            p = {"type": "markdown", "markdown": "No notes for this one."}
        send({"op": "ext_preview", "request_id": rid, "preview": p})
    elif ev == "ext_action":
        act, row, form = msg["action_id"], msg["row_id"], msg.get("form")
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
