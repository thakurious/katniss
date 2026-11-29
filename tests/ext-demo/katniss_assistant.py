#!/usr/bin/env python3
"""Her screen in the offscreen harness (PLAN A17.5): a stand-in for `katniss panel-ext` that serves what its assistant
module really sends (`assistant-fixture.json`, written and checked by `the_harness_fixture_is_what_this_module_sends`),
and posts her Island activity (`katniss.voice`) with the mic's or her voice's levels, so the panel's filament moves.

The conversation page follows what is typed in its field: `working`, `asking` or `speaking` (any other text: the
confirm page). The list view listens (the mic's ribbon); a conversation page shows her state.

    katniss_assistant.py [socket]
"""
import json, math, os, socket, sys, threading, time

here = os.path.dirname(os.path.abspath(__file__))
fx = json.load(open(os.path.join(here, "assistant-fixture.json")))
path = sys.argv[1] if len(sys.argv) > 1 else os.path.join(os.environ.get("XDG_RUNTIME_DIR", "/tmp"), "katniss-panel", "katniss-paneld.sock")
s = socket.socket(socket.AF_UNIX)
s.connect(path)
rfile = s.makefile("r")
lock = threading.Lock()
n = [0]
levels = [""]  # "mic", "speech" or "" (none)


def send(obj):
    n[0] += 1
    obj["id"] = n[0]
    with lock:
        s.sendall((json.dumps(obj) + "\n").encode())


def island(state, text, **more):
    v = {"state": state, "text": text, "conversation": 12, "buttons": [], "choices": [], "tools": [], "steps": []}
    v.update(more)
    send({"op": "island_post", "activity": {"id": "katniss.voice", "icon": "audio-lines", "title": text or "Katniss",
                                             "priority": 95, "actions": [], "voice": v}})


def pump():
    t = 0.0
    while True:
        time.sleep(0.033)
        t += 0.033
        if levels[0]:
            lv = max(0.0, min(1.0, 0.45 + 0.35 * math.sin(t * 7.3) * math.sin(t * 2.1) + 0.15 * math.sin(t * 17)))
            send({"op": "voice_level", "source": levels[0], "level": lv})


threading.Thread(target=pump, daemon=True).start()
send({"op": "hello", "protocol": 4, "client": "extension", "pid": os.getpid()})
send({"op": "ext_register", "ext": "katniss", "name": "Work", "version": "1", "icon": "book",
      "commands": [fx["command"]], "sources": [], "views": fx["views"]})
send({"op": "subscribe", "topics": ["island"]})
views = {}


def page(session, which):
    p = fx["pages"][which]
    send({"op": "ext_view_detail", "view_session": session, "preview": p["preview"], "actions": p["actions"], "status": p["status"]})


def show(session, text):
    which = {"working": "working", "asking": "asking"}.get(text.strip(), "confirm")
    page(session, which)
    if text.strip() == "speaking":
        levels[0] = "speech"
        island("done", "Here's the note for Jazer, with today's three points.")
    elif which == "working":
        levels[0] = ""
        island("working", "Writing it for Jazer.", tools=[{"name": "Daybook", "icon": "calendar", "done": True}, {"name": "Slack", "icon": "message-square", "done": False}])
    elif which == "asking":
        levels[0] = ""
        island("asking", "Send the draft, or yesterday's?", choices=["The draft", "Yesterday's", "Write today's now"])
    else:
        levels[0] = ""
        island("confirm", "Here's the note for Jazer.", proposal="Send this to Jazer on Slack?", buttons=["send", "show", "cancel"])


for line in rfile:
    try:
        msg = json.loads(line)
    except ValueError:
        continue
    ev = msg.get("event")
    if ev == "ext_view_open":
        session, view = msg.get("view_session"), msg.get("view_id")
        views[session] = view
        if view == "assistant":
            levels[0] = "mic"
            island("listening", "Listening…", buttons=["stop"])
            send({"op": "ext_view_rows", "view_session": session, "rows": fx["rows"], "status": "3 conversations this week"})
        elif view == "conversation":
            show(session, "")
    elif ev == "ext_view_query":
        session = msg.get("view_session")
        if views.get(session) == "conversation":
            show(session, msg.get("text", ""))
        elif views.get(session) == "assistant":
            send({"op": "ext_view_rows", "view_session": session, "rows": fx["rows"], "status": "3 conversations this week"})
    elif ev == "ext_preview_request":
        send({"op": "ext_preview", "request_id": msg.get("request_id"), "preview": fx["pages"]["confirm"]["preview"]})
