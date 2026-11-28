#!/usr/bin/env python3
"""A fake `claude -p` for `katniss assistant judge` (no model in tests): it reads the prompt, checks it carries the
rubric and every turn, and answers with the verdicts recorded in FAKE_JUDGE_VERDICTS (a live run's verdicts.json, or a
fixture), in Claude Code's JSON envelope. FAKE_JUDGE_LOG gets the argv and the prompt. Stdlib only."""
import json
import os
import sys

prompt = sys.stdin.read()
if os.environ.get("FAKE_JUDGE_LOG"):
    with open(os.environ["FAKE_JUDGE_LOG"], "a") as f:
        f.write(json.dumps({"argv": sys.argv[1:], "prompt": prompt}) + "\n")
recorded = json.load(open(os.environ["FAKE_JUDGE_VERDICTS"]))
verdicts = recorded["verdicts"]
missing = [v["id"] for v in verdicts if f"[{v['id']}]" not in prompt]
if "sounds_like_a_person" not in prompt or missing:
    print(json.dumps({"type": "result", "is_error": True, "result": f"PROMPT MISMATCH: {missing}"}))
    sys.exit(0)
print(json.dumps({"type": "result", "subtype": "success", "is_error": False, "num_turns": 2, "result": "",
                  "structured_output": {"verdicts": verdicts}}))
