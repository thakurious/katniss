#!/usr/bin/env python3
"""A fake `claude -p` for the assistant's tests (PLAN A17.3, no model in tests): it speaks Claude Code's stream-json the way
the long-lived assistant process does, replays recorded turns, and makes the recorded tool calls FOR REAL through the
MCP server it was given with --mcp-config (her `katniss mcp --scope assistant`), so the daemon's gates, previews and held
calls are what the test sees.

FAKE_CLAUDE_TAPE: JSON {"turns": [{"expect": ["text the message must contain", ...],
                                   "steps": [{"say": "..."}, {"tool": "name", "args": {...}, "save": "r1",
                                              "expect": "text the result must contain"}, ...],
                                   "final": "the reply"}]}
  Arguments may use "{{r1.a.0.b}}" (a saved result's field; "{{int:r1.x}}" as a number).
  Text before a tool is sent as its own assistant line, as Claude Code streams it.
  Timing (stage 1 of making her sound like a person): {"sleep": s} waits; a tool step's "slow": s waits before its
  result goes back (a slow tool); {"stream": "text", "chunk": n, "every": s} sends the text as partial-message deltas
  (--include-partial-messages), n characters at a time, then the whole assistant line; {"tool_start": "name", "for": s}
  streams the start of a tool call and waits s (its arguments being written); {"burst": n} writes n bytes of
  deltas for an unknown block type at once (a stream the reader must keep draining). "final_stream": true streams the
  final reply the same way. Every line written is logged with its time and how long the write took.
FAKE_CLAUDE_LOG: JSON lines of what happened (argv, each user message, each tool call and its result, mismatches).
Several streams (A18): with {"match": true, "turns": [...]} every process (one per stream, each with its own MCP server)
takes, for each message, the first turn not yet claimed by any process whose "expect" all appear in the message; a turn
is claimed once across processes (a file in <tape>.claims/). Without "match" turns are replayed in order.
The director (A22): a control_request {"subtype": "interrupt"} on stdin is answered at once and cuts the turn being
played (its result is the CLI's interrupted one: error_during_execution, aborted_streaming); a turn's "context": n
reports n tokens of context in the result's iterations; with a file `resume-fails` next to the tape, a process started
with --resume exits at once (a session that can't be resumed).
Stdlib only."""
import json
import os
import re
import subprocess
import queue
import sys
import threading
import time

LOG = os.environ.get("FAKE_CLAUDE_LOG")


def log(**kv):
    if LOG:
        with open(LOG, "a") as f:
            f.write(json.dumps(kv) + "\n")


WRITE = threading.Lock()
CUT = threading.Event()


class Cut(Exception):
    pass


def nap(s):
    """A sleep an interrupt cuts short."""
    end = time.time() + s
    while time.time() < end:
        if CUT.is_set():
            raise Cut()
        time.sleep(0.02)


def out(v):
    t = time.time()
    with WRITE:
        sys.stdout.write(json.dumps(v) + "\n")
        sys.stdout.flush()
    took = time.time() - t
    if v.get("type") != "stream_event" or took > 0.05:
        log(wrote=v.get("type"), t=t, write_s=took)


def stream_text(text, chunk=12, every=0.05):
    for i in range(0, len(text), chunk):
        out({"type": "stream_event", "event": {"type": "content_block_delta", "index": 0,
                                                "delta": {"type": "text_delta", "text": text[i:i + chunk]}}})
        nap(every)
    out({"type": "stream_event", "event": {"type": "content_block_stop", "index": 0}})
    out({"type": "assistant", "message": {"content": [{"type": "text", "text": text}]}})


argv = sys.argv[1:]
log(argv=argv, config_dir=os.environ.get("CLAUDE_CONFIG_DIR"), api_key="ANTHROPIC_API_KEY" in os.environ)
if "--resume" in argv and os.path.exists(os.path.join(os.path.dirname(os.environ["FAKE_CLAUDE_TAPE"]), "resume-fails")):
    log(resume_failed=argv[argv.index("--resume") + 1])
    sys.exit(1)
cfg = json.load(open(argv[argv.index("--mcp-config") + 1]))
server = cfg["mcpServers"]["katniss"]
mcp = subprocess.Popen([server["command"]] + server["args"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True,
                       bufsize=1)
next_id = [0]


def rpc(method, params=None, notify=False):
    msg = {"jsonrpc": "2.0", "method": method}
    if params is not None:
        msg["params"] = params
    if not notify:
        next_id[0] += 1
        msg["id"] = next_id[0]
    mcp.stdin.write(json.dumps(msg) + "\n")
    mcp.stdin.flush()
    if notify:
        return None
    while True:
        line = mcp.stdout.readline()
        if not line:
            raise SystemExit("her MCP server closed")
        r = json.loads(line)
        if r.get("id") == msg["id"]:
            return r


rpc("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "claude-code", "version": "0"}})
rpc("notifications/initialized", notify=True)
def valid_tool(t):
    """As the real client checks tools/list (2026-11-29: it refused the whole list over one `"title": null`)."""
    if not isinstance(t.get("name"), str):
        return False
    for k in ("title", "description"):
        if k in t and not isinstance(t[k], str):
            return False
    if not isinstance(t.get("inputSchema"), dict) or t["inputSchema"].get("type") != "object":
        return False
    a = t.get("annotations", {})
    if not isinstance(a, dict) or ("title" in a and not isinstance(a["title"], str)):
        return False
    return all(isinstance(a[h], bool) for h in ("readOnlyHint", "destructiveHint", "idempotentHint", "openWorldHint")
               if h in a)


listed = rpc("tools/list")["result"]["tools"]
# A test can make her server fail to load (a file `no-tools` next to the tape).
no_tools = os.path.exists(os.path.join(os.path.dirname(os.environ["FAKE_CLAUDE_TAPE"]), "no-tools"))
server_ok = all(valid_tool(t) for t in listed) and not no_tools
tools = [t["name"] for t in listed] if server_ok else []
log(tools=tools, server_ok=server_ok)
TAPE_PATH = os.environ["FAKE_CLAUDE_TAPE"]
tape_doc = json.load(open(TAPE_PATH))
tape = tape_doc["turns"]
MATCH = bool(tape_doc.get("match"))
saved = {}


def claim(content):
    """The first unclaimed turn whose expectations the message meets (match mode), claimed across processes."""
    claims = TAPE_PATH + ".claims"
    os.makedirs(claims, exist_ok=True)
    for i, t in enumerate(tape):
        if all(e in content for e in t.get("expect", [])):
            try:
                os.close(os.open(os.path.join(claims, str(i)), os.O_CREAT | os.O_EXCL | os.O_WRONLY))
            except FileExistsError:
                continue
            log(claimed=i, pid=os.getpid())
            return t
    return None


def lookup(path):
    as_int = path.startswith("int:")
    path = path[4:] if as_int else path
    parts = path.split(".")
    v = saved[parts[0]]
    for p in parts[1:]:
        v = v[int(p)] if isinstance(v, list) else v[p]
    return int(v) if as_int else v


def fill(v):
    if isinstance(v, str):
        m = re.fullmatch(r"\{\{(.+?)\}\}", v)
        if m:
            return lookup(m.group(1))
        return re.sub(r"\{\{(.+?)\}\}", lambda m: str(lookup(m.group(1))), v)
    if isinstance(v, list):
        return [fill(x) for x in v]
    if isinstance(v, dict):
        return {k: fill(x) for k, x in v.items()}
    return v


out({"type": "system", "subtype": "init", "tools": ["mcp__katniss__" + t for t in tools],
     "mcp_servers": [{"name": "katniss", "status": "connected" if server_ok else "failed"}]})
INBOX = queue.Queue()


def reader():
    for line in sys.stdin:
        if not line.strip():
            continue
        v = json.loads(line)
        if v.get("type") == "control_request":
            log(control=v.get("request", {}).get("subtype"), pid=os.getpid())
            if v.get("request", {}).get("subtype") == "interrupt":
                CUT.set()
            out({"type": "control_response", "response": {"subtype": "success", "request_id": v.get("request_id"),
                                                          "response": {"still_queued": []}}})
            continue
        INBOX.put(v)
    INBOX.put(None)


threading.Thread(target=reader, daemon=True).start()


def play(turn, n, problems):
    """Plays a turn's steps; the calls made. An interrupt raises Cut."""
    calls = 1
    for i, step in enumerate(turn["steps"]):
        if CUT.is_set():
            raise Cut()
        if "sleep" in step:
            nap(step["sleep"])
            continue
        if "stream" in step:
            stream_text(step["stream"], step.get("chunk", 12), step.get("every", 0.05))
            continue
        if "tool_start" in step:
            # She has begun a tool call (its arguments are still being written): Claude Code streams the block's start.
            out({"type": "stream_event", "event": {"type": "content_block_start", "index": 1,
                 "content_block": {"type": "tool_use", "id": f"early{n}-{i}", "name": "mcp__katniss__" + step["tool_start"],
                                   "input": {}}}})
            nap(step.get("for", 1.0))
            continue
        if "burst" in step:
            blob = "x" * 1000
            t = time.time()
            with WRITE:
                for _ in range(step["burst"] // 1000):
                    sys.stdout.write(json.dumps({"type": "stream_event", "event": {"type": "content_block_delta",
                                     "index": 9, "delta": {"type": "input_json_delta", "partial_json": blob}}}) + "\n")
                sys.stdout.flush()
            log(burst=step["burst"], write_s=time.time() - t)
            continue
        if "say" in step:
            out({"type": "assistant", "message": {"content": [{"type": "text", "text": step["say"]}]}})
            continue
        calls += 1
        args = fill(step.get("args", {}))
        tid = f"t{n}-{i}"
        out({"type": "assistant", "message": {"content": [
            {"type": "tool_use", "id": tid, "name": "mcp__katniss__" + step["tool"], "input": args}]}})
        r = rpc("tools/call", {"name": step["tool"], "arguments": args})
        if step.get("slow"):
            nap(step["slow"])
        res = r.get("result", {})
        text = "".join(c.get("text", "") for c in res.get("content", [])) or json.dumps(r.get("error"))
        is_error = bool(res.get("isError")) or "error" in r
        log(tool=step["tool"], args=args, result=res.get("structuredContent"), text=text, is_error=is_error)
        out({"type": "user", "message": {"content": [
            {"type": "tool_result", "tool_use_id": tid, "content": [{"type": "text", "text": text}],
             "is_error": is_error}]}})
        if "save" in step:
            saved[step["save"]] = res.get("structuredContent") or {}
        if step.get("expect") and step["expect"] not in text:
            problems.append(f"{step['tool']} answered {text[:300]!r}, not {step['expect']!r}")
            break
    return calls


n = 0
for msg in iter(INBOX.get, None):
    CUT.clear()
    content = msg["message"]["content"]
    if isinstance(content, list):
        # A message with parts (what the person attached): its text, then a marker for each part.
        texts, marks = [], []
        for c in content:
            if c.get("type") == "text":
                texts.append(c.get("text", ""))
            else:
                marks.append(f"[{c.get('type')} {c.get('source', {}).get('media_type', '')}]".replace(" ]", "]"))
        log(parts=[c.get("type") for c in content], pid=os.getpid())
        content = "\n".join(texts + marks)
    log(user=content, pid=os.getpid())
    if MATCH:
        turn = claim(content)
        if turn is None:
            log(mismatch=["no unclaimed turn matches the message"])
            out({"type": "result", "subtype": "success", "is_error": True, "result": "TAPE END: no turn matches"})
            continue
        n += 1
    else:
        if n >= len(tape):
            out({"type": "result", "subtype": "success", "is_error": True, "result": "TAPE END: no recorded turn left"})
            continue
        turn = tape[n]
        n += 1
    problems = [f"the message lacks {e!r}" for e in turn.get("expect", []) if e not in content]
    calls = 1
    try:
        if not problems:
            calls = play(turn, n, problems)
    except Cut:
        log(interrupted=True, pid=os.getpid())
        out({"type": "result", "subtype": "error_during_execution", "is_error": True, "stop_reason": None,
             "terminal_reason": "aborted_streaming", "num_turns": 1, "usage": {"input_tokens": 1, "output_tokens": 1}})
        continue
    if problems:
        log(mismatch=problems)
        out({"type": "result", "subtype": "success", "is_error": True, "result": "TAPE MISMATCH: " + "; ".join(problems)})
        continue
    if turn.get("final_stream"):
        stream_text(turn["final"], turn.get("chunk", 12), turn.get("every", 0.05))
    else:
        out({"type": "assistant", "message": {"content": [{"type": "text", "text": turn["final"]}]}})
    out({"type": "rate_limit_event", "rate_limit_info": {"status": "allowed", "unifiedWindows": {
        "five_hour": {"utilization": 0.2, "resetsAt": 4102444800}, "seven_day": {"utilization": 0.1, "resetsAt": 4102444900}}}})
    ctx = turn.get("context", 1010)
    out({"type": "result", "subtype": "success", "is_error": False, "result": turn["final"], "num_turns": calls,
         "stop_reason": "end_turn", "duration_ms": 5,
         "usage": {"input_tokens": 10, "cache_read_input_tokens": 1000, "output_tokens": 20,
                   "iterations": [{"input_tokens": 10, "cache_read_input_tokens": ctx - 10, "cache_creation_input_tokens": 0}]}})
mcp.stdin.close()
mcp.wait(timeout=5)
