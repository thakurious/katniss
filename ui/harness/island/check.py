#!/usr/bin/env python3
"""Island checks on the offscreen harness (PHASE9-PLAN.md P2):
    python3 -I ui/harness/island/check.py
Each state's shape: size, centering under the bar, the split bubble, alert expand and settle,
reduce motion. Pictures land in ui/harness/out/island-*.png."""
import json, pathlib, re, subprocess, sys

here = pathlib.Path(__file__).resolve().parent
out = subprocess.run([str(here / "run.sh")], capture_output=True, text=True).stdout
st = {}
for line in out.splitlines():
    m = re.search(r"HARNESS (\S+) (\{.*\})", line)
    if m:
        st[m.group(1)] = json.loads(m.group(2))
actions = [json.loads(m.group(1)) for m in re.finditer(r"HARNESS action (\{.*\})", out)]
console_clicks = [json.loads(m.group(1)) for m in re.finditer(r"HARNESS console-click (\{.*\})", out)]
console_actions = next((json.loads(m.group(1)) for m in re.finditer(r"HARNESS console-actions (\[.*\])", out)), None)
deck = next((json.loads(m.group(1)) for m in re.finditer(r"HARNESS deck (\{.*\})", out)), {})
peek = next((json.loads(m.group(1)) for m in re.finditer(r"HARNESS mini-peek (\{.*\})", out)), {})
review_hover = next((json.loads(m.group(1)) for m in re.finditer(r"HARNESS review-hover (\{.*\})", out)), {})
waiting_click = next((json.loads(m.group(1)) for m in re.finditer(r"HARNESS waiting-click (\{.*\})", out)), {})
chips = {m.group(1): json.loads(m.group(2)) for m in re.finditer(r"HARNESS (\S+)-chip (\{.*\})", out)}
noise = [l for l in out.splitlines() if "HARNESS" not in l and "Totals" not in l and "PASS" not in l and "Start testing" not in l and "Config:" not in l and "tst_" not in l]

def centered(s):
    total = s["w"] + (s["bubble"] + 6 if s["bubble"] else 0)
    return abs(s["x"] + total / 2 - s["viewWidth"] / 2) <= 1

checks = [
    ("no activity: nothing mapped", lambda s: s["hidden"]["mapped"] is False and s["hidden"]["h"] == 0),
    ("one activity: a 30 px compact pill, centered", lambda s: s["compact"]["mode"] == "compact" and s["compact"]["h"] == 30 and 168 <= s["compact"]["w"] <= 340 and centered(s["compact"])),
    ("a countdown ticks only while one is shown", lambda s: s["compact"]["counting"] is True and s["hidden"]["counting"] is False),
    ("two activities: split with a 30 px bubble, centered together", lambda s: s["split"]["mode"] == "split" and s["split"]["bubble"] == 30 and centered(s["split"])),
    ("expanded: 380 wide, title + bar + buttons + the other line", lambda s: s["expanded"]["mode"] == "expanded" and s["expanded"]["w"] == 380 and s["expanded"]["h"] >= 110 and centered(s["expanded"])),
    ("an alert expands by itself", lambda s: s["alert"]["mode"] == "expanded" and s["alert"]["alert"] == "timer:7"),
    ("and settles back to compact after 4 s", lambda s: s["alert-settled"]["mode"] == "compact" and s["alert-settled"]["alert"] == ""),
    ("more than two: still split (the rest counted)", lambda s: s["more"]["mode"] == "split"),
    ("the last one gone: it shrinks away and unmaps", lambda s: s["gone"]["mapped"] is False and s["gone"]["h"] == 0),
    ("a real click on Unlock reaches the action", lambda s: {"activity": "keylock", "action": "unlock"} in actions and chips["unlock"]["found"]),
    ("a real click on Pause, +1 min and Cancel reach it too", lambda s: [{"activity": "timer:7", "action": a} for a in ("pause", "add60", "cancel")] == [a for a in actions if a["activity"] == "timer:7"]),
    ("reduce motion: the final size at once", lambda s: s["reduced"]["h"] == 30 and s["reduced"]["mode"] == "compact"),
    # Her face (A17.12): one activity that changes shape, centered, each state its own size.
    ("her face: key down widens into the summoned bar", lambda s: s["voice-summoned"]["face"] == "summoned" and s["voice-summoned"]["mode"] == "voice"),
    ("listening: a 540 × 58 bar with the ribbon", lambda s: s["voice-listening"]["face"] == "listening" and s["voice-listening"]["w"] == 540 and s["voice-listening"]["h"] == 58 and centered(s["voice-listening"])),
    ("heard: one line taller, the cleanup's change shown", lambda s: s["voice-heard"]["face"] == "heard" and s["voice-heard"]["h"] > s["voice-listening"]["h"]),
    ("working: 560 wide with her step and the tool chips", lambda s: s["voice-working"]["face"] == "working" and s["voice-working"]["w"] == 560 and s["voice-working"]["h"] >= 72),
    ("speaking: her voice turns a finished turn into the speaking shape", lambda s: s["voice-speaking"]["voice"] == "done" and s["voice-speaking"]["face"] == "speaking"),
    ("asking: 580 wide with the choices", lambda s: s["voice-asking"]["face"] == "asking" and s["voice-asking"]["w"] == 580 and s["voice-asking"]["h"] >= 96),
    ("confirm: 600 wide with Send, Show, Cancel", lambda s: s["voice-confirm"]["face"] == "confirm" and s["voice-confirm"]["w"] == 600),
    ("work in flight: the folded pill names the one thread and its minutes",
     lambda s: s["voice-work-one"]["face"] == "folded" and s["voice-work-one"]["h"] == 34 and s["voice-work-one"]["workLine"] == "Analytics ETL health check · 3 min" and centered(s["voice-work-one"])),
    ("work in flight: several are counted, the one that needs you said",
     lambda s: s["voice-work-many"]["face"] == "folded" and s["voice-work-many"]["workLine"] == "2 running · 1 needs you" and s["voice-work-many"]["w"] <= 400),
    ("console: every control clicked and key pressed sends its action (tabs, thread card, yes/no, suggestion, Undo, voice, text size, contrast, keys, a / subcommand, dock, close)",
     lambda s: console_actions == ["tab:8", "newtab", "t3open:thr-1", "t3stop:thr-1", "send", "cancel", "suggest:Show its steps",
                                   "undo:7", "typedvoice:1", "text:1", "contrast:high", "newtab", "tab:8", "closetab:7", "say:hi",
                                   "say:/routine", "close", "mini:1", "dock:side", "close"] and all(c["found"] for c in console_clicks)),
    ("done: folds to a 34 px pill with the tick", lambda s: s["voice-done"]["face"] == "folded" and s["voice-done"]["h"] == 34 and s["voice-done"]["w"] < 400 and centered(s["voice-done"])),
    ("can't: the error shape", lambda s: s["voice-error"]["face"] == "error" and s["voice-error"]["w"] == 520),
    ("another activity rides in the bubble beside her", lambda s: s["voice-split"]["bubble"] == 30 and s["voice-split"]["face"] == "listening" and centered(s["voice-split"])),
    ("a timer beside her face is a row with its buttons, not a bubble nobody can press", lambda s: s["voice-timer-row"]["rows"] == 1 and s["voice-timer-row"]["bubble"] == 0 and s["voice-timer-row"]["face"] == "listening"),
    # Todo 730: several activities at once; what waits for the person is never hidden behind her working activity.
    ("a review waiting while she works: her face shrinks to one 34 px line and the Review row sits right under it, centered",
     lambda s: s["voice-review-working"]["shrunk"] is True and s["voice-review-working"]["face"] == "mini" and s["voice-review-working"]["h"] == 34
               and s["voice-review-working"]["rows"] == 1 and s["voice-review-working"]["rowsH"] == 44
               and 0 <= s["voice-review-working"]["rowsY"] - (s["voice-review-working"]["y"] + s["voice-review-working"]["h"]) <= 8 and centered(s["voice-review-working"])),
    ("the shrunk line still says what she does", lambda s: s["voice-review-working"]["miniText"] == "Reading today's Daybook."),
    ("while you talk: she listens in her line, the review and the recording's buttons in their rows, no bubble",
     lambda s: s["voice-review-listening"]["face"] == "mini" and s["voice-review-listening"]["miniText"] == "Listening" and s["voice-review-listening"]["rows"] == 2 and s["voice-review-listening"]["bubble"] == 0),
    ("when she herself asks for a yes her question stays in full, the review row under it",
     lambda s: s["voice-review-confirm"]["face"] == "confirm" and s["voice-review-confirm"]["shrunk"] is False and s["voice-review-confirm"]["rows"] == 1 and s["voice-review-confirm"]["w"] == 600),
    ("her answer being spoken shrinks too", lambda s: s["voice-review-done"]["shrunk"] is True and s["voice-review-done"]["rows"] == 1),
    ("four things wait: three rows and the rest counted, the surface already tall enough for them",
     lambda s: s["voice-review-many"]["waiting"] == 4 and s["voice-review-many"]["rows"] == 3
               and s["voice-review-many"]["rowsY"] + s["voice-review-many"]["rowsH"] <= s["voice-review-many"]["implicitH"]),
    ("a review waiting under a plain activity: that stays the pill, the review is a row, no bubble",
     lambda s: s["review-under-timer"]["mode"] == "compact" and s["review-under-timer"]["rows"] == 1 and s["review-under-timer"]["bubble"] == 0 and s["review-under-timer"]["shrunk"] is False),
    ("nothing waiting: no rows and her face as it was", lambda s: s["voice-listening"]["rows"] == 0 and s["voice-listening"]["shrunk"] is False and s["voice-listening"]["h"] == 58),
    ("buttons in the rows pressed with real clicks while she listens: Review, Later, Stop and Mark moment all reach their activity, and she goes on listening",
     lambda s: waiting_click.get("found") == {"Review": True, "Later": True, "Stop": True, "Mark moment": True}
               and [a["action"] for a in actions if a["activity"] == "katniss-review"][-2:] == ["review", "dismiss"]
               and [a["action"] for a in actions if a["activity"] == "katniss-recording"] == ["stop", "mark"]
               and waiting_click.get("voiceBefore") == "listening" and waiting_click.get("voiceAfter") == "listening" and waiting_click.get("face") == "mini"),
    ("nothing of her answer shows before her voice says it", lambda s: s["voice-before"]["shown"] == 0 and s["voice-before"]["face"] == "done"),
    ("her voice off: the answer shows whole at once, not after a wait", lambda s: s["voice-silent"]["shown"] == len("Three are in progress: meetings and discussions, the pacing report, and the export timeout.") and s["voice-silent"]["face"] == "done"),
    ("her words stream exactly as heard", lambda s: s["voice-stream-a"]["words"] == "Three are in progress:" and s["voice-stream-a"]["face"] == "speaking"),
    ("many lines of her words: the newest stay in view, the oldest scroll up", lambda s: s["voice-stream-long"]["newest"] is True and s["voice-stream-long"]["scrolled"] is True and s["voice-stream-long"]["face"] == "speaking"),
    ("a pause keeps what was said and the speaking shape", lambda s: s["voice-stream-b"]["words"].endswith("the pacing") and s["voice-stream-b"]["face"] == "speaking"),
    # Her console (A21): it replaces the face when there is something to show.
    ("console: a card 720 wide with its table, taller than her face, centered", lambda s: s["console-card"]["console"] == "card" and s["console-card"]["w"] == 720 and s["console-card"]["h"] > 300 and centered(s["console-card"])),
    ("console: her words show only as far as her voice has said them", lambda s: 20 <= s["console-reveal"]["revealed"].get("5:3", {}).get("n", -1) <= 22),
    ("console: then go on from there to the end, markup and all", lambda s: s["console-reveal-more"]["revealed"].get("5:3", {}).get("n", -1) == 53),
    ("her words follow their timeline between posts: at 350 ms the first point's word, not the second's",
     lambda s: s["console-plan"]["revealed"].get("5:9", {}).get("n", -1) == 5),
    # A28 (canvas "Katniss console: deck and minimized").
    ("deck: one card in front, the newest; the console as tall as it", lambda s: s["console-deck"]["deckCount"] == 3 and s["console-deck"]["front"] == 2 and s["console-deck"]["h"] < 260),
    ("deck: PgUp, Home, PgDn, End and one wheel notch each way move one card; a second notch in the same gesture doesn't",
     lambda s: deck.get("fronts") == [2, 1, 0, 1, 2, 1, 2] and deck.get("count") == 3),
    ("deck: a touchpad's scroll reaches it too (a WheelHandler takes only a mouse unless told)", lambda s: deck.get("touchpad") is True),
    ("minimized: a long question and her threads both fit in the pill, at most 460 wide",
     lambda s: s["voice-mini-long"]["miniFits"] is True and s["voice-mini-long"]["w"] <= 460),
    ("a request on its way: a fresh card listens in front of the last answer", lambda s: s["console-listening"]["deckCount"] == 2 and s["console-listening"]["front"] == 1),
    ("minimized: the pointer on her pill opens the console (peek:1), leaving it folds it (peek:0)",
     lambda s: peek.get("opened") == ["peek:1"] and peek.get("all", [])[-1:] == ["peek:0"]),
    ("a review waiting: the pointer on her minimized pill or on the Review row opens no console (no peek), and Review reaches its activity",
     lambda s: review_hover.get("onPill") == [] and review_hover.get("onRow") == [] and review_hover.get("rowY", 0) > 0
               and ["review"] == [a["action"] for a in actions if a["activity"] == "katniss-review"][:1]),
    ("a console already peeking: the pointer on the Review row does not fold it from under the button; leaving does",
     lambda s: review_hover.get("onRowWhilePeeking") == [] and review_hover.get("afterLeaving", [])[-1:] == ["peek:0"]),
    ("minimized at rest: a sliver of her light, 64 x 22", lambda s: s["voice-mini-rest"]["face"] == "mini" and s["voice-mini-rest"]["w"] == 64 and s["voice-mini-rest"]["h"] == 22),
    ("minimized, listening: one line, 34 high", lambda s: s["voice-mini-listening"]["face"] == "mini" and s["voice-mini-listening"]["h"] == 34 and s["voice-mini-listening"]["miniText"] == "Listening"),
    ("minimized, working: her step in the pill, her threads beside it, at most 460 wide",
     lambda s: s["voice-mini-working"]["face"] == "mini" and s["voice-mini-working"]["miniText"] == "Asking Jira" and s["voice-mini-working"]["w"] <= 460),
    ("minimized, her answer ready but not yet said: the pill holds a dot, never the whole answer; then it streams", lambda s: s["voice-mini-answer"]["miniText"] == "…" and s["voice-mini-answer-spoken"]["miniText"] == "You have three PRs"),
    ("minimized, she needs a yes: the question in the pill, nothing opens", lambda s: s["voice-mini-confirm"]["face"] == "mini" and s["voice-mini-confirm"]["miniText"] == "Merge PR 412 into main?" and s["voice-mini-confirm"]["console"] == ""),
    ("console: a live update of the same turn builds nothing again (no flicker)", lambda s: s["console-reveal-more"]["rowsBuilt"] == s["console-reveal"]["rowsBuilt"] >= 1),
    ("console: a turn she doesn't speak types its text in as it comes", lambda s: s["console-typed"]["revealed"].get("6:1", {}).get("n", -1) == 32),
    ("console: a preview on the visible tab", lambda s: s["console-preview"]["console"] == "card" and s["console-preview"]["h"] > 150),
    ("console: a routine's card is drawn, taller than her face", lambda s: s["console-routine"]["console"] == "card" and s["console-routine"]["h"] > 300),
    ("console: every routine in a line, what waits standing out", lambda s: s["console-routines"]["console"] == "card" and s["console-routines"]["h"] > 160),
    ("console: a table wider than 720 asks for 880", lambda s: s["console-wide"]["w"] == 880),
    ("console: nine tabs fit the width, the rest counted (+N)", lambda s: s["console-many"]["tabsAll"] == 9 and 1 <= s["console-many"]["tabsShown"] <= 4 and s["console-many"]["w"] == 720),
    ("console: the overview", lambda s: s["console-overview"]["console"] == "overview"),
    ("console: focus and the input line only when asked", lambda s: s["console-focus"]["consoleFocus"] is True and s["console-card"]["consoleFocus"] is False),
    ("reduce motion: her shape at once", lambda s: s["voice-reduced"]["w"] == 560 and s["voice-reduced"]["face"] == "working"),
]
failed = 0
for name, check in checks:
    try:
        ok = check(st)
    except KeyError as e:
        ok, name = False, name + f" (no state {e})"
    print(("ok   " if ok else "FAIL ") + name)
    failed += not ok
if noise:
    print("QML warnings/errors:\n  " + "\n  ".join(noise))
    failed += 1
if failed:
    print(json.dumps(st, indent=1))
sys.exit(1 if failed else 0)
