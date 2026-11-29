#!/usr/bin/env python3
"""A17.11 part 2, the plan's refinement of S3, measured offline: the voiceprint enrolled from the person's own requests
(leave one out), three zones (>= high acts; low..high acts only when the recording holds one voice; < low is dropped),
and a short "yes" judged with its conversation. Uses only what is on disk: the recorded requests in
~/.local/share/katniss/voice-bench/2026112*/ and the far side (`them`) of the recorded calls. No recording, no model.

Usage: scripts/a17-voice-zones.py [--voiceprint PATH] [--per-track 80] [--high 0.60] [--low 0.40] [--out DIR]
Writes <out>/voice-zones.md (numbers only).
"""
import argparse, glob, importlib.util, json, os, random, subprocess

here = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location("s3", os.path.join(here, "a17-voice-check.py"))
s3 = importlib.util.module_from_spec(spec)
spec.loader.exec_module(s3)
HOME = os.path.expanduser("~")


def mean(vs):
    n = len(vs)
    return s3.norm([sum(v[i] for v in vs) / n for i in range(len(vs[0]))])


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--voiceprint", default=os.path.join(HOME, ".cache/katniss-build/vp/katniss-voiceprint"))
    ap.add_argument("--per-track", type=int, default=80)
    ap.add_argument("--high", type=float, default=0.60)
    ap.add_argument("--low", type=float, default=0.40)
    ap.add_argument("--out", default=os.path.join(HOME, ".cache/katniss-build/voice-zones"))
    a = ap.parse_args()
    os.makedirs(a.out, exist_ok=True)
    rnd = random.Random(7)
    wavs = sorted(glob.glob(os.path.join(HOME, ".local/share/katniss/voice-bench/2026112*/*.wav")))
    speech = s3.vad(a.voiceprint, wavs)
    # Each request: its speech stretches (>= 0.5 s), embedded; the request is their mean; its pieces of 1-2 s stand
    # in for a short spoken "yes".
    items, owner, shorts = [], [], []
    for w in wavs:
        for s, e in speech.get(w, []):
            if e - s >= 0.5:
                items.append((0, "req", w, s, e))
                owner.append(w)
            if e - s >= 1.0:
                shorts.append((0, "short", w, s, min(e, s + 1.6)))
    embs = s3.embed(a.voiceprint, items)
    by_req = {}
    for w, e in zip(owner, embs):
        if e:
            by_req.setdefault(w, []).append(s3.norm(e))
    reqs = sorted(by_req)
    req_vec = {w: mean(v) for w, v in by_req.items()}
    single = {w: all(s3.cos(x, y) >= 0.5 for x in v for y in v) for w, v in by_req.items()}
    short_embs = [s3.norm(e) if e else None for e in s3.embed(a.voiceprint, shorts)]
    _, others = s3.collect(a.voiceprint, a.per_track, rnd)
    others = [o for o in others if o[1] == "them"]
    o_embs = [s3.norm(e) if e else None for e in s3.embed(a.voiceprint, others)]
    full_vp = mean(list(req_vec.values()))

    def zone(score, one_voice):
        if score >= a.high:
            return "act"
        if score >= a.low and one_voice:
            return "act"
        if score >= a.low:
            return "ask"  # "Was that you?" on the Island, answered with the key
        return "drop"

    rows = []
    person = {"act": 0, "ask": 0, "drop": 0}
    for w in reqs:
        vp = mean([req_vec[x] for x in reqs if x != w])  # enrolled from the other requests
        sc = s3.cos(req_vec[w], vp)
        z = zone(sc, single[w])
        person[z] += 1
        rows.append((os.path.basename(os.path.dirname(w)) + "/" + os.path.basename(w), round(sc, 3), single[w], z))
    yes = {"act": 0, "ask": 0, "drop": 0}
    for (_, _, w, *_), e in zip(shorts, short_embs):
        if e:
            vp = mean([req_vec[x] for x in reqs if x != w])
            # a 1-2 s answer within 30 s of a request that passed: judged at the middle zone (plan (c))
            yes["act" if s3.cos(e, vp) >= a.low else "drop"] += 1
    other = {"act": 0, "ask": 0, "drop": 0}
    strict = 0
    for e in o_embs:
        if e:
            sc = s3.cos(e, full_vp)
            other[zone(sc, True)] += 1  # a far-side stretch is one voice: the strictest case for the middle zone
            strict += sc >= a.high
    n_o = sum(other.values())
    n_p = sum(person.values())
    n_y = sum(yes.values())
    lines = [
        f"# Voice zones (A17.11 part 2), offline", "",
        f"Thresholds: act >= {a.high}; {a.low}..{a.high} acts when the recording is one voice, else asks; < {a.low} dropped.",
        f"Voiceprint: the mean CAM++ embedding of the person's other requests (leave one out), {len(reqs)} requests.", "",
        "| Who | acted | asked \"Was that you?\" | dropped |", "|---|---|---|---|",
        f"| The person's requests ({n_p}) | {person['act']} ({person['act']/n_p:.1%}) | {person['ask']} | {person['drop']} |",
        f"| The person's short answers, 1-1.6 s, middle zone ({n_y}) | {yes['act']} ({yes['act']/max(n_y,1):.1%}) | - | {yes['drop']} |",
        f"| Others: far side of {len(set(o[2].split('/them/')[0] for o in others))} calls ({n_o}) | {other['act']} ({other['act']/max(n_o,1):.1%}) | {other['ask']} | {other['drop']} |",
        f"| Others at the high threshold only | {strict} ({strict/max(n_o,1):.1%}) | | |", "",
        "Per request (score, one voice, zone):", "",
    ] + [f"- {r[0]}: {r[1]} {'one voice' if r[2] else 'several'} → {r[3]}" for r in rows]
    # One threshold, no middle zone: where does each gate hold?
    p_scores = [r[1] for r in rows]
    o_scores = [s3.cos(e, full_vp) for e in o_embs if e]
    y_scores = [s3.cos(e, mean([req_vec[x] for x in reqs if x != w])) for (_, _, w, *_), e in zip(shorts, short_embs) if e]
    lines += ["", "One threshold (no middle zone):", "", "| Threshold | the person's requests | short answers | others |", "|---|---|---|---|"]
    for t in [0.40, 0.45, 0.48, 0.50, 0.52, 0.55, 0.58, 0.60]:
        pr = sum(x >= t for x in p_scores) / len(p_scores)
        yr = sum(x >= t for x in y_scores) / max(len(y_scores), 1)
        orr = sum(x >= t for x in o_scores) / max(len(o_scores), 1)
        lines.append(f"| {t:.2f} | {pr:.1%} | {yr:.1%} | {orr:.1%} |")
    lines += ["", f"Lowest score of the person's requests: {min(p_scores):.3f}; of short answers: {min(y_scores):.3f}; "
              f"highest of others: {max(o_scores):.3f}."]
    open(os.path.join(a.out, "voice-zones.md"), "w").write("\n".join(lines) + "\n")
    print("\n".join(lines[:12] + lines[-14:]))


if __name__ == "__main__":
    main()
