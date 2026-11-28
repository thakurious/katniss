#!/usr/bin/env python3
"""A second demo extension (Phase 14): what Katniss's Todos, Ask and Inbox views send, using every
Phase 14 field: several chips on a row (`accessories`), group tones, chip `counts` and `default_chip`, a
markdown preview with a `title` and `properties`, a form with a date, a searchable project choice and
Ctrl+↵/↵ saving, number-key actions, and a toast with an Undo button. It exists so the panel's look can be
checked offscreen (`scripts/gallery.py`, `ui/harness/check.py`).

Protocol v5 (Phase 17.G): an `ask` detail view (design system ScreenAsk: the question, a thinking status, the answer
streamed as Markdown with citations, its sources, follow-up suggestions and `finish`), a `calls` list whose rows push a
`meeting` detail view (one row by the action's `push`, one by `ext_push` after the action; design system ScreenMeeting:
summary, action items and a transcript block the query filters), a `note` detail view holding a page form with a
readonly and a disabled field and `dirty_guard`, and a toast that updates in place by its id.

    katniss_like.py [socket]      default $XDG_RUNTIME_DIR/panel/katniss-paneld.sock
"""
import json, os, socket, sys, threading, time

path = sys.argv[1] if len(sys.argv) > 1 else os.path.join(os.environ.get("XDG_RUNTIME_DIR", "/tmp"), "katniss-panel", "katniss-paneld.sock")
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


PROJECTS = ["katniss", "analytics-platform", "aurora-gateway", "tempo", "exec-brain", "ledger", "acme-desk", "acme-platform", "maestro", "katniss-panel"]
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
# Protocol v5: what each detail session shows (its view, the meeting, the query).
details = {}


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
        {"id": "mr|m1", "title": "Who was there, and a note", "subtitle": "Type the names yourself: Katniss doesn't guess them", "icon": "user",
         "group": "Review · Weekly sync", "accessories": [{"text": "Names needed", "tone": "accent"}],
         "actions": [{"id": "form", "label": "Add names and a note", "keys": "enter"}]}]})


def push_jira(session):
    send({"op": "ext_view_rows", "view_session": session, "status": "Edit AD-2320 · Esc keeps the draft", "rows": [
        {"id": "j|AD-2320", "title": "Login with a phone number", "subtitle": "AD-2320", "icon": "circle", "group": "AD Sprint 9",
         "accessories": [{"text": "Fri", "tone": ""}], "actions": [{"id": "form", "label": "Edit…", "keys": "enter"}]}]})


# Phase 17.E: what Katniss's Jira edit sends (design system screen ScreenJiraEdit): a title and a description, a status
# with more than five options (one label twice, drawn once), a priority of five (segmented, the current one selected),
# number and duration fields side by side, an optional date, tags, a toggle and notes with help.
JIRA_FORM = {"type": "form", "title": "Edit AD-2320", "description": "Nothing goes to Jira until you press ↵ on the change.",
             "fields": [
                 {"id": "summary", "label": "Summary", "kind": "text", "required": True, "value": "Login with a phone number for Web and Admin"},
                 {"id": "status", "label": "Status", "kind": "choice", "value": "3", "options": [
                     {"id": "1", "label": "To Do"}, {"id": "3", "label": "In Progress"}, {"id": "31", "label": "In Progress"},
                     {"id": "4", "label": "In Review (code review)"}, {"id": "5", "label": "QA / Testing"}, {"id": "6", "label": "Blocked"},
                     {"id": "7", "label": "Done / Prod"}]},
                 {"id": "priority", "label": "Priority", "kind": "choice", "value": "medium", "options": [
                     {"id": "highest", "label": "Highest"}, {"id": "high", "label": "High"}, {"id": "medium", "label": "Medium"},
                     {"id": "low", "label": "Low"}, {"id": "lowest", "label": "Lowest"}]},
                 {"id": "points", "label": "Points", "kind": "number", "value": 3},
                 {"id": "estimate", "label": "Estimate", "kind": "duration", "value": "16h"},
                 {"id": "remaining", "label": "Remaining", "kind": "duration", "value": "12h"},
                 {"id": "due", "label": "Due", "kind": "date", "optional": True, "value": "2026-11-27"},
                 {"id": "labels", "label": "Labels", "kind": "tags", "optional": True, "value": ["auth", "web"], "options": ["auth", "web", "admin", "otp"]},
                 {"id": "notify", "label": "Tell the watchers", "kind": "toggle", "value": True},
                 {"id": "body", "label": "Description", "kind": "multiline", "optional": True, "help": "Markdown is fine; Katniss converts it for Jira.",
                  "value": "Users sign in with a phone number and a one-time code."}],
             "submit": {"id": "jira-save", "label": "Prepare the change"}}


def push(session):
    rows = [{"id": "new", "title": "New todo", "subtitle": "Fill the form on the right, or type + and the todo here", "icon": "pin", "group": "",
             "actions": [{"id": "form", "label": "New todo", "keys": "enter"}]}] + [row(t) for t in TODOS]
    send({"op": "ext_view_rows", "view_session": session, "rows": rows, "status": "7 todos · type + and a todo to add one",
          "counts": {"open": 7, "waiting": 1, "done": 12, "suggested": 84}})


def preview(rid, row_id, view_session=None):
    # Like Katniss: a row being edited shows its form only to the request of the view that is editing it (it carries the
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
    if row_id == "j|AD-2320":
        send({"op": "ext_preview", "request_id": rid, "preview": JIRA_FORM})
        return
    if row_id == "new" or row_id == "edit":
        p = {"type": "form", "title": "Edit todo" if row_id == "edit" else "New todo",
             "description": "Saved to your Katniss todos." if row_id == "edit" else "Goes to your Katniss todos; ↵ adds it.", "fields": [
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


# ---- Protocol v5 (17.G) ----

ASK_Q = "Which payment providers do we use?"
ASK_TEXT = ("You use **Stripe**, **PayCo** and **Paygate** for card and online payments, and Google Play for in-app "
            "subscriptions on Android [1].\n\n"
            "- **25 Aug** Paygate became a full provider: one-time payments, webhooks, refunds and mandates [1]\n"
            "- **14 Sep** INR subscriptions gained an Subscription picker (UPI, card, net banking) [2]\n"
            "- **19 Aug** Google Play subscriptions are synced and refunded through its API [3]\n")
ASK_SOURCES = [{"n": 1, "title": "Paygate provider with webhooks and refunds", "meta": "PR · 25 Aug", "kind": "pr", "target": "pr:1479"},
               {"n": 2, "title": "Subscription method picker", "meta": "Session · 14 Sep", "kind": "session", "target": "s:812"},
               {"n": 3, "title": "Play Billing sync and refunds", "meta": "Commit · 19 Aug", "kind": "commit", "target": "c:9f2e1"}]
ASK_ACTIONS = [{"id": "ask", "label": "Follow up", "keys": "enter", "icon": "corner-down-left"},
               {"id": "copy-answer", "label": "Copy answer", "keys": "ctrl+shift+c", "icon": "copy"},
               {"id": "again", "label": "Ask again", "keys": "ctrl+r", "icon": "refresh-cw"},
               {"id": "meeting", "label": "Open the Orbit call", "keys": "ctrl+g", "icon": "mic"}]


def ask(session, question, n, before=None):
    sid = "ask-%d-%d" % (session, n)
    details[session] = {"view": "ask", "question": question, "stream": sid}
    preview = {"type": "text", "stream_id": sid, "question": question, "initial": ""}
    if before:
        preview["blocks_before"] = before
    send({"op": "ext_view_detail", "view_session": session, "actions": ASK_ACTIONS, "preview": preview,
          "clear_query": bool(before)})

    def run():
        time.sleep(0.2)
        send({"op": "ext_text", "stream_id": sid, "status": "Searching your history…"})
        time.sleep(0.9)
        send({"op": "ext_text", "stream_id": sid, "status": "Reading 12 notes"})
        time.sleep(0.4)
        words = ASK_TEXT.split(" ")
        for i in range(0, len(words), 4):
            send({"op": "ext_text", "stream_id": sid, "delta": " ".join(words[i:i + 4]) + (" " if i + 4 < len(words) else "")})
            time.sleep(0.03)
        send({"op": "ext_text", "stream_id": sid, "sources": ASK_SOURCES})
        send({"op": "ext_text", "stream_id": sid, "suggestions": ["When did we add PayCo?", "Who owns Play billing?"]})
        send({"op": "ext_text", "stream_id": sid, "status": "Read 12 notes", "finish": {"elapsed_ms": 2100, "model": "sonnet"}})
    threading.Thread(target=run, daemon=True).start()


CALLS = [
    {"id": "m1", "title": "Orbit royalty ingestion scope and webhook outage", "subtitle": "with Jazer", "icon": "mic",
     "accessories": [{"text": "Notes ready", "tone": "ok"}],
     "actions": [{"id": "open", "label": "Open meeting", "keys": "enter", "push": {"view_id": "meeting", "params": {"id": "m1"}}}]},
    {"id": "m2", "title": "Weekly sync", "subtitle": "with Ronan, Mara", "icon": "mic",
     "actions": [{"id": "open", "label": "Open meeting", "keys": "enter"}]},
    {"id": "m3", "title": "Edit the note of the Orbit call", "subtitle": "a page form", "icon": "pencil",
     "actions": [{"id": "edit", "label": "Edit note…", "keys": "enter", "push": {"view_id": "note", "params": {"id": "m1"}}}]},
]

TRANSCRIPT = [
    ("00:04", "Jazer", 1, "Okay, so two things today: Orbit and the webhook."),
    ("03:12", "Jazer", 1, "The reports are coming in from Orbit already, every week."),
    ("03:19", "Jazer", 1, "But none of the writers on them have Madworks accounts yet."),
    ("03:26", "Alex", 2, "So we ingest now and hold the statements until the royalty accounts exist."),
    ("03:41", "Jazer", 1, "Yes. Accounts first, then works, then royalties. Three steps."),
    ("04:02", "Alex", 2, "And the Metrix webhook was down for about two hours yesterday evening."),
    ("04:15", "Jazer", 1, "Did we lose anything?"),
    ("04:18", "Alex", 2, "No, the retries caught up by midnight. I want an alert on it though."),
    ("05:40", "Jazer", 1, "Then the royalty scope is yours for this sprint."),
]


def meeting(session, mid, query=""):
    details[session] = {"view": "meeting", "id": mid}
    q = query.strip().lower()
    segs, hits = [], 0
    for t, who, idx, text in TRANSCRIPT:
        hit = bool(q) and q in text.lower()
        hits += hit
        html = text.replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;")
        if hit:
            at = html.lower().index(q)
            html = html[:at] + "<b>" + html[at:at + len(q)] + "</b>" + html[at + len(q):]
        segs.append({"t": t, "speaker": who, "speaker_index": idx, "html": html, "hit": hit})
    title = "Orbit royalty ingestion scope and webhook outage" if mid == "m1" else "Weekly sync"
    blocks = [
        {"type": "heading", "level": 2, "html": "Summary"},
        {"type": "list", "ordered": False, "start": 1, "items": [
            {"html": "Orbit royalty reports are arriving, but the writers have no Madworks accounts yet.", "checked": None, "blocks": []},
            {"html": "Jazer wants a royalty system scoped in three steps: accounts, works, then royalties.", "checked": None, "blocks": []},
            {"html": "The Metrix webhook was down for about two hours yesterday evening.", "checked": None, "blocks": []}]},
        {"type": "heading", "level": 2, "html": "Action items"},
        {"type": "list", "ordered": False, "start": 1, "items": [
            {"html": "Scope the royalty ingestion for Orbit", "checked": True, "blocks": []},
            {"html": "Add an alert on the Metrix webhook", "checked": False, "blocks": []}]},
        {"type": "heading", "level": 2, "html": "Transcript"},
        {"type": "transcript", "segments": segs},
    ]
    status = (f"{hits} matches in the transcript" if hits != 1 else "1 match in the transcript") if q else "8 min · 2 speakers"
    send({"op": "ext_view_detail", "view_session": session, "status": status,
          "actions": [{"id": "obsidian", "label": "Open in Obsidian", "keys": "enter", "icon": "book-open"},
                      {"id": "share", "label": "Share the notes", "keys": "ctrl+s", "icon": "share"}],
          "preview": {"type": "markdown", "title": title, "subtitle": "Wed 25 Nov · 12:12 · 8 min · with Jazer",
                      "tags": [{"text": "Notes ready", "tone": "ok"}], "markdown": "(blocks)", "blocks": blocks}})


NOTE_FORM = {"type": "form", "title": "Meeting note", "description": "Saved to the meeting in Katniss and its Obsidian note.",
             "layout": "page", "dirty_guard": True,
             "fields": [{"id": "meeting", "label": "Meeting", "kind": "readonly", "value": "Orbit royalty ingestion scope and webhook outage"},
                        {"id": "recorded", "label": "Recorded by", "kind": "text", "value": "Katniss", "disabled": True},
                        {"id": "note", "label": "Note", "kind": "multiline", "value": "Scope royalties in three steps.", "help": "Searchable in Katniss."}],
             "submit": {"id": "save-note", "label": "Save note"}}


def open_v5(msg):
    n, vid = msg["view_session"], msg.get("view_id")
    if vid == "ask":
        sessions[n] = "ask"
        ask(n, (msg.get("params") or {}).get("question") or ASK_Q, 1)
    elif vid == "calls":
        sessions[n] = "calls"
        send({"op": "ext_view_rows", "view_session": n, "rows": CALLS, "status": "3 meetings"})
    elif vid == "meeting":
        sessions[n] = "meeting"
        meeting(n, (msg.get("params") or {}).get("id") or "m1")
    elif vid == "note":
        sessions[n] = "note"
        details[n] = {"view": "note"}
        send({"op": "ext_view_detail", "view_session": n, "preview": NOTE_FORM, "status": "Esc asks before it drops a change"})
    else:
        return False
    return True


def action_v5(msg):
    n, act = msg.get("view_session"), msg["action_id"]
    kind = sessions.get(n)
    if kind == "ask":
        if act.startswith("source:"):
            k = int(act.split(":")[1])
            title = next((s["title"] for s in ASK_SOURCES if s["n"] == k), "?")
            send({"op": "ext_toast", "text": f"Opened source {k}: {title}", "style": "success"})
        elif act.startswith("suggest:"):
            ask(n, ["When did we add PayCo?", "Who owns Play billing?"][int(act.split(":")[1])], 2)
        elif act == "ask" and msg.get("query"):
            # A follow-up: the earlier turn stays above (blocks_before), with a mail it cited folded to one line.
            ask(n, msg["query"], 3, before=[
                {"type": "turn", "question": details[n]["question"]},
                {"type": "paragraph", "html": "You use <b>Stripe</b>, <b>PayCo</b> and <b>Paygate</b> <cite>1</cite>."},
                {"type": "mail", "from": "Mara Jensen", "to": ["You"], "subject": "PayCo onboarding", "date": "Tue 8 Sep",
                 "collapsed": True, "blocks": [{"type": "paragraph", "html": "The PayCo account is live."}]}])
        elif act == "meeting":
            # A push with no session: the panel pushes it onto what it shows.
            send({"op": "ext_push", "view_id": "meeting", "params": {"id": "m1"}})
        return True
    if kind == "calls" and act == "open" and msg.get("row_id") == "m2":
        send({"op": "ext_push", "view_session": n, "view_id": "meeting", "params": {"id": "m2"}})
        return True
    if kind == "meeting":
        if act == "share":
            send({"op": "ext_toast", "text": "Sharing the notes…", "style": "progress", "toast_id": "share"})
            def done():
                time.sleep(0.5)
                send({"op": "ext_toast", "text": "Shared the notes", "style": "success", "toast_id": "share"})
            threading.Thread(target=done, daemon=True).start()
        elif act == "obsidian":
            q = msg.get("query")
            send({"op": "ext_toast", "text": "Opening in Obsidian" + (f" at “{q}”" if q else ""), "style": "success"})
        return True
    if kind == "note" and act == "save-note":
        send({"op": "ext_toast", "text": "Saved the note", "style": "success"})
        return True
    return kind in ("ask", "calls", "meeting", "note")


send({"op": "hello", "protocol": 4, "client": "extension", "pid": os.getpid()})
send({"op": "ext_register", "ext": "katniss", "name": "Katniss", "version": "0.1", "icon": "timer",
      "commands": [{"id": "todos", "name": "Todos", "subtitle": "Your task list", "keywords": ["tasks"], "opens_view": "todos", "icon": "clipboard"},
                   {"id": "meetings", "name": "Meetings", "subtitle": "Recorded calls", "keywords": ["calls"], "opens_view": "meetings", "icon": "audio"},
                   {"id": "jira", "name": "Jira sprint", "subtitle": "The active sprint", "keywords": ["jira"], "opens_view": "jira", "icon": "ticket"},
                   {"id": "ask", "name": "Ask Katniss", "subtitle": "Ask your history", "keywords": ["ask"], "opens_view": "ask", "icon": "sparkles"},
                   {"id": "calls", "name": "Calls", "subtitle": "Meetings with notes", "keywords": ["calls"], "opens_view": "calls", "icon": "mic"}],
      "views": [{"id": "todos", "title": "Todos", "placeholder": "Filter, or type + and a todo", "layout": "list-preview", "default_chip": "open",
                 "chips": [{"id": "open", "label": "Open"}, {"id": "waiting", "label": "Waiting"}, {"id": "done", "label": "Done"}, {"id": "suggested", "label": "Suggested"}],
                 "empty": {"title": "Nothing to do", "subtitle": "Type + and a todo to add one"}},
                {"id": "meetings", "title": "Meetings", "placeholder": "Filter", "layout": "list-preview"},
                {"id": "jira", "title": "Jira sprint", "placeholder": "Search tasks", "layout": "list-preview"},
                {"id": "ask", "title": "Ask Katniss", "placeholder": "Ask a follow-up", "layout": "detail", "icon": "sparkles"},
                {"id": "calls", "title": "Calls", "placeholder": "Filter meetings", "layout": "list-detail", "icon": "mic"},
                {"id": "meeting", "title": "Meeting", "placeholder": "Filter the transcript", "layout": "detail", "icon": "mic"},
                {"id": "note", "title": "Meeting note", "placeholder": "", "layout": "detail", "icon": "pencil"}]})
for line in rfile:
    msg = json.loads(line)
    ev = msg.get("event")
    if ev == "ext_view_open" and open_v5(msg):
        continue
    if ev == "ext_view_query" and sessions.get(msg["view_session"]) == "meeting":
        meeting(msg["view_session"], details[msg["view_session"]].get("id", "m1"), msg.get("text") or "")
        continue
    if ev == "ext_view_query" and sessions.get(msg["view_session"]) in ("ask", "calls", "note"):
        continue
    if ev == "ext_action" and action_v5(msg):
        continue
    if ev == "ext_preview_request" and msg["row_id"] in ("m1", "m2", "m3"):
        row_ = next(c for c in CALLS if c["id"] == msg["row_id"])
        send({"op": "ext_preview", "request_id": msg["request_id"], "preview": {"type": "markdown", "title": row_["title"],
              "markdown": "8 min · " + row_["subtitle"] + "\n\n↵ opens the meeting."}})
        continue
    if ev == "ext_view_close":
        sessions.pop(msg["view_session"], None)
        continue
    if ev == "ext_view_open":
        sessions[msg["view_session"]] = True
        if msg.get("view_id") == "meetings":
            push_meetings(msg["view_session"])
        elif msg.get("view_id") == "jira":
            sessions[msg["view_session"]] = "jira"
            push_jira(msg["view_session"])
        else:
            push(msg["view_session"])
    elif ev == "ext_view_query":
        if sessions.get(msg["view_session"]) == "jira":
            push_jira(msg["view_session"])
        else:
            push(msg["view_session"])
    elif ev == "ext_preview_request":
        preview(msg["request_id"], msg["row_id"], msg.get("view_session"))
    elif ev == "ext_action":
        if msg["action_id"] == "done":
            send({"op": "ext_toast", "text": "Marked done", "action": {"id": "undo", "label": "Undo", "keys": "ctrl+z"}})
        elif msg["action_id"] == "edit":
            sessions["edit"] = True
        elif msg["action_id"] == "jira-save":
            send({"op": "ext_toast", "text": "Prepared " + json.dumps(msg.get("form"), sort_keys=True)})
        for sn in list(sessions):
            if sn != "edit" and sessions[sn] in (True, "jira"):
                (push_jira if sessions[sn] == "jira" else push)(sn)
