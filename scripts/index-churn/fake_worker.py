#!/usr/bin/env python3
"""A stand-in for `katniss-worker` (same JSON-lines protocol, `cpp/main.cpp`) for the index churn
bench (`scripts/index-churn/bench.py`). It "loads the model" for FAKE_WORKER_LOAD seconds
(default 4: the real Vulkan load is 3-5 s), answers `text`/`image`/`audio` with deterministic unit
vectors after FAKE_WORKER_TEXT seconds per input, and appends one line per load, request and quit
to FAKE_WORKER_LOG, so the bench counts model loads and embedded inputs. Its `info` is the real
worker's, so the index fingerprint (`worker_source`) matches."""
import base64, hashlib, json, os, struct, sys, time

LOG = os.environ.get("FAKE_WORKER_LOG")
DIM = 768


def log(what):
    if LOG:
        with open(LOG, "a") as f:
            f.write("%.3f %d %s\n" % (time.time(), os.getpid(), what))


def vector(text):
    seed = hashlib.sha256(text.encode("utf-8", "surrogateescape")).digest()
    values = [((seed[i % 32] + i * 7) % 251) / 251.0 - 0.5 for i in range(DIM)]
    norm = sum(v * v for v in values) ** 0.5 or 1.0
    return struct.pack("<%df" % DIM, *[v / norm for v in values])


def emit(obj):
    sys.stdout.write(json.dumps(obj) + "\n")
    sys.stdout.flush()


def main():
    time.sleep(float(os.environ.get("FAKE_WORKER_LOAD", "4")))
    log("load")
    info = {"model": "google/embeddinggemma-2", "revision": "bfcd298762cc34d0357ece5ebdd31791a3a374d8",
            "runtime": "llama.cpp-vectors1", "dtype": "text-q8_0+mmproj-q8_0", "dim": DIM,
            "text_only": "--text-only" in sys.argv, "load_seconds": 0.0}
    emit({"ready": True, "info": info})
    per = float(os.environ.get("FAKE_WORKER_TEXT", "0.02"))
    for line in sys.stdin:
        try:
            req = json.loads(line)
        except ValueError:
            continue
        op, rid, inputs = req.get("op"), req.get("id"), req.get("inputs") or []
        if op == "quit":
            log("quit")
            emit({"id": rid, "ok": True})
            return
        if op == "info":
            emit({"id": rid, "ok": True, "info": info})
            continue
        time.sleep(per * len(inputs))
        log("%s %d" % (op, len(inputs)))
        blob = b"".join(vector(str(x)) for x in inputs)
        emit({"id": rid, "ok": True, "dim": DIM, "count": len(inputs),
              "vectors": base64.b64encode(blob).decode(), "errors": [None] * len(inputs)})
    log("eof")


if __name__ == "__main__":
    main()
