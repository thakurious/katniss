#!/usr/bin/env python3
"""A fake slack-mcp over stdio for the tests: argv[1] = data json (re-read on every call), argv[2] = call log."""
import json, sys

data_path, log_path = sys.argv[1], sys.argv[2]
TOOLS = ["slack_status", "slack_conversations", "slack_messages", "slack_replies", "slack_search", "slack_user",
         "slack_find_user", "slack_post_message", "slack_dm", "slack_upload"]


def reply(i, result):
    print(json.dumps({"jsonrpc": "2.0", "id": i, "result": result}), flush=True)


def text(v):
    return {"content": [{"type": "text", "text": json.dumps(v)}]}


def call(name, a):
    d = json.load(open(data_path))
    if name == "slack_status":
        if d.get("signed_out"):
            return {"ok": False, "error": "Slack Desktop is not signed in"}
        return {"ok": True, "user_id": d["me"], "team": "Acme"}
    if name == "slack_conversations":
        return d["conversations"]
    if name == "slack_messages":
        oldest = float(a.get("oldest") or 0)
        rows = [m for m in d["messages"].get(a["channel"], []) if float(m["ts"]) > oldest]
        rows.sort(key=lambda m: -float(m["ts"]))
        start = int(a.get("cursor") or 0)
        page = rows[start:start + d.get("page", 200)]
        more = start + len(page) < len(rows)
        return {"channel": a["channel"], "messages": page, "has_more": more, "next_cursor": str(start + len(page)) if more else None}
    if name == "slack_replies":
        oldest = float(a.get("oldest") or 0)
        rows = d.get("replies", {}).get(a["channel"] + ":" + a["thread_ts"], [])
        return {"messages": [m for m in rows if float(m["ts"]) > oldest or m["ts"] == a["thread_ts"]]}
    return {"ok": True}


for line in sys.stdin:
    req = json.loads(line)
    m, i = req.get("method"), req.get("id")
    if m == "initialize":
        reply(i, {"protocolVersion": "2025-06-18", "capabilities": {"tools": {}}, "serverInfo": {"name": "fake", "version": "0"}})
    elif m == "tools/list":
        reply(i, {"tools": [{"name": t} for t in TOOLS]})
    elif m == "tools/call":
        name = req["params"]["name"]
        open(log_path, "a").write(name + "\n")
        reply(i, text(call(name, req["params"].get("arguments", {}))))
