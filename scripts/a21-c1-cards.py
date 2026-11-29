#!/usr/bin/env python3
"""Spike C1 (PLAN A21.11): her screen part, from a live evaluation run (`katniss assistant eval`, try-outs, D49).

For every turn of a run: whether her screen part had a `results` block, whether the host resolved it (rows drawn from the
turn's tool result) or fell back (a call or field that didn't exist), whether she retyped data as a Markdown table
instead, how many rows were drawn; and the turn's requests, output tokens and time to her first word, against an earlier
run (the A17 baseline) when one is named. No model is called here.

    python3 -I scripts/a21-c1-cards.py <run dir> [<baseline run dir>]

Gates: well-formed results blocks >= 95 % of the blocks she wrote; no invented rows (by construction: rows come only from
tool results; a table she typed herself is counted as "retyped"); requests per turn and time to first word unchanged."""
import json
import statistics
import sys
from pathlib import Path


def turns(run):
    convs = json.load(open(Path(run) / "conversations.json"))
    for c in convs:
        kept = c.get("kept") or {}
        lines = kept.get("lines") or []
        for t in kept.get("turns") or []:
            first = [l["start_ms"] for l in lines if l.get("turn") == t.get("turn") and l.get("slot") not in ("earcon",)
                     and l.get("outcome") == "said" and l.get("start_ms") is not None]
            yield c, t, (min(first) if first else None)


def summary(run):
    rows = []
    for c, t, first in turns(run):
        screen = t.get("screen") or ""
        show = t.get("show") or []
        wrote = screen.count("```results")
        resolved = sum(1 for b in show if b.get("type") == "results")
        retyped = sum(1 for line in screen.splitlines() if line.strip().startswith("|---") or line.strip().startswith("| ---"))
        drawn = sum(len(b.get("rows") or []) for b in show if b.get("type") == "results")
        tm = t.get("timing") or {}
        rows.append({"heard": t.get("heard", "")[:60], "wrote": wrote, "resolved": resolved, "retyped": retyped,
                     "rows": drawn, "requests": tm.get("requests"), "output": tm.get("output_tokens"), "first": first,
                     "suggestions": sum(1 for b in show if b.get("type") == "suggestions")})
    return rows


def med(xs):
    xs = [x for x in xs if isinstance(x, (int, float))]
    return statistics.median(xs) if xs else None


def main():
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    cur = summary(sys.argv[1])
    print("| Request | results written | drawn | rows | retyped table | suggestions | requests | output tokens | first word |")
    print("|---|---|---|---|---|---|---|---|---|")
    for r in cur:
        print(f"| {r['heard']} | {r['wrote']} | {r['resolved']} | {r['rows']} | {r['retyped']} | {r['suggestions']} | "
              f"{r['requests']} | {r['output']} | {r['first']} ms |")
    wrote = sum(r["wrote"] for r in cur)
    resolved = sum(min(r["resolved"], r["wrote"]) for r in cur)
    print()
    print(f"Turns {len(cur)}; results blocks written {wrote}, drawn from the tool {resolved}"
          f" ({(100 * resolved / wrote) if wrote else 0:.0f} %); turns with a retyped table {sum(1 for r in cur if r['retyped'])}.")
    print(f"Median requests {med([r['requests'] for r in cur])}, output tokens {med([r['output'] for r in cur])}, "
          f"first word {med([r['first'] for r in cur])} ms.")
    if len(sys.argv) > 2:
        base = summary(sys.argv[2])
        heard = {r["heard"] for r in cur}
        base = [r for r in base if r["heard"] in heard] or base
        print(f"Baseline ({Path(sys.argv[2]).name}, {len(base)} turns): median requests {med([r['requests'] for r in base])}, "
              f"output tokens {med([r['output'] for r in base])}, first word {med([r['first'] for r in base])} ms.")


if __name__ == "__main__":
    main()
