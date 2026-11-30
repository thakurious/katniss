#!/usr/bin/env python3
"""A fake T3 Code outside-agents MCP server for the tests (PLAN A19.12, A18's acceptance): JSON-RPC over HTTP on
127.0.0.1, the way T3 serves `/mcp`. `fake_t3.py <dir>` writes the port it took to <dir>/port and keeps its state in
<dir>:
- calls.log: one line per tool call, "<tool> <arguments json>" (a test checks nothing was written before the yes);
- events.jsonl: the milestones `events/stream` serves (a test may append; a send schedules a run_settled after
  FAKE_T3_SETTLE_SECS, default 120, with <dir>/output.json as the run's output when present). As the real T3
  (API-NOTES §7): events only on the stateless 2026-07-28 protocol (headers and `_meta`), one milestone `name` per
  stream, `notifications/events/active`, then `…/event` as each is written and a heartbeat every second; a
  2025-06-18 session's `events/*` is "Method not found";
- threads.json: a thread's status, read by `t3_thread_read` (reconcile after a restart).
With FAKE_T3_NO_EVENTS=1 it offers no event stream at all (the follower's own reads must do).
Requests need `Authorization: Bearer test-token` (else 401). Answers are plain JSON, or SSE with FAKE_T3_SSE=1.
Stdlib only."""
import json
import os
import sys
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

DIR = sys.argv[1]
SETTLE = float(os.environ.get("FAKE_T3_SETTLE_SECS", "120"))
SSE = os.environ.get("FAKE_T3_SSE") == "1"
NO_EVENTS = os.environ.get("FAKE_T3_NO_EVENTS") == "1"
lock = threading.Lock()


def path(name):
    return os.path.join(DIR, name)


def events():
    try:
        return [json.loads(l) for l in open(path("events.jsonl")) if l.strip()]
    except FileNotFoundError:
        return []


def add_event(ev):
    with lock:
        n = len(events())
        ev.setdefault("id", f"ev-{n + 1}")
        with open(path("events.jsonl"), "a") as f:
            f.write(json.dumps(ev) + "\n")


def threads():
    try:
        return json.load(open(path("threads.json")))
    except FileNotFoundError:
        return {}


def set_thread(tid, status, output=None):
    with lock:
        t = threads()
        t[tid] = {"status": status, "output": output}
        json.dump(t, open(path("threads.json"), "w"))


def settle(tid):
    # Katniss asks for no output schema (D61): a run hands back nothing but its reply, unless a test says otherwise.
    try:
        output = json.load(open(path("output.json")))
    except FileNotFoundError:
        output = None
    set_thread(tid, "completed", output)
    # As the real T3: the milestone carries no output; it is read with `t3_thread_wait`.
    add_event({"type": "thread.run_settled", "threadId": tid, "runId": "run-last", "outcome": "completed",
               "isSubagentChild": False})


def call_tool(name, args):
    with open(path("calls.log"), "a") as f:
        f.write(name + " " + json.dumps(args, sort_keys=True) + "\n")
    if name == "t3_thread_send":
        # As the real T3 (2026-11-30): the prompt is `message`; anything else is refused.
        allowed = {"environmentId", "threadId", "message", "mode", "freshContext", "outputSchema", "clientRequestId"}
        extra = [k for k in args if k not in allowed]
        if extra:
            raise ValueError(f'Unknown argument "{extra[0]}". Accepted arguments: ' + ", ".join(sorted(allowed)))
        tid = args.get("threadId")
        set_thread(tid, "running")
        if not os.path.exists(path("no-settle")):
            threading.Timer(SETTLE, settle, [tid]).start()
        return {"ok": True, "threadId": tid, "runId": f"run-{int(time.time() * 1000)}"}
    # As the real T3 (API-NOTES): a merge needs the head it was shown; a thread read has no "status" view and keeps
    # the status in "thread".
    if name == "pull_request_read":
        return {"number": args.get("number"), "state": "open", "headSha": "abc123"}
    if name == "pull_request_merge":
        if args.get("expectedHeadSha") != "abc123":
            raise ValueError("expectedHeadSha is required")
        return {"merged": True, "number": args.get("number")}
    if name == "t3_thread_read":
        if args.get("view") not in (None, "messages", "activity"):
            raise ValueError("unknown view")
        t = threads().get(args.get("threadId"), {"status": "running"})
        done = t["status"] != "running"
        # As the real T3: the newest page, oldest first; a branch, its times, its PRs.
        if args.get("view") == "activity":
            items = [{"type": "tool", "title": "Read webhook.ts", "status": "completed"},
                     {"type": "tool", "title": "Run the auth tests", "status": "completed" if done else "running"}]
        else:
            # An earlier run's message, then the latest run's: its answer, then (asked for an output) a closing line,
            # as the real threads write them (2026-11-30).
            items = [{"type": "assistant_message", "runId": "run-first", "status": "completed",
                      "text": "The ticket is thin, so I'll read the webhook code."}]
            if done:
                items.append({"type": "assistant_message", "runId": "run-last", "status": "completed",
                              "text": "Committed the fix: late delivery failures are now recorded, and 4 tests were added."})
                items.append({"type": "assistant_message", "runId": "run-last", "status": "completed",
                              "text": "The tests pass on the branch. Should I open a PR for it?"})
        return {"thread": {"threadId": args.get("threadId"), "title": "Auth thread", "status": t["status"],
                           "latestRunId": "run-last", "branch": "fix/auth-mfa", "openPullRequestCount": 0,
                           "createdAt": "2026-11-30T09:24:01.307Z", "updatedAt": "2026-11-30T09:28:27.479Z"},
                "items": items}
    if name == "t3_thread_wait":
        # A run that has ended answers at once, with what it returned against its output schema.
        t = threads().get(args.get("threadId"), {"status": "running"})
        r = {"threadId": args.get("threadId"), "runId": "run-last", "status": t["status"],
             "timedOut": t["status"] == "running"}
        if t.get("output") is not None and t["status"] != "running":
            r["output"] = t["output"]
        return r
    return {"ok": True}


class H(BaseHTTPRequestHandler):
    def log_message(self, *a):
        pass

    def answer(self, status, body, session=None):
        data = json.dumps(body)
        if SSE and status == 200:
            data = "event: message\ndata: " + data + "\n\n"
        raw = data.encode()
        self.send_response(status)
        self.send_header("Content-Type", "text/event-stream" if SSE else "application/json")
        if session:
            self.send_header("Mcp-Session-Id", session)
        self.send_header("Content-Length", str(len(raw)))
        self.end_headers()
        self.wfile.write(raw)

    def stream(self, rid, name, cursor):
        """`events/stream`: active, then each new milestone called `name`, a heartbeat every second; ends after a minute."""
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()

        def send(m):
            self.wfile.write(("event: message\ndata: " + json.dumps(m) + "\n\n").encode())
            self.wfile.flush()

        at = int(cursor) if cursor not in (None, "") else len(events())
        meta = {"io.modelcontextprotocol/subscriptionId": rid}
        try:
            send({"jsonrpc": "2.0", "method": "notifications/events/active",
                  "params": {"truncated": False, "heartbeatMs": 1000, "_meta": meta}})
            beat = time.time()
            end = time.time() + 60
            while time.time() < end:
                evs = events()
                while at < len(evs):
                    ev = evs[at]
                    at += 1
                    if ev.get("type") == name:
                        send({"jsonrpc": "2.0", "method": "notifications/events/event",
                              "params": {"eventId": "evt_" + str(ev.get("id")), "name": name,
                                         "timestamp": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
                                         "data": ev, "cursor": str(at), "_meta": meta}})
                if time.time() - beat >= 1:
                    send({"jsonrpc": "2.0", "method": "notifications/events/heartbeat",
                          "params": {"cursor": str(at), "_meta": meta}})
                    beat = time.time()
                time.sleep(0.05)
            send({"jsonrpc": "2.0", "id": rid, "result": {"cursor": str(at)}})
        except (BrokenPipeError, ConnectionResetError):
            pass

    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers.get("Content-Length", "0"))) or b"{}")
        if self.headers.get("Authorization") != "Bearer test-token":
            return self.answer(401, {"error": "unauthorized"})
        rid, method, params = body.get("id"), body.get("method"), body.get("params") or {}
        if self.headers.get("MCP-Protocol-Version") == "2026-07-28":
            meta = params.get("_meta") or {}
            if meta.get("io.modelcontextprotocol/protocolVersion") != "2026-07-28" \
                    or self.headers.get("Mcp-Method") != method:
                return self.answer(400, {"jsonrpc": "2.0", "id": rid,
                                         "error": {"code": -32602, "message": "Required request metadata is missing"}})
            if method == "events/stream" and not NO_EVENTS:
                if self.headers.get("Mcp-Name") != params.get("name"):
                    return self.answer(400, {"jsonrpc": "2.0", "id": rid, "error": {"code": -32602, "message": "mcp-name"}})
                with open(path("streams.log"), "a") as f:
                    f.write(params.get("name", "") + "\n")
                return self.stream(rid, params.get("name"), params.get("cursor"))
            return self.answer(200, {"jsonrpc": "2.0", "id": rid,
                                     "error": {"code": -32601, "message": f"Method not found: {method}"}})
        if method == "initialize":
            return self.answer(200, {"jsonrpc": "2.0", "id": rid, "result": {
                "protocolVersion": "2025-06-18", "capabilities": {"tools": {}},
                "serverInfo": {"name": "fake-t3", "version": "0"}}}, session="sess-1")
        if self.headers.get("Mcp-Session-Id") != "sess-1":
            return self.answer(400, {"error": "no session"})
        if method == "tools/call":
            out = call_tool(params.get("name"), params.get("arguments") or {})
            return self.answer(200, {"jsonrpc": "2.0", "id": rid, "result": {
                "content": [{"type": "text", "text": json.dumps(out)}], "structuredContent": out}})
        # As the real T3: a 2025-06-18 session has no events (`events/*`: Method not found).
        return self.answer(200, {"jsonrpc": "2.0", "id": rid,
                                 "error": {"code": -32601, "message": f"Method not found: {method}"}})


server = ThreadingHTTPServer(("127.0.0.1", 0), H)
open(path("port.tmp"), "w").write(str(server.server_address[1]))
os.rename(path("port.tmp"), path("port"))
server.serve_forever()
