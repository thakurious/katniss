#!/usr/bin/env python3
"""A17 spike S2: one long-lived `claude -p` process per conversation, with Almanac's MCP, over stream-json.

Usage: scripts/a17-brain-spike.py [--model sonnet] [--effort low] "first request" "second request" ...

Measures, per turn: time to the first word of the answer, each tool call (name, time from the call to its result),
and the whole turn; plus process start-up to `init` and a clean exit after stdin closes. READ ONLY: every Almanac
write tool is removed with --disallowedTools and only the read tools below are allowed, so nothing changes. Runs on
the subscription account Almanac uses (CLAUDE_CONFIG_DIR, PLAN §1.7), with no session saved, no settings, no
built-in tools, cwd ~/.local/share/almanac/llm-runs (ignored by the collector). Each turn is 1 + (tool rounds) model
requests: say the count before running it.
"""
import argparse
import json
import os
import subprocess
import tempfile
import threading
import time

HOME = os.path.expanduser("~")
CONFIG_DIR = f"{HOME}/.local/state/omarchy/agents/accounts/claude/personal"
RUNS = f"{HOME}/.local/share/almanac/llm-runs"
READ = ["list_todos", "get_todo", "search_memory", "get_entity", "get_day", "list_days", "activity_summary",
        "slack_followed", "search_slack", "get_slack_thread", "list_people", "list_projects", "project_context",
        "list_jira_issues", "get_jira_issue", "almanac_status", "current_timer", "get_time", "list_meetings",
        "get_meeting", "list_features", "list_inbox", "list_pending_actions"]
WRITE = ["add_todo", "update_todo", "set_todo_status", "snooze_todo", "start_timer", "stop_timer", "add_time",
         "update_time_entry", "delete_time_entry", "compose_mail", "comment_on_jira", "edit_jira_issue",
         "move_jira_issue", "start_recording", "stop_recording", "mark_moment"]
SYSTEM = """You are the person's spoken assistant on their laptop, over Almanac (their work memory: todos, Jira, Slack \
they follow, meetings, Daybook) through the almanac tools. Today is {today}. This is a READ-ONLY test: you cannot \
change or send anything. When a request needs a change, find exactly what it is (resolve vague names to the real \
item first) and end with one short question proposing it, e.g. "Mark 'X' done?". When the request is ambiguous, \
ask with at most 3 numbered choices. Keep every reply to 1-2 short sentences meant to be heard: no IDs, URLs or \
markdown. Prefer one well-chosen tool call over several."""


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("requests", nargs="+")
    ap.add_argument("--model", default="sonnet")
    ap.add_argument("--effort", default="low")
    a = ap.parse_args()
    os.makedirs(RUNS, exist_ok=True)
    with tempfile.TemporaryDirectory() as tmp:
        cfg = os.path.join(tmp, "mcp.json")
        json.dump({"mcpServers": {"almanac": {"command": f"{HOME}/.local/bin/almanac", "args": ["mcp"]}}},
                  open(cfg, "w"))
        cmd = ["claude", "-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose",
               "--include-partial-messages", "--model", a.model, "--effort", a.effort, "--no-session-persistence",
               "--setting-sources", "", "--tools", "", "--strict-mcp-config", "--mcp-config", cfg,
               "--allowedTools", *[f"mcp__almanac__{t}" for t in READ],
               "--disallowedTools", *[f"mcp__almanac__{t}" for t in WRITE],
               "--system-prompt", SYSTEM.format(today=time.strftime("%A %d %B %Y, %H:%M"))]
        env = dict(os.environ, CLAUDE_CONFIG_DIR=CONFIG_DIR)
        t0 = time.monotonic()
        proc = subprocess.Popen(cmd, cwd=RUNS, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                stderr=subprocess.PIPE, text=True, bufsize=1)
        events = []
        done = threading.Event()

        def reader():
            for line in proc.stdout:
                try:
                    events.append((time.monotonic(), json.loads(line)))
                except json.JSONDecodeError:
                    pass
            done.set()
        threading.Thread(target=reader, daemon=True).start()

        def wait_for(pred, start_index, timeout=120):
            end = time.monotonic() + timeout
            while time.monotonic() < end:
                for i in range(start_index, len(events)):
                    if pred(events[i][1]):
                        return i
                time.sleep(0.02)
            return None

        # The process reads stdin before it says init: send the first request at once and time init from t0.
        report = {"model": a.model, "effort": a.effort, "turns": []}
        idx = 0
        for n, text in enumerate(a.requests):
            sent = time.monotonic()
            proc.stdin.write(json.dumps({"type": "user", "message": {"role": "user", "content": text}}) + "\n")
            proc.stdin.flush()
            end = wait_for(lambda e: e.get("type") == "result", idx, timeout=180)
            if end is None:
                report["turns"].append({"request": text, "error": "no result within 180 s"})
                break
            turn = events[idx:end + 1]
            if n == 0:
                init = next((t for t, e in turn if e.get("type") == "system" and e.get("subtype") == "init"), None)
                tools = next((e.get("tools") for _, e in turn if e.get("type") == "system" and e.get("subtype") == "init"),
                             [])
                mcp = next((e.get("mcp_servers") for _, e in turn if e.get("type") == "system"
                            and e.get("subtype") == "init"), [])
                report["startup_to_init_s"] = None if init is None else round(init - t0, 2)
                report["tools_seen"] = len(tools or [])
                report["mcp_servers"] = mcp
            first_word = next((t for t, e in turn if e.get("type") == "stream_event"
                               and e.get("event", {}).get("type") == "content_block_delta"
                               and e["event"].get("delta", {}).get("type") == "text_delta"), None)
            calls, results = {}, {}
            for t, e in turn:
                msg = e.get("message") or {}
                for block in msg.get("content") or [] if isinstance(msg.get("content"), list) else []:
                    if block.get("type") == "tool_use" and e.get("type") == "assistant":
                        calls[block["id"]] = (t, block["name"].removeprefix("mcp__almanac__"), block.get("input"))
                    if block.get("type") == "tool_result":
                        results[block.get("tool_use_id")] = (t, bool(block.get("is_error")))
            result = events[end][1]
            usage = result.get("usage") or {}
            report["turns"].append({
                "request": text,
                "first_word_s": None if first_word is None else round(first_word - sent, 2),
                "turn_s": round(events[end][0] - sent, 2),
                "tools": [{"tool": name, "input": inp,
                           "s": round(results[i][0] - t, 2) if i in results else None,
                           "error": results.get(i, (0, None))[1]} for i, (t, name, inp) in calls.items()],
                "model_requests": result.get("num_turns"),
                "reply": result.get("result"),
                "is_error": result.get("is_error"),
                "input_tokens": usage.get("input_tokens"), "cache_read": usage.get("cache_read_input_tokens"),
                "output_tokens": usage.get("output_tokens"),
            })
            idx = end + 1
        closed = time.monotonic()
        proc.stdin.close()
        try:
            proc.wait(timeout=20)
            report["exit"] = {"code": proc.returncode, "s_after_stdin_closed": round(time.monotonic() - closed, 2)}
        except subprocess.TimeoutExpired:
            proc.kill()
            report["exit"] = {"code": "killed after 20 s"}
        rl = [e for _, e in events if e.get("type") == "rate_limit_event"]
        if rl:
            report["rate_limit"] = rl[-1].get("rate_limit_info") or rl[-1]
        print(json.dumps(report, indent=1, ensure_ascii=False))


if __name__ == "__main__":
    main()
