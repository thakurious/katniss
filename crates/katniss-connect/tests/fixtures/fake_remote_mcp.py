#!/usr/bin/env python3
"""A fake slack-mcp / jira-mcp for the tests, started the way Katniss starts the real ones:
`fake_remote_mcp.py run --directory <dir> <server>-server`. It lists the real servers' tools (remote_tools.json next to
this file), answers <dir>/answers.json[tool] (or {"ok": true}), and appends "<tool> <arguments json>" to <dir>/calls.log.
With SLACK_MCP_READONLY=1 it lists no write tools and refuses them, as the real slack-mcp does."""
import json, os, sys

directory, server = sys.argv[3], sys.argv[4].split("-")[0]
here = os.path.dirname(os.path.abspath(__file__))
tools = json.load(open(os.path.join(here, "remote_tools.json")))[server]
WRITES = {"slack_post_message", "slack_dm", "slack_upload"}
readonly = os.environ.get("SLACK_MCP_READONLY") == "1"
if readonly:
    tools = [t for t in tools if t["name"] not in WRITES]


if os.path.exists(os.path.join(directory, "blocks")):  # a server whose message tools take Block Kit
    for t in tools:
        if t["name"] in ("slack_post_message", "slack_dm"):
            t["inputSchema"]["properties"]["blocks"] = {"anyOf": [{"type": "array"}, {"type": "null"}], "default": None}


def reply(i, result):
    print(json.dumps({"jsonrpc": "2.0", "id": i, "result": result}), flush=True)


for line in sys.stdin:
    req = json.loads(line)
    m, i = req.get("method"), req.get("id")
    if m == "initialize":
        reply(i, {"protocolVersion": "2025-06-18", "capabilities": {"tools": {}}, "serverInfo": {"name": "fake", "version": "0"}})
    elif m == "tools/list":
        reply(i, {"tools": tools})
    elif m == "tools/call":
        name, args = req["params"]["name"], req["params"].get("arguments", {})
        open(os.path.join(directory, "calls.log"), "a").write(name + " " + json.dumps(args, sort_keys=True) + "\n")
        if readonly and name in WRITES:
            out = {"ok": False, "error": "read-only"}
        else:
            try:
                out = json.load(open(os.path.join(directory, "answers.json"))).get(name, {"ok": True})
            except FileNotFoundError:
                out = {"ok": True}
        reply(i, {"content": [{"type": "text", "text": json.dumps(out)}]})
