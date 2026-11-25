#!/usr/bin/env python3
"""A second demo extension (Phase 14): what Almanac's Todos, Ask and Inbox views send, using every
Phase 14 field: several chips on a row (`accessories`), group tones, chip `counts` and `default_chip`, a
markdown preview with a `title` and `properties`, a form with a date, a searchable project choice and
Ctrl+↵/↵ saving, number-key actions, and a toast with an Undo button. It exists so the panel's look can be
checked offscreen (`scripts/gallery.py`, `ui/harness/check.py`).

    almanac_like.py [socket]      default $XDG_RUNTIME_DIR/trowel/troweld.sock
"""
import json, os, socket, sys, threading

path = sys.argv[1] if len(sys.argv) > 1 else os.path.join(os.environ.get("XDG_RUNTIME_DIR", "/tmp"), "trowel", "troweld.sock")
s = socket.socket(socket.AF_UNIX)
s.connect(path)
rfile = s.makefile("r")
lock = threading.Lock()
n = [0]


def send(obj):
    n[0] += 1
    obj["id"] = n[0]
    with lock:
        s.sendall((json.dumps(obj) + "\n").encode())


PROJECTS = ["almanac", "analytics-platform", "aurora-gateway", "tempo", "exec-brain", "ledger", "acme-desk", "acme-platform", "maestro", "trowel"]
TODOS = [
    ("1", "Send revised mapping to Ronan", "acme-platform", "from Weekly sync", "Fri 20 Nov", "warn", None, "Overdue"),
    ("2", "Confirm the midnight schedule is on", "analytics-platform", "from a session", "Sat 21 Nov", "warn", None, "Overdue"),
    ("3", "Review PR 1479 blockers", "acme-platform", "from a session", "Today", "accent", "AD-1479", "Today"),
    ("4", "Reply to Mara about the invoice", "", "Gmail", "Today", "accent", None, "Today"),
    ("5", "Fix split income net", "acme-platform", "", "Fri", "", "AD-2299", "This week"),
    ("6", "Book the offsite venue", "", "from 1:1 with Ronan", "Thu", "", None, "This week"),
    ("7", "Think about pricing tiers", "", "", None, "", None, "No date"),
]
sessions = {}


def row(t):
    tid, title, project, source, due, tone, jira, group = t
    chips = []
    if jira:
        chips.append({"text": jira, "tone": "blue"})
    if due:
        chips.append({"text": due, "tone": tone})
    sub = " · ".join(x for x in (project, source) if x)
    r = {"id": "t|" + tid, "title": title, "subtitle": sub, "icon": "circle", "group": group, "accessories": chips,
         "actions": [{"id": "done", "label": "Mark done", "keys": "enter"}, {"id": "open-source", "label": "Open the session", "keys": "ctrl+enter"},
                     {"id": "edit", "label": "Edit…", "keys": "ctrl+e"}, {"id": "snooze-tomorrow", "label": "Snooze to tomorrow", "keys": "ctrl+1"},
                     {"id": "snooze-week", "label": "Snooze to next week", "keys": "ctrl+2"}, {"id": "waiting", "label": "Waiting on someone", "keys": "ctrl+3"},
                     {"id": "copy", "label": "Copy text"}, {"id": "drop", "label": "Drop", "keys": "ctrl+delete"}]}
    if group == "Overdue":
        r["group_tone"] = "warn"
    return r


PEOPLE = ["Sasha Kane", "Mara Jensen", "Ronan Meyer", "Owen Sanders", "Paula", "Simon"]


def push_meetings(session):
    send({"op": "ext_view_rows", "view_session": session, "status": "Review · 1 task for you", "rows": [
        {"id": "mr|m1", "title": "Who was there, and a note", "subtitle": "Type the names yourself: Almanac doesn't guess them", "icon": "user",
         "group": "Review · Weekly sync", "accessories": [{"text": "Names needed", "tone": "accent"}],
         "actions": [{"id": "form", "label": "Add names and a note", "keys": "enter"}]}]})


def push(session):
    rows = [{"id": "new", "title": "New todo", "subtitle": "Fill the form on the right, or type + and the todo here", "icon": "pin", "group": "",
             "actions": [{"id": "form", "label": "New todo", "keys": "enter"}]}] + [row(t) for t in TODOS]
    send({"op": "ext_view_rows", "view_session": session, "rows": rows, "status": "7 todos · type + and a todo to add one",
          "counts": {"open": 7, "waiting": 1, "done": 12, "suggested": 84}})


def preview(rid, row_id, view_session=None):
    # Like Almanac: a row being edited shows its form only to the request of the view that is editing it (it carries the
    # view's session); a request without one (a search result's pane) gets the plain preview.
    if view_session and sessions.get("edit") and row_id.startswith("t|"):
        row_id = "edit"
    if row_id == "mr|m1":
        p = {"type": "form", "fields": [
            {"id": "attendees", "label": "Who was there", "kind": "tags", "value": ["Mara Jensen"], "options": PEOPLE},
            {"id": "description", "label": "A note about this meeting (searchable)", "kind": "multiline", "value": "Release planning for Ledger"},
            {"id": "title", "label": "Title", "kind": "text", "value": "Weekly sync"}],
            "submit": {"id": "save-details", "label": "Save", "keys": "enter"}}
        send({"op": "ext_preview", "request_id": rid, "preview": p})
        return
    if row_id == "new" or row_id == "edit":
        p = {"type": "form", "fields": [
            {"id": "text", "label": "Todo", "kind": "text", "required": True, "value": "Review PR 1479 blockers" if row_id == "edit" else ""},
            {"id": "due", "label": "Due", "kind": "date", "value": "2026-11-27" if row_id == "edit" else ""},
            {"id": "owner", "label": "Whose (blank = mine)", "kind": "text", "value": ""},
            {"id": "project", "label": "Project", "kind": "choice", "value": "8", "options": [{"id": "", "label": "No project"}] + [{"id": str(i + 1), "label": p} for i, p in enumerate(PROJECTS)]},
            {"id": "jira", "label": "Jira key (alias)", "kind": "text", "value": "AD-1479" if row_id == "edit" else ""},
            {"id": "notes", "label": "Notes", "kind": "multiline", "value": ""}],
            "submit": {"id": "save", "label": "Save" if row_id == "edit" else "Add todo", "keys": "ctrl+enter"}}
    else:
        p = {"type": "markdown", "title": "Review PR 1479 blockers",
             "properties": [{"label": "Status", "value": "Open", "tone": "muted"}, {"label": "Due", "value": "Today", "tone": "accent", "note": "Mon 23 Nov"},
                            {"label": "Project", "value": "acme-platform"}, {"label": "Owner", "value": "You"},
                            {"label": "Jira", "value": "AD-1479", "tone": "blue", "note": "alias"},
                            {"label": "From", "value": "Session · Review PR 1479: Aurora embed and OAuth session-link guard"}],
             "markdown": "Fix the two blockers, confirm Cloudflare sits in front of the origin, then set a spend cap on the embed model.\n\nAlso mentioned in the Weekly sync (Tue 17 Nov)."}
    send({"op": "ext_preview", "request_id": rid, "preview": p})


send({"op": "hello", "protocol": 4, "client": "extension", "pid": os.getpid()})
send({"op": "ext_register", "ext": "almanac", "name": "Almanac", "version": "0.1", "icon": "timer",
      "commands": [{"id": "todos", "name": "Todos", "subtitle": "Your task list", "keywords": ["tasks"], "opens_view": "todos", "icon": "clipboard"},
                   {"id": "meetings", "name": "Meetings", "subtitle": "Recorded calls", "keywords": ["calls"], "opens_view": "meetings", "icon": "audio"}],
      "views": [{"id": "todos", "title": "Todos", "placeholder": "Filter, or type + and a todo", "layout": "list-preview", "default_chip": "open",
                 "chips": [{"id": "open", "label": "Open"}, {"id": "waiting", "label": "Waiting"}, {"id": "done", "label": "Done"}, {"id": "suggested", "label": "Suggested"}],
                 "empty": {"title": "Nothing to do", "subtitle": "Type + and a todo to add one"}},
                {"id": "meetings", "title": "Meetings", "placeholder": "Filter", "layout": "list-preview"}]})
for line in rfile:
    msg = json.loads(line)
    ev = msg.get("event")
    if ev == "ext_view_open":
        sessions[msg["view_session"]] = True
        if msg.get("view_id") == "meetings":
            push_meetings(msg["view_session"])
        else:
            push(msg["view_session"])
    elif ev == "ext_view_query":
        push(msg["view_session"])
    elif ev == "ext_preview_request":
        preview(msg["request_id"], msg["row_id"], msg.get("view_session"))
    elif ev == "ext_action":
        if msg["action_id"] == "done":
            send({"op": "ext_toast", "text": "Marked done", "action": {"id": "undo", "label": "Undo", "keys": "ctrl+z"}})
        elif msg["action_id"] == "edit":
            sessions["edit"] = True
        for sn in list(sessions):
            if sn != "edit":
                push(sn)
