#!/usr/bin/env python3
"""A17 spike S1, accuracy half: record spoken requests, then see what each speech-to-text engine heard.

    scripts/a17-voice-requests.py list                 # the requests, filled with your names, projects and Jira keys
    scripts/a17-voice-requests.py record [--free 3]    # say each one; Enter starts, Enter stops (resumes where you left)
    scripts/a17-voice-requests.py analyze              # run the engines, score them, write results.md
    scripts/a17-voice-requests.py rescore --tag X      # re-apply the cleanup and scoring to saved transcripts

The requests come from templates filled at run time from katnissd (followed Slack people, projects, the sprint's Jira
keys, recent PRs) over a read-only agent connection, so no names live in this repo. Clips and results go to
~/.local/share/katniss/voice-bench/<session>/ (0700, files 0600): they are your voice, keep them out of the repo.
Scoring per engine: key terms heard (alternatives with "|", e.g. "25|twenty five"), names heard (fuzzy, as speech
mangles them), time from the end of speech to text with the model already loaded (warm) and from a cold start.
Meaning is judged by reading results.md. Stdlib only.
"""
import argparse
import difflib
import importlib.util
import json
import os
import re
import signal
import statistics
import subprocess
import sys
import time
import wave

HOME = os.path.expanduser("~")
ROOT = os.path.join(HOME, ".local/share/katniss/voice-bench")
SOCK = os.path.join(os.environ.get("XDG_RUNTIME_DIR", f"/run/user/{os.getuid()}"), "katniss/katnissd.sock")
HERE = os.path.dirname(os.path.abspath(__file__))

# (id, language, what to say, reference in Latin script, key terms, name slots). {P1}… are filled from katnissd.
TEMPLATES = [
    ("en01", "English", "Start a 25 minute timer for code review.", None, ["25|twenty five", "timer", "code review"], []),
    ("en02", "English", "Mark the task for the authentication feature done.", None, ["authentication", "done"], []),
    ("en03", "English", "Send a message to {P1} on Slack with today's Daybook report.", None,
     ["slack", "daybook|day book", "today"], ["P1"]),
    ("en04", "English", "What did {P2} say about the release yesterday?", None, ["release", "yesterday"], ["P2"]),
    ("en05", "English", "Add a todo to follow up on PR {PR_SAY} by Friday.", "Add a todo to follow up on PR {PR} by Friday.",
     ["todo|to do", "follow up|follow-up", "{PR_KEYS}", "friday"], []),
    ("en06", "English", "Log one hour thirty minutes on {JIRA_SAY} for sprint planning.",
     "Log one hour thirty minutes on {JIRA} for sprint planning.",
     ["one hour|1 hour|an hour|1h|1:30|1.5", "thirty|30|1:30", "{JIRA_KEYS}", "sprint planning"], []),
    ("en07", "English", "Turn on night light and do not disturb.", None, ["night light|nightlight", "do not disturb"], []),
    ("en08", "English", "Open the Jira sprint view.", None, ["jira", "sprint"], []),
    ("en09", "English", "Start recording this call.", None, ["start", "recording", "call"], []),
    ("en10", "English", "Search my files for the invoice from March.", None, ["search", "files", "invoice", "march"], []),
    ("hg01", "Hinglish", "{P1} ko Slack pe message bhej do ki build ready hai.", None,
     ["slack", "message", "build", "ready"], ["P1"]),
    ("hg02", "Hinglish", "Aaj ka Daybook {P3} ko bhej do.", None, ["daybook|day book", "bhej|send"], ["P3"]),
    ("hg03", "Hinglish", "Authentication wala task done mark kar do.", None, ["authentication", "task", "done"], []),
    ("hg04", "Hinglish", "Kal {P2} ne {PROJECT_SAY} ke baare mein kya bola tha?",
     "Kal {P2} ne {PROJECT} ke baare mein kya bola tha?", ["{PROJECT_KEYS}", "kal|yesterday"], ["P2"]),
    ("hg05", "Hinglish", "Ek ghante ka timer laga do.", None, ["ek ghante|one hour|1 hour|an hour|1h", "timer"], []),
    ("hg06", "Hinglish", "{JIRA_SAY} ka status In Progress kar do.", "{JIRA} ka status In Progress kar do.",
     ["{JIRA_KEYS}", "in progress"], []),
    ("hg07", "Hinglish", "Mere aaj ke saare pending tasks batao.", None, ["pending", "task"], []),
    ("hg08", "Hinglish", "Meeting ki recording band kar do.", None, ["meeting", "recording", "band|stop"], []),
    ("hi01", "Hindi", "मेरे आज के काम की रिपोर्ट दिखाओ।", "mere aaj ke kaam ki report dikhao",
     ["report|रिपोर्ट", "aaj|today|आज", "kaam|work|काम"], []),
    ("hi02", "Hindi", "{P1} को संदेश भेजो कि मैं दस मिनट में आता हूँ।", "{P1} ko sandesh bhejo ki main das minute mein aata hoon",
     ["das|10|ten|दस", "minute|मिनट"], ["P1"]),
]

# The names set (`--set names`): one different person, project, Jira key or PR in each request, plus command words.
NAME_TEMPLATES = [
    ("n01", "English", "Send {P1} today's standup on Slack.", None, ["slack", "standup|stand up"], ["P1"]),
    ("n02", "English", "What did {P2} say yesterday?", None, ["yesterday"], ["P2"]),
    ("n03", "English", "Do I have anything pending from {P3}?", None, ["pending"], ["P3"]),
    ("n04", "English", "Message {P4} that the build is ready.", None, ["build", "ready"], ["P4"]),
    ("n05", "English", "Show my messages with {P5_FULL} from this week.", None, ["messages", "this week"], ["P5"]),
    ("n06", "English", "Ask {P6} to review PR {PR2_SAY}.", "Ask {P6} to review PR {PR2}.", ["review", "{PR2_KEYS}"], ["P6"]),
    ("n07", "English", "When did I last talk to {P7}?", None, ["talk|talked|spoke"], ["P7"]),
    ("n08", "English", "Remind me to call {P8} tomorrow.", None, ["call", "tomorrow"], ["P8"]),
    ("n09", "English", "Move {J2_SAY} to in progress.", "Move {J2} to in progress.", ["{J2_KEYS}", "in progress"], []),
    ("n10", "English", "Log two hours on {J3_SAY}.", "Log two hours on {J3}.", ["{J3_KEYS}", "two hours|2 hours"], []),
    ("n11", "English", "What's left in the sprint for {PR2J_SAY}?", "What's left in the sprint for {PR2J}?",
     ["{PR2J_KEYS}", "sprint"], []),
    ("n12", "English", "Show me what I did in {PR3J_SAY} this week.", "Show me what I did in {PR3J} this week.",
     ["{PR3J_KEYS}", "this week"], []),
    ("n13", "English", "Open the Inbox in Katniss.", None, ["inbox", "katniss-panel"], []),
    ("n14", "English", "Turn on keep awake for an hour.", None, ["keep awake", "hour"], []),
    ("n15", "English", "Paste the link I copied from GitHub this morning.", None, ["link", "github", "morning"], []),
]

ENGINES = {
    "turbo-en-short+names": ("turbo-en-ctx", True),   # whisper large-v3-turbo, English, window cut to the clip, name prompt
    "turbo-en-short": ("turbo-en-ctx", False),        # the same without the name prompt
    "parakeet-v3": ("parakeet", False),               # voxtype's ONNX build, CPU
    "turbo-auto-short": ("turbo-auto-ctx", False),    # language detected per clip (Hindi comes out in Devanagari)
    "turbo-hi-short": ("turbo-hi-ctx", False),        # forced Hindi: Hinglish in Devanagari, English words kept or transliterated
    "turbo-auto-short+names": ("turbo-auto-ctx", True),
    "turbo-en-pad3": ("turbo-en-ctx3", False),        # English, window = clip + 3 s, no fallback loops (-mc 0)
    "turbo-en-pad3+names": ("turbo-en-ctx3", True),
    "turbo-en-full+names": ("turbo-en-full-p", True),  # English, the whole 30 s window (slower, no truncation)
}
# Words a request is likely to contain besides names: the cleanup snaps near-misses ("Zira", "light light") to them.
COMMAND_WORDS = ["Jira", "Slack", "Daybook", "Katniss", "Katniss", "Island", "Inbox", "todo", "sprint", "standup",
                 "night light", "do not disturb", "keep awake", "timer", "recording", "meeting", "worklog", "Obsidian"]
DEFAULT_ENGINES = "turbo-en-short,turbo-en-short+names,turbo-en-full+names"


# ---------- katnissd, read-only ----------

def daemon_data():
    import socket
    s = socket.socket(socket.AF_UNIX)
    s.connect(SOCK)
    f = s.makefile("rw")
    n = [0]

    def call(op, **p):
        n[0] += 1
        f.write(json.dumps({"id": n[0], "op": op, **p}) + "\n")
        f.flush()
        r = json.loads(f.readline())
        return r if r.get("ok") else {}
    call("hello", protocol=1, client="voice-bench", scope="agent", pid=os.getpid())
    convs = call("slack_followed").get("conversations", [])
    people = [c["name"].removeprefix("DM with ").strip() for c in sorted(convs, key=lambda c: -c.get("messages", 0))
              if c.get("kind") == "im" and c.get("name", "").startswith("DM with ")]
    people = [p for p in people if len(p.split()[0]) > 2] or ["Jazer", "Simon", "Robin"]
    issues = call("jira_issues").get("issues", [])
    keys = [i["key"] for i in issues if i.get("status") not in ("Done", "Done/Prod")] or ["AD-2320"]
    prs = [p["number"] for p in call("prs_list", limit=10).get("prs", []) if p.get("number")] or [1510]
    projects = [p["name"] for p in call("projects_list").get("projects", [])]
    project = next((p for p in projects if p == "acme-platform"), projects[0] if projects else "katniss")
    return {"people": people, "jira": keys, "prs": prs, "projects": projects, "project": project}


def number_words(n):
    ones = "zero one two three four five six seven eight nine ten eleven twelve thirteen fourteen fifteen sixteen " \
           "seventeen eighteen nineteen".split()
    tens = "_ _ twenty thirty forty fifty sixty seventy eighty ninety".split()
    if n < 20:
        return ones[n]
    if n < 100:
        return tens[n // 10] + ("" if n % 10 == 0 else " " + ones[n % 10])
    return number_words(n // 100) + " " + ("hundred" if n % 100 == 0 else number_words(n % 100) if n % 100 >= 10
                                           else "oh " + ones[n % 100])


def key_forms(key):
    """AD-2320 -> how to say it, and the ways a transcript may write it."""
    letters, num = (key.split("-") + [""])[:2]
    num = int(num) if num.isdigit() else 0
    say = " ".join(letters) + " " + (number_words(num // 100) + " " + number_words(num % 100) if num >= 1000 else
                                     number_words(num))
    return say.strip(), f"{key}|{letters} {num}|{letters}{num}|{num}"


def project_forms(name):
    return name.replace("-", " "), f"{name}|{name.replace('-', ' ')}|{name.replace('-', '')}"


def fill(data, which="main"):
    if which == "names":
        return fill_names(data)
    p = [x.split()[0] for x in data["people"]] + ["Jazer", "Simon", "Robin"]
    jira, pr = data["jira"][0], data["prs"][0]
    letters, num = (jira.split("-") + [""])[:2]
    num = int(num) if num.isdigit() else 0
    jira_say = " ".join(letters) + " " + (number_words(num // 100) + " " + number_words(num % 100) if num >= 1000 else
                                          number_words(num))
    pr_say = number_words(pr // 100) + " " + number_words(pr % 100) if pr >= 1000 else number_words(pr)
    proj = data["project"]
    v = {
        "P1": p[0], "P2": p[1], "P3": p[2],
        "JIRA": jira, "JIRA_SAY": jira_say.strip(), "JIRA_KEYS": f"{jira}|{letters} {num}|{letters}{num}|{num}",
        "PR": str(pr), "PR_SAY": pr_say, "PR_KEYS": f"{pr}|{pr_say}|{pr // 100} {pr % 100}",
        "PROJECT": proj, "PROJECT_SAY": proj.replace("-", " "),
        "PROJECT_KEYS": f"{proj}|{proj.replace('-', ' ')}|{proj.replace('-', '')}",
    }
    out = []
    for rid, lang, say, ref, keys, names in TEMPLATES:
        out.append({"id": rid, "lang": lang, "say": say.format(**v), "ref": (ref or say).format(**v),
                    "keys": [k.format(**v) for k in keys], "names": [v[n] for n in names]})
    vocab = data["people"][:16] + [proj] + data["projects"][:10] + data["jira"][:10] + \
        ["Katniss", "Katniss", "Daybook", "Slack", "Jira"]
    return out, ", ".join(dict.fromkeys(vocab))


def fill_names(data):
    people = (data["people"] + ["Jazer Ross", "Simon Turner", "Robin Stone"]) * 2
    keys = (data["jira"] * 3)[:3]
    prs = (data["prs"] * 2)[:2]
    projects = [x for x in data["projects"] if x != data["project"]] or [data["project"]]
    projects = (projects * 2)[:2]
    v = {f"P{i + 1}": people[i].split()[0] for i in range(8)}
    v["P5_FULL"] = people[4]
    for i, k in ((2, keys[1]), (3, keys[2])):
        v[f"J{i}"] = k
        v[f"J{i}_SAY"], v[f"J{i}_KEYS"] = key_forms(k)
    pr = prs[1]
    v.update({"PR2": str(pr), "PR2_SAY": number_words(pr // 100) + " " + number_words(pr % 100) if pr >= 1000
              else number_words(pr), "PR2_KEYS": f"{pr}|{pr // 100} {pr % 100}"})
    for slot, name in (("PR2J", projects[0]), ("PR3J", projects[1])):
        v[slot] = name
        v[f"{slot}_SAY"], v[f"{slot}_KEYS"] = project_forms(name)
    out = []
    for rid, lang, say, ref, keys_, names in NAME_TEMPLATES:
        out.append({"id": rid, "lang": lang, "say": say.format(**v), "ref": (ref or say).format(**v),
                    "keys": [k.format(**v) for k in keys_], "names": [v[n] for n in names]})
    used = people[:8] + projects + keys
    vocab = used + data["people"][:16] + data["projects"][:10] + data["jira"][:10] + \
        ["Katniss", "Katniss", "Daybook", "Slack", "Jira"]
    return out, ", ".join(dict.fromkeys(vocab))


# ---------- record ----------

def session_dir(args, new=False):
    os.makedirs(ROOT, mode=0o700, exist_ok=True)
    if args.dir:
        return args.dir
    # Only session folders (YYYYmmdd-HHMM): other folders here, such as voice samples, are never resumed into.
    existing = sorted(d for d in os.listdir(ROOT) if re.fullmatch(r"\d{8}-\d{4}", d) and os.path.isdir(os.path.join(ROOT, d)))
    if existing and not new:
        return os.path.join(ROOT, existing[-1])
    return os.path.join(ROOT, time.strftime("%Y%m%d-%H%M"))


def seconds(path):
    with wave.open(path) as w:
        return w.getnframes() / w.getframerate()


def record_one(path):
    proc = subprocess.Popen(["pw-record", "--rate", "16000", "--channels", "1", "--format", "s16", path],
                            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    time.sleep(0.4)  # pw-record needs ~0.3 s before audio flows: say "recording" only once it does
    try:
        input("   ● recording… say it, then press Enter ")
    finally:
        proc.send_signal(signal.SIGINT)
        proc.wait(timeout=5)
    return seconds(path)


def cmd_record(args):
    os.umask(0o077)
    sdir = session_dir(args)
    reqs_path = os.path.join(sdir, "requests.json")
    if not args.dir and os.path.exists(reqs_path) and json.load(open(reqs_path)).get("set", "main") != args.set:
        sdir = os.path.join(ROOT, time.strftime("%Y%m%d-%H%M"))  # another set: a session of its own
        reqs_path = os.path.join(sdir, "requests.json")
    os.makedirs(sdir, exist_ok=True)
    if os.path.exists(reqs_path):
        doc = json.load(open(reqs_path))
    else:
        reqs, vocab = fill(daemon_data(), args.set)
        doc = {"set": args.set, "requests": reqs, "vocab": vocab, "source": subprocess.run(
            ["pactl", "get-default-source"], capture_output=True, text=True).stdout.strip()}
        for i in range(args.free if args.set == "main" else 0):
            doc["requests"].append({"id": f"free{i + 1:02d}", "lang": "yours", "say": "(anything you would really ask)",
                                    "ref": None, "keys": [], "names": []})
        json.dump(doc, open(reqs_path, "w"), indent=1, ensure_ascii=False)
    print(f"Saving to {sdir}\nMic: {doc.get('source') or 'the default source'} (change it in the sound settings first "
          "if you want another).\nFor each request: read it once, then press Enter, say it naturally, press Enter.\n"
          "After each: Enter = next, r = redo, p = play it back, s = skip, q = quit (run again to resume).\n")
    reqs = doc["requests"]
    for i, r in enumerate(reqs):
        clip = os.path.join(sdir, r["id"] + ".wav")
        if os.path.exists(clip):
            continue
        while True:
            print(f"[{i + 1}/{len(reqs)}] {r['lang']}:  {r['say']}")
            choice = input("   Enter to start (s skip, q quit) ").strip().lower()
            if choice == "q":
                return print("Stopped. Run `record` again to continue where you left off.")
            if choice == "s":
                break
            secs = record_one(clip)
            print(f"   {secs:.1f} s recorded" + ("  (very short: was the mic on?)" if secs < 0.6 else ""))
            if r["lang"] == "yours":  # asked after every take, so a redo gets its own words
                r["ref"] = input("   Type what you said: ").strip()
                r["names"] = [n.strip() for n in input("   Names in it (comma-separated, blank for none): ").split(",")
                              if n.strip()]
                json.dump(doc, open(reqs_path, "w"), indent=1, ensure_ascii=False)
            a = input("   Enter = next, r = redo, p = play ").strip().lower()
            while a == "p":
                subprocess.run(["pw-play", clip])
                a = input("   Enter = next, r = redo, p = play ").strip().lower()
            if a != "r":
                break
            os.remove(clip)
    print(f"\nAll recorded. Next: {sys.argv[0]} analyze")


# ---------- analyze ----------

def norm(text):
    text = text.lower().replace("-", " ").replace("’", "'")
    text = re.sub(r"[^\w\s:.']", " ", text).replace(".", " ")
    words = [re.sub(r"'s$|'$", "", w) for w in text.split()]  # "today's" counts as "today"
    return " " + " ".join(words) + " "


def has_term(text, alternatives):
    t = norm(text)
    for a in alternatives.split("|"):
        a = norm(a).strip()
        if a and (f" {a} " in t or f" {a}s " in t):  # a plain plural counts ("invoices")
            return True
    return False


# ---------- the cleanup that would run before Claude sees the words ----------

def drop_repeats(text):
    """Whisper with a short window or a prompt can loop: the same sentence, or the same word, again and again."""
    out = []
    for sentence in re.split(r"(?<=[.?!])\s+", text.strip()):
        if out and norm(sentence) == norm(out[-1]):
            continue
        out.append(sentence)
    text = " ".join(out)
    # A loop is one word said 3+ times ("meeting, meeting, meeting") or a run of 3-12 words said 2+ times. A word said
    # twice is left alone: people say "very very", and "light light" may be "night light" for snap() to fix.
    while True:
        new = re.sub(r"\b(\S+?)(?:[\s,]+\1\b){2,}", r"\1", text, flags=re.I)
        new = re.sub(r"\b((?:\S+\s+){2,11}?\S+?)(?:[\s,]+\1\b)+", r"\1", new, flags=re.I)
        if new == text:
            return text
        text = new


def snap(text, vocab):
    """Replace near-misses of known words with the word: names, projects, Jira keys, command words."""
    words = text.split()
    keys = [v for v in vocab if re.fullmatch(r"[A-Z][A-Z0-9]{0,6}-\d+", v)]
    for i, w in enumerate(words):  # a number that is exactly one known Jira key's number ("ARI 23-20", "2320")
        digits = re.sub(r"\D", "", w)
        if len(digits) >= 3:
            match = [k for k in keys if k.split("-")[1] == digits]
            if len(match) == 1 and match[0] not in text:
                lead = 1 if i > 0 and re.fullmatch(r"[A-Za-z]{1,4}", words[i - 1]) else 0
                words[i - lead:i + 1] = [match[0] + re.sub(r"[\w-]+$", "", w)]
                return snap(" ".join(words), vocab)
    text = " ".join(words)
    hyphenated = {v.lower() for v in vocab if "-" in v}
    text = " ".join(w if re.sub(r"\W+$", "", w).lower() in hyphenated else re.sub(r"(?<=[A-Za-z])-(?=[A-Za-z])", " ", w)
                    for w in text.split())
    for term in sorted({v for v in vocab if v not in keys and len(v) >= 4}, key=len, reverse=True):
        if norm(term) in norm(text):
            continue
        n = len(term.split())
        toks = text.split()
        for i in range(len(toks) - n + 1):
            window = " ".join(toks[i:i + n])
            core = re.sub(r"^\W+|\W+$|'s$", "", window)
            if not core or core.lower() == term.lower():
                continue
            ratio = difflib.SequenceMatcher(None, core.lower(), term.lower()).ratio()
            if n > 1:  # "light light" -> "night light": several words must be nearly the same
                ok = ratio >= 0.9
            else:  # one word: only what whisper took for a name (capitalized, not starting a sentence)
                starts = i == 0 or re.search(r"[.?!]$", toks[i - 1])
                ok = core[:1].isupper() and not starts and (ratio >= 0.72 or sounds_alike(core, term))
            if ok:
                toks[i:i + n] = [window.replace(core, term)]
                text = " ".join(toks)
                break
    return text


def sounds_alike(a, b):
    """Same consonants in the same order after the first letter, e.g. Jazair / Jazer (j-z-r)."""
    def skeleton(w):
        w = re.sub(r"[^a-z]", "", w.lower())
        return w[:1] + re.sub(r"[aeiouyhw]", "", w[1:]) if w else ""
    sa, sb = skeleton(a), skeleton(b)
    return len(sb) >= 3 and sa == sb


def cleanup(text, vocab):
    return snap(drop_repeats(text), vocab)


def has_name(text, name):
    want = name.lower()
    words = [w.removesuffix("'s") for w in norm(text).split()]
    return any(difflib.SequenceMatcher(None, want, w).ratio() >= 0.8 for w in words)


def load_bench():
    spec = importlib.util.spec_from_file_location("bench", os.path.join(HERE, "a17-stt-bench.py"))
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def parakeet_load_time(clip, bench):
    p = subprocess.run([bench.VOXTYPE_ONNX, "-v", "--model", "parakeet-tdt-0.6b-v3-int8", "transcribe", "--engine",
                        "parakeet", clip], capture_output=True, text=True)
    m = re.search(r"model loaded in ([\d.]+)s", p.stdout + p.stderr)
    return float(m.group(1)) if m else None


def cmd_analyze(args):
    os.umask(0o077)
    sdir = session_dir(args)
    doc = json.load(open(os.path.join(sdir, "requests.json")))
    bench = load_bench()
    vocab_terms = vocabulary(doc)
    only = tuple(args.only.split(",")) if args.only else None
    rows = []
    load = None
    for r in doc["requests"]:
        clip = os.path.join(sdir, r["id"] + ".wav")
        if not os.path.exists(clip) or not r.get("ref") or (only and not r["id"].startswith(only)):
            continue
        secs = seconds(clip)
        for label in args.engines.split(","):
            engine, with_names = ENGINES[label]
            make, can_warm = bench.ENGINES[engine](doc["vocab"] if with_names else None)
            cold, text = bench.run(make([clip], secs))
            if can_warm:
                four, _ = bench.run(make([clip] * 4, secs))
                warm = max(0.0, (four - cold) / 3)
            else:
                load = load if load is not None else parakeet_load_time(clip, bench)
                warm = max(0.0, cold - load) if load else None
            row = score(r, text, vocab_terms)
            row.update({"secs": round(secs, 1), "engine": label, "cold": round(cold, 2),
                        "warm": None if warm is None else round(warm, 2)})
            rows.append(row)
            print(f"{r['id']:7} {label:22} warm {row['warm']!s:5} keys {row['keys_hit']}/{row['keys']} "
                  f"names {row['names_hit']}/{row['names']} | {row['text'][:70]}", flush=True)
    report(sdir, args.tag, rows, args.engines.split(","))


def vocabulary(doc):
    terms = [v.strip() for v in doc["vocab"].split(",") if v.strip()] + COMMAND_WORDS
    return terms + [v.split()[0] for v in terms if " " in v and v[0].isupper() and v not in COMMAND_WORDS]


def score(r, raw, vocab_terms):
    text = cleanup(raw, vocab_terms)
    keys = [has_term(text, k) for k in r["keys"]]
    names = [has_name(text, n) for n in r["names"]]
    return {"id": r["id"], "lang": r["lang"], "ref": r["ref"], "text": text, "raw": raw,
            "raw_hits": sum(has_term(raw, k) for k in r["keys"]) + sum(has_name(raw, n) for n in r["names"]),
            "keys_hit": sum(keys), "keys": len(keys), "names_hit": sum(names), "names": len(names),
            "missed": [k for k, ok in zip(r["keys"], keys) if not ok] + [n for n, ok in zip(r["names"], names) if not ok]}


def cmd_rescore(args):
    """Apply the current cleanup and scoring to a run's saved raw transcripts: no engine runs again."""
    sdir = session_dir(args)
    doc = json.load(open(os.path.join(sdir, "requests.json")))
    by_id = {r["id"]: r for r in doc["requests"]}
    tag = f"-{args.tag}" if args.tag else ""
    old = json.load(open(os.path.join(sdir, f"results{tag}.json")))
    rows = []
    for x in old:
        row = score(by_id[x["id"]], x["raw"], vocabulary(doc))
        row.update({k: x[k] for k in ("secs", "engine", "cold", "warm")})
        rows.append(row)
    report(sdir, args.tag, rows, list(dict.fromkeys(x["engine"] for x in rows)))


def report(sdir, tag, rows, engines):
    tag = f"-{tag}" if tag else ""
    json.dump(rows, open(os.path.join(sdir, f"results{tag}.json"), "w"), indent=1, ensure_ascii=False)
    lines = ["# Spoken requests: what each engine heard", "",
             "Scores are after the cleanup (repeats dropped, near-misses snapped to known words); 'raw' is before it.", "",
             "| Engine | Key terms | Names | All right | Raw terms+names | Warm p50 / p90 | Cold p50 |",
             "|---|---|---|---|---|---|---|"]
    for label in engines:
        rs = [x for x in rows if x["engine"] == label]
        if not rs:
            continue
        warm = sorted(x["warm"] for x in rs if x["warm"] is not None)
        p = (lambda q: f"{warm[min(len(warm) - 1, int(q * len(warm)))]:.2f}") if warm else (lambda q: "?")
        lines.append(f"| {label} | {sum(x['keys_hit'] for x in rs)}/{sum(x['keys'] for x in rs)} | "
                     f"{sum(x['names_hit'] for x in rs)}/{sum(x['names'] for x in rs)} | "
                     f"{sum(x['keys_hit'] == x['keys'] and x['names_hit'] == x['names'] for x in rs)}/{len(rs)} | "
                     f"{sum(x['raw_hits'] for x in rs)}/{sum(x['keys'] + x['names'] for x in rs)} | {p(0.5)} / {p(0.9)} s | "
                     f"{statistics.median(x['cold'] for x in rs):.2f} s |")
    for lang in ("English", "Hinglish", "Hindi", "yours"):
        part = [x for x in rows if x["lang"] == lang]
        if not part:
            continue
        lines += ["", f"## {lang}", ""]
        for rid in dict.fromkeys(x["id"] for x in part):
            first = next(x for x in part if x["id"] == rid)
            lines.append(f"**{rid}** ({first['secs']} s) said: {first['ref']}")
            for x in (x for x in part if x["id"] == rid):
                miss = f"  · missed: {', '.join(x['missed'])}" if x["missed"] else ""
                raw = f"  · raw: {x['raw']}" if x["raw"] != x["text"] else ""
                lines.append(f"- {x['engine']} ({x['warm']} s): {x['text']}{miss}{raw}")
            lines.append("")
    out = os.path.join(sdir, f"results{tag}.md")
    open(out, "w").write("\n".join(lines) + "\n")
    print("\n" + "\n".join(lines[:2 + 4 + len(engines)]) + f"\n\nFull results: {out}")


def cmd_list(args):
    reqs, vocab = fill(daemon_data(), args.set)
    for r in reqs:
        print(f"{r['id']:5} {r['lang']:8} {r['say']}")
    print(f"\nName prompt for whisper: {vocab}")


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)
    for name in ("list", "record", "analyze", "rescore"):
        sp = sub.add_parser(name)
        sp.add_argument("--dir", help="session folder (default: the newest under ~/.local/share/katniss/voice-bench)")
        if name in ("analyze", "rescore"):
            sp.add_argument("--tag", default="", help="results-<tag>.md instead of results.md")
        if name == "analyze":
            sp.add_argument("--engines", default=DEFAULT_ENGINES, help=f"comma-separated, from: {', '.join(ENGINES)}")
            sp.add_argument("--only", default="", help="request id prefixes, e.g. en,free")
        if name == "record":
            sp.add_argument("--free", type=int, default=3, help="extra requests of your own (you type what you said)")
            sp.add_argument("--new", action="store_true", help="start a new session instead of resuming the last one")
        if name in ("list", "record"):
            sp.add_argument("--set", choices=["main", "names"], default="main",
                            help="main: 20 requests in three languages; names: 15 English requests full of names and keys")
    args = ap.parse_args()
    if args.cmd == "record":
        if args.new:
            args.dir = session_dir(args, new=True)
        cmd_record(args)
    elif args.cmd == "analyze":
        cmd_analyze(args)
    elif args.cmd == "rescore":
        cmd_rescore(args)
    else:
        cmd_list(args)


if __name__ == "__main__":
    main()
