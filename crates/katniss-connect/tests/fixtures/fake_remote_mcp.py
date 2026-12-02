#!/usr/bin/env python3
"""A fake slack-mcp / jira-mcp for the tests, started the way Katniss starts the real ones:
`fake_remote_mcp.py run --directory <dir> <server>-server`. It lists the real servers' tools (remote_tools.json next to
this file), answers <dir>/answers.json[tool] (or {"ok": true}), and appends "<tool> <arguments json>" to <dir>/calls.log.
With SLACK_MCP_READONLY=1 it lists no write tools and refuses them, as the real slack-mcp does.

Started as `run --directory <dir> python <helper> <op>` it is Katniss's Slack helper instead (crates/katniss-connect/
helpers/slack_raw.py): `fetch` answers <dir>/raw.json["messages"][ts], `download` writes <dir>/raw.json["blobs"][file id]
into the folder asked for, and every request is appended to <dir>/helper.log with the read-only switch it was started with.
`info` answers <dir>/raw.json["files"][file id] ({"file": ..., "shares": [...]}) and `scopes` <dir>/raw.json["scopes"].
A <dir>/signed_out file makes it answer as the real one does with Slack Desktop signed out."""
import json, os, stat, sys

directory, server = sys.argv[3], sys.argv[4].split("-")[0]
here = os.path.dirname(os.path.abspath(__file__))
if server == "python":
    op, req = sys.argv[-1], json.load(sys.stdin)
    open(os.path.join(directory, "helper.log"), "a").write(
        "%s readonly=%s %s\n" % (op, os.environ.get("SLACK_MCP_READONLY"), json.dumps(req, sort_keys=True)))
    if os.path.exists(os.path.join(directory, "signed_out")):
        print(json.dumps({"ok": False, "error": "Slack Desktop is not signed in"}))
        sys.exit(0)
    raw = json.load(open(os.path.join(directory, "raw.json")))
    if op == "fetch":
        want = {i["ts"] for i in req["items"]}
        print(json.dumps({"messages": {k: v for k, v in raw["messages"].items() if k in want}}))
    elif op == "info":
        print(json.dumps(raw["files"].get(req["file"]) or {"ok": False, "error": "file_not_found"}))
    elif op == "scopes":
        print(json.dumps(raw["scopes"]))
    else:
        os.makedirs(req["dir"], mode=0o700, exist_ok=True)
        out = {}
        for f in req["files"]:
            path = os.path.join(req["dir"], f["id"] + "-" + f["name"])
            blob = raw["blobs"].get(f["id"], "")
            fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
            if isinstance(blob, dict):  # {"b64": ...}: bytes
                import base64
                with os.fdopen(fd, "wb") as fh:
                    fh.write(base64.b64decode(blob["b64"]))
            else:
                with os.fdopen(fd, "w") as fh:
                    fh.write(blob)
            out[f["id"]] = {"path": path, "bytes": os.path.getsize(path)}
        print(json.dumps({"files": out}))
    sys.exit(0)
tools = json.load(open(os.path.join(here, "remote_tools.json")))[server]
WRITES = {"slack_post_message", "slack_dm", "slack_upload", "slack_edit_message", "slack_delete_message", "slack_add_reaction",
          "slack_remove_reaction", "slack_pin_message", "slack_unpin_message", "slack_save_message", "slack_unsave_message",
          "slack_mark_read", "slack_create_channel", "slack_join_channel", "slack_leave_channel", "slack_invite_to_channel",
          "slack_remove_from_channel", "slack_set_channel_topic", "slack_set_channel_purpose", "slack_rename_channel",
          "slack_archive_channel", "slack_unarchive_channel", "slack_set_status", "slack_set_presence", "slack_snooze",
          "slack_end_snooze", "slack_add_reminder", "slack_complete_reminder", "slack_delete_reminder", "slack_delete_file",
          "slack_add_bookmark", "slack_remove_bookmark"}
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
