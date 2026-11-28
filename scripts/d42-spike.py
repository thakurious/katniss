#!/usr/bin/env python3
"""D42 spike: how far one request that crosses connections gets with full Slack and Jira control.

Usage: scripts/d42-spike.py [--katniss PATH] [--model sonnet] [--effort low] [--out DIR] "the request"

Runs ONE `claude -p` with Katniss's MCP started as `katniss mcp --dry-run`: reads are real (the live daemon, the human's
own slack-mcp and jira-mcp), and every write anywhere (Katniss's own, Slack's, Jira's) only answers what it would do,
so nothing is stored or sent. Same account and isolation as the S2 spike (CLAUDE_CONFIG_DIR, PLAN §1.7; no session
saved, no settings, no built-in tools, cwd llm-runs). Writes `<out>/report.md` and `<out>/events.jsonl`: these hold
the person's Slack and Jira text, so keep them out of the repo.
"""
import argparse
import json
import os
import subprocess
import tempfile
import time

HOME = os.path.expanduser("~")
ACCOUNTS = f"{HOME}/.local/state/omarchy/agents/accounts/claude"
RUNS = f"{HOME}/.local/share/katniss/llm-runs"
SYSTEM = """You are the person's spoken assistant on their laptop, with Katniss (their work memory) and their whole \
Slack and Jira through the katniss tools (slack_* and jira_* are live). Today is {today}. This is a DRY RUN: every \
tool that changes something only returns the preview it would show the person, and nothing is stored or sent, so \
carry the request out fully: read what you need, resolve names to the real people, channels, projects and sprints, \
then call each write tool exactly as you would for real so its preview is produced. When a later step needs an \
earlier step's result (a new issue's key), say where it would go. If a part of the request has no tool, say so \
plainly and don't pretend. End with a short summary: what you found, each preview in the order it would run, and \
what you could not do."""


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("request")
    ap.add_argument("--katniss", default=f"{HOME}/.local/bin/katniss")
    ap.add_argument("--model", default="sonnet")
    ap.add_argument("--effort", default="low")
    ap.add_argument("--account", default="personal", help="Omarchy Claude account folder under ACCOUNTS")
    ap.add_argument("--out", default=tempfile.mkdtemp(prefix="d42-spike-"))
    a = ap.parse_args()
    os.makedirs(RUNS, exist_ok=True)
    os.makedirs(a.out, exist_ok=True)
    cfg = os.path.join(a.out, "mcp.json")
    json.dump({"mcpServers": {"katniss": {"command": a.katniss, "args": ["mcp", "--dry-run"]}}}, open(cfg, "w"))
    cmd = ["claude", "-p", a.request, "--output-format", "stream-json", "--verbose", "--model", a.model,
           "--effort", a.effort, "--no-session-persistence", "--setting-sources", "", "--tools", "",
           "--strict-mcp-config", "--mcp-config", cfg, "--allowedTools", "mcp__katniss",
           "--system-prompt", SYSTEM.format(today=time.strftime("%A %d %B %Y, %H:%M"))]
    env = dict(os.environ, CLAUDE_CONFIG_DIR=f"{ACCOUNTS}/{a.account}")
    t0 = time.monotonic()
    proc = subprocess.Popen(cmd, cwd=RUNS, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    events, calls, pending = [], [], {}
    final, result = "", {}
    with open(os.path.join(a.out, "events.jsonl"), "w") as log:
        for line in proc.stdout:
            try:
                ev = json.loads(line)
            except json.JSONDecodeError:
                continue
            t = time.monotonic() - t0
            log.write(json.dumps({"t": round(t, 2), "event": ev}) + "\n")
            events.append(ev)
            if ev.get("type") == "assistant":
                for part in ev["message"].get("content", []):
                    if part.get("type") == "tool_use":
                        pending[part["id"]] = {"tool": part["name"].removeprefix("mcp__katniss__"),
                                               "input": part["input"], "at": t}
                    elif part.get("type") == "text":
                        final = part["text"]
            elif ev.get("type") == "user":
                for part in ev["message"].get("content", []):
                    if isinstance(part, dict) and part.get("type") == "tool_result" and part["tool_use_id"] in pending:
                        c = pending.pop(part["tool_use_id"])
                        body = part.get("content")
                        if isinstance(body, list):
                            body = "".join(x.get("text", "") for x in body if isinstance(x, dict))
                        c.update(took=round(t - c["at"], 2), error=bool(part.get("is_error")), result=str(body))
                        calls.append(c)
            elif ev.get("type") == "result":
                result = ev
    proc.wait()
    total = time.monotonic() - t0
    requests = sum(1 for e in events if e.get("type") == "assistant"
                   and any(p.get("type") == "tool_use" for p in e["message"].get("content", [])))
    lines = [f"# D42 spike\n\n**Request:** {a.request}\n",
             f"**Model:** {a.model}, effort {a.effort}. **Total:** {total:.1f} s, {len(calls)} tool calls, "
             f"turns reported: {result.get('num_turns')}, exit {proc.returncode}.\n", "## Tool calls\n"]
    for i, c in enumerate(calls, 1):
        res = c["result"]
        lines.append(f"{i}. `{c['tool']}` {json.dumps(c['input'], ensure_ascii=False)} — {c['took']} s"
                     f"{' — ERROR' if c['error'] else ''}\n\n   ```\n   {res[:1500]}\n   ```\n")
    lines.append("## Final reply\n\n" + (result.get("result") or final) + "\n")
    if proc.returncode:
        lines.append("## stderr\n\n```\n" + proc.stderr.read()[-2000:] + "\n```\n")
    open(os.path.join(a.out, "report.md"), "w").write("\n".join(lines))
    print(f"{a.out}/report.md  ({total:.1f} s, {len(calls)} tool calls, {requests} assistant messages with tools)")


if __name__ == "__main__":
    main()
