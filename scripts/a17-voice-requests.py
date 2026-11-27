#!/usr/bin/env python3
"""A17 spike S1, accuracy half: record spoken requests, then see what each speech-to-text engine heard.

    scripts/a17-voice-requests.py list                 # the requests, filled with your names, projects and Jira keys
    scripts/a17-voice-requests.py record [--free 3]    # say each one; Enter starts, Enter stops (resumes where you left)
    scripts/a17-voice-requests.py analyze              # run the engines, score them, write results.md

The requests come from templates filled at run time from almanacd (followed Slack people, projects, the sprint's Jira
keys, recent PRs) over a read-only agent connection, so no names live in this repo. Clips and results go to
~/.local/share/almanac/voice-bench/<session>/ (0700, files 0600): they are your voice, keep them out of the repo.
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
ROOT = os.path.join(HOME, ".local/share/almanac/voice-bench")
SOCK = os.path.join(os.environ.get("XDG_RUNTIME_DIR", f"/run/user/{os.getuid()}"), "almanac/almanacd.sock")
HERE = os.path.dirname(os.path.abspath(__file__))

# (id, language, what to say, reference in Latin script, key terms, name slots). {P1}… are filled from almanacd.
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

ENGINES = {
    "turbo-en-short+names": ("turbo-en-ctx", True),   # whisper large-v3-turbo, English, window cut to the clip, name prompt
    "turbo-en-short": ("turbo-en-ctx", False),        # the same without the name prompt
    "parakeet-v3": ("parakeet", False),               # voxtype's ONNX build, CPU
}


# ---------- almanacd, read-only ----------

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
    project = next((p for p in projects if p == "acme-platform"), projects[0] if projects else "almanac")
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


def fill(data):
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
        ["Almanac", "Trowel", "Daybook", "Slack", "Jira"]
    return out, ", ".join(dict.fromkeys(vocab))


# ---------- record ----------

def session_dir(args, new=False):
    os.makedirs(ROOT, mode=0o700, exist_ok=True)
    if args.dir:
        return args.dir
    existing = sorted(d for d in os.listdir(ROOT) if os.path.isdir(os.path.join(ROOT, d)))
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
    os.makedirs(sdir, exist_ok=True)
    reqs_path = os.path.join(sdir, "requests.json")
    if os.path.exists(reqs_path):
        doc = json.load(open(reqs_path))
    else:
        reqs, vocab = fill(daemon_data())
        doc = {"requests": reqs, "vocab": vocab, "source": subprocess.run(
            ["pactl", "get-default-source"], capture_output=True, text=True).stdout.strip()}
        for i in range(args.free):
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
    return " " + " ".join(re.sub(r"[^\w\s:.']", " ", text).replace(".", " ").split()) + " "


def has_term(text, alternatives):
    t = norm(text)
    return any(norm(a).strip() and norm(a) in t for a in alternatives.split("|"))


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
    rows = []
    load = None
    for r in doc["requests"]:
        clip = os.path.join(sdir, r["id"] + ".wav")
        if not os.path.exists(clip) or not r.get("ref"):
            continue
        secs = seconds(clip)
        for label, (engine, with_names) in ENGINES.items():
            make, can_warm = bench.ENGINES[engine](doc["vocab"] if with_names else None)
            cold, text = bench.run(make([clip], secs))
            if can_warm:
                four, _ = bench.run(make([clip] * 4, secs))
                warm = max(0.0, (four - cold) / 3)
            else:
                load = load if load is not None else parakeet_load_time(clip, bench)
                warm = max(0.0, cold - load) if load else None
            keys = [has_term(text, k) for k in r["keys"]]
            names = [has_name(text, n) for n in r["names"]]
            rows.append({"id": r["id"], "lang": r["lang"], "secs": round(secs, 1), "engine": label, "ref": r["ref"],
                         "text": text, "keys_hit": sum(keys), "keys": len(keys), "names_hit": sum(names),
                         "names": len(names), "missed": [k for k, ok in zip(r["keys"], keys) if not ok] +
                         [n for n, ok in zip(r["names"], names) if not ok],
                         "cold": round(cold, 2), "warm": None if warm is None else round(warm, 2)})
            print(f"{r['id']:7} {label:22} warm {rows[-1]['warm']!s:5} keys {sum(keys)}/{len(keys)} "
                  f"names {sum(names)}/{len(names)} | {text[:70]}", flush=True)
    json.dump(rows, open(os.path.join(sdir, "results.json"), "w"), indent=1, ensure_ascii=False)
    lines = ["# Spoken requests: what each engine heard", "",
             "| Engine | Key terms | Names | All key terms right | Warm p50 / p90 | Cold p50 |", "|---|---|---|---|---|---|"]
    for label in ENGINES:
        rs = [x for x in rows if x["engine"] == label]
        if not rs:
            continue
        warm = sorted(x["warm"] for x in rs if x["warm"] is not None)
        p = (lambda q: f"{warm[min(len(warm) - 1, int(q * len(warm)))]:.2f}") if warm else (lambda q: "?")
        lines.append(f"| {label} | {sum(x['keys_hit'] for x in rs)}/{sum(x['keys'] for x in rs)} | "
                     f"{sum(x['names_hit'] for x in rs)}/{sum(x['names'] for x in rs)} | "
                     f"{sum(x['keys_hit'] == x['keys'] for x in rs)}/{len(rs)} | {p(0.5)} / {p(0.9)} s | "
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
                lines.append(f"- {x['engine']} ({x['warm']} s): {x['text']}{miss}")
            lines.append("")
    out = os.path.join(sdir, "results.md")
    open(out, "w").write("\n".join(lines) + "\n")
    print("\n" + "\n".join(lines[:2 + 2 + len(ENGINES)]) + f"\n\nFull results: {out}")


def cmd_list(args):
    reqs, vocab = fill(daemon_data())
    for r in reqs:
        print(f"{r['id']:5} {r['lang']:8} {r['say']}")
    print(f"\nName prompt for whisper: {vocab}")


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)
    for name in ("list", "record", "analyze"):
        sp = sub.add_parser(name)
        sp.add_argument("--dir", help="session folder (default: the newest under ~/.local/share/almanac/voice-bench)")
        if name == "record":
            sp.add_argument("--free", type=int, default=3, help="extra requests of your own (you type what you said)")
            sp.add_argument("--new", action="store_true", help="start a new session instead of resuming the last one")
    args = ap.parse_args()
    if args.cmd == "record":
        if args.new:
            args.dir = session_dir(args, new=True)
        cmd_record(args)
    elif args.cmd == "analyze":
        cmd_analyze(args)
    else:
        cmd_list(args)


if __name__ == "__main__":
    main()
