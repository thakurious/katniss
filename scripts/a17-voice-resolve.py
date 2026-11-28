#!/usr/bin/env python3
"""The voice gate on what the assistant acts on, not on the raw transcript (A17.4, names set).

Usage: scripts/a17-voice-resolve.py [--dir SESSION] [--engines a,b] [--meaning] [--account personal-team-2]

1. Names: for every engine's cleaned transcript in results*.json, each name, Jira key and project the request holds is
   looked up the way the assistant will (A17.2's `resolve`, sound matching included) through
   `cargo run -p katniss-core --example resolve`, on the live database opened read-only. The model picks the span that is
   a name; here every 1-3 word span is tried, and the entity counts as found when one span's best candidate is the right
   one (the truth is the best candidate for the correct spelling). "ask" = found, but resolve would ask which one.
2. --meaning: ONE `claude -p` call (no tools, no session, the account's own CLAUDE_CONFIG_DIR) reads every transcript of
   the chosen engines with the names step 1 found, and says what it would do: an action, its arguments, or a question.
   Judging right or wrong is then done by reading meaning.md next to what was said.
Writes <session>/resolve.md (and meaning.json/meaning.md). They hold names from the person's work: keep them out of the repo.
"""
import argparse
import glob
import json
import os
import re
import subprocess
import time

HOME = os.path.expanduser("~")
ROOT = os.path.join(HOME, ".local/share/katniss/voice-bench")
DB = os.path.join(HOME, ".local/share/katniss/katniss.sqlite")
ACCOUNTS = f"{HOME}/.local/state/omarchy/agents/accounts/claude"
RUNS = f"{HOME}/.local/share/katniss/llm-runs"
REPO = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
# Words that are never the name: the request's own verbs and fillers (the model would not pick them).
STOP = set("""a an the to on in at of for from with my me i you it is are was be do did does have has had what what's when
where who how that this these those send message show ask tell remind call log move open turn paste left last talk say
said review today tomorrow yesterday week morning hour hours two anything pending messages build ready link copied up
and or but not don't wanna keep while st one""".split())


def targets(req):
    """What the request names that resolve must find: (spoken form, kinds that count)."""
    out = [(n, ("person", "slack")) for n in req["names"]]
    for k in req["keys"]:
        first = k.split("|")[0]
        if re.fullmatch(r"[A-Z]+-\d+", first):
            out.append((first, ("jira",)))
        elif first in ("katniss", "analytics-platform"):
            out.append((first, ("project",)))
    return out


class Resolver:
    def __init__(self):
        subprocess.run(["cargo", "build", "-q", "-p", "katniss-core", "--example", "resolve"], cwd=REPO, check=True)
        exe = os.path.join(os.environ.get("CARGO_TARGET_DIR", os.path.join(REPO, "target")), "debug/examples/resolve")
        self.p = subprocess.Popen([exe, DB], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
        self.cache = {}

    def __call__(self, q):
        if q not in self.cache:
            self.p.stdin.write(q.replace("\n", " ") + "\n")
            self.p.stdin.flush()
            self.cache[q] = json.loads(self.p.stdout.readline())["candidates"]
        return self.cache[q]


def same(a, b):
    """The same thing: a person from meetings and the Slack person are one human (first name)."""
    if a["kind"] in ("person", "slack") and b["kind"] in ("person", "slack"):
        return a["label"].lower().split()[0] == b["label"].lower().split()[0]
    return a["kind"] == b["kind"] and a["id"] == b["id"]


def spans(text):
    w = re.findall(r"[A-Za-z][A-Za-z0-9'\-]*|\d+", text)
    for n in (3, 2, 1):
        for i in range(len(w) - n + 1):
            part = w[i:i + n]
            if all(x.lower() in STOP for x in part) or part[0].lower() in STOP or part[-1].lower() in STOP:
                continue
            yield " ".join(part)
    # Jira keys said as words ("AD 23, 28", "Bugs 93"): letters then the digits joined.
    for m in re.finditer(r"\b([A-Za-z]{2,6})[\s\-]+(\d+)(?:[\s,]+(\d+))?", text):
        yield f"{m.group(1).upper()}-{m.group(2)}{m.group(3) or ''}"


def find(resolve, text, truth, kinds):
    best = None
    for s in spans(text):
        c = [x for x in resolve(s) if x["kind"] in kinds or x["kind"] in ("person", "slack", "jira", "project")]
        if not c:
            continue
        top = c[0]
        if same(top, truth):
            ask = len(c) > 1 and c[0]["score"] - c[1]["score"] < 0.25 and not same(c[1], truth)
            hit = ("ask" if ask else "yes", s, top["score"])
            if best is None or (hit[0] == "yes" and best[0] != "yes") or (hit[0] == best[0] and hit[2] > best[2]):
                best = hit
    return best


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--dir", default=None)
    ap.add_argument("--engines", default="turbo-en-full+names,turbo-en-short+names")
    ap.add_argument("--meaning", action="store_true")
    ap.add_argument("--account", default="personal-team-2")
    ap.add_argument("--model", default="sonnet")
    a = ap.parse_args()
    sdir = a.dir or sorted(glob.glob(os.path.join(ROOT, "2*")))[-1]
    reqs = {r["id"]: r for r in json.load(open(os.path.join(sdir, "requests.json")))["requests"]}
    rows = [r for f in sorted(glob.glob(os.path.join(sdir, "results*.json"))) for r in json.load(open(f))]
    rows = [r for r in rows if r.get("text") and not r["text"].startswith("ERROR")]
    resolve = Resolver()
    truth = {}
    for rid, req in reqs.items():
        for said, kinds in targets(req):
            c = [x for x in resolve(said) if x["kind"] in kinds]
            truth[(rid, said)] = (c[0], kinds) if c else None
    engines = sorted({r["engine"] for r in rows})
    per = {e: {"found": 0, "ask": 0, "all": 0, "lines": []} for e in engines}
    for r in sorted(rows, key=lambda r: (r["engine"], r["id"])):
        e = per[r["engine"]]
        for said, kinds in targets(reqs[r["id"]]):
            t = truth[(r["id"], said)]
            if t is None:
                continue
            e["all"] += 1
            hit = find(resolve, r["text"], t[0], t[1])
            if hit:
                e["found"] += 1
                e["ask"] += hit[0] == "ask"
            e["lines"].append(f"- {r['id']} {said} → {t[0]['label']}: heard \"{r['text']}\" → "
                              + (f"**{hit[0]}** via \"{hit[1]}\" ({hit[2]})" if hit else "**not found**"))
    out = ["# The voice gate on what the assistant acts on: names", "",
           "Each name, Jira key and project in a request, looked up in what the engine heard (cleaned) with `resolve`.",
           "", "| Engine | Found | of which resolve asks | Of |", "|---|---|---|---|"]
    out += [f"| {e} | {v['found']} | {v['ask']} | {v['all']} |" for e, v in per.items()]
    for e, v in per.items():
        out += ["", f"## {e}", ""] + v["lines"]
    open(os.path.join(sdir, "resolve.md"), "w").write("\n".join(out) + "\n")
    print("\n".join(out[:6 + len(per)]))
    if a.meaning:
        meaning(a, sdir, reqs, rows, resolve)


SYSTEM = """You are the person's spoken assistant on their laptop (Katniss: their work memory, todos, time, meetings, \
Slack, Jira, PRs, projects; Katniss: their launcher, with an Inbox, keep-awake, clipboard history). Each line below is \
what speech-to-text heard for one spoken request, with the names Katniss's lookup found in it by sound. For each, \
say what you would do: the action in a few words, its arguments (people, keys, projects, times, the message text), \
or, if you can't tell what was meant, the one question you would ask instead. Don't guess wildly: a wrong action is \
worse than a question. Answer ONLY a JSON array of {"line": n, "action": "...", "args": {...}, "ask": null or "..."}."""


def meaning(a, sdir, reqs, rows, resolve):
    chosen = [r for r in rows if r["engine"] in a.engines.split(",")]
    chosen.sort(key=lambda r: (a.engines.split(",").index(r["engine"]), r["id"]))
    lines = []
    for i, r in enumerate(chosen, 1):
        names = []
        for s in spans(r["text"]):
            c = [x for x in resolve(s) if x["kind"] in ("person", "slack", "jira", "project") and x["score"] >= 0.6]
            if c and c[0]["label"] not in [n.split(" (")[0] for n in names]:
                names.append(f"{c[0]['label']} ({c[0]['kind']}, from \"{s}\")")
        lines.append(f"{i}. heard: \"{r['text']}\"; names found: {'; '.join(names[:4]) or 'none'}")
    prompt = "\n".join(lines)
    cmd = ["claude", "-p", prompt, "--output-format", "json", "--model", a.model, "--effort", "low",
           "--no-session-persistence", "--setting-sources", "", "--tools", "", "--system-prompt",
           SYSTEM + f" Today is {time.strftime('%A %d %B %Y')}."]
    os.makedirs(RUNS, exist_ok=True)
    env = dict(os.environ, CLAUDE_CONFIG_DIR=f"{ACCOUNTS}/{a.account}")
    t0 = time.monotonic()
    p = subprocess.run(cmd, cwd=RUNS, env=env, capture_output=True, text=True, stdin=subprocess.DEVNULL)
    took = time.monotonic() - t0
    res = json.loads(p.stdout)
    text = res.get("result", "")
    m = re.search(r"\[.*\]", text, re.S)
    answers = json.loads(m.group(0)) if m else []
    by = {x["line"]: x for x in answers}
    json.dump({"prompt": prompt, "answers": answers, "took": took}, open(os.path.join(sdir, "meaning.json"), "w"),
              indent=1, ensure_ascii=False)
    out = [f"# What the assistant would do ({a.model}, one call, {took:.1f} s)", ""]
    for i, r in enumerate(chosen, 1):
        x = by.get(i, {})
        did = f"asks: {x['ask']}" if x.get("ask") else f"{x.get('action')} {json.dumps(x.get('args'), ensure_ascii=False)}"
        out.append(f"- **{r['engine']} {r['id']}** said \"{reqs[r['id']]['ref']}\" · heard \"{r['text']}\" → {did}")
    open(os.path.join(sdir, "meaning.md"), "w").write("\n".join(out) + "\n")
    print("\n".join(out))


if __name__ == "__main__":
    main()
