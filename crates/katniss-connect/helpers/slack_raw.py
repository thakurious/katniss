#!/usr/bin/env python3
"""Read-only Slack helper for Katniss: the raw blocks, attachments and files of messages, and the files downloaded.

Runs inside the human's own `slack-mcp` environment (`uv run --directory <server_dir> python slack_raw.py <op>`), so it
uses the same signed-in Slack session as `slack-mcp` and nothing else: no new login, no token ever printed or returned.
It can only READ: `conversations.history`, `conversations.replies`, `files.info`, `files.list` (a probe of the token's
`files:read`), `auth.test` and a GET of a file's private URL. Request on stdin (JSON), answer on stdout (JSON, one line).

  fetch     {"channel": "D1", "items": [{"ts": "1.0", "thread_ts": null}]}
            -> {"messages": {"<ts>": {"blocks": [...], "attachments": [...], "files": [...], "text": "..."}}}
  info      {"file": "F1"}
            -> {"file": {...the useful fields...}, "shares": [{"channel": "D1", "ts": "1.0", "thread_ts": null}]}
  scopes    {}
            -> {"token_kind": "xoxc", "scopes": ["files:read", ...] | null, "files_read": true | false | null, "error": "..."}
  download  {"dir": "/private/cache", "max_bytes": 26214400, "files": [{"id": "F1", "name": "a.png", "url": "https://files.slack.com/..."}]}
            -> {"files": {"<id>": {"path": "...", "bytes": 12} | {"error": "..."}}}
"""
import json
import os
import re
import sys
import urllib.error
import urllib.parse
import urllib.request

os.environ["SLACK_MCP_READONLY"] = "1"  # the client then refuses any method outside its read list, whatever we call

import slack_mcp.client as _client  # noqa: E402
from slack_mcp.client import SlackClient, SlackError  # noqa: E402
from slack_mcp.session import SessionError  # noqa: E402

# Two more reads, both of the files the person's own session can already see (the write refusal stays for everything else).
_client.READ_METHODS = frozenset(set(getattr(_client, "READ_METHODS", ())) | {"files.info", "files.list"})

FILE_KEYS = ("id", "name", "title", "mimetype", "filetype", "size", "url_private", "url_private_download",
             "original_w", "original_h", "permalink", "mode", "preview", "file_access", "is_external")
ATTACHMENT_KEYS = ("fallback", "pretext", "title", "title_link", "text", "fields", "blocks", "author_name", "footer",
                   "image_url", "ts")


def host_ok(url):
    p = urllib.parse.urlparse(url)
    h = (p.hostname or "").lower()
    return p.scheme == "https" and (h == "slack.com" or h.endswith(".slack.com") or h.endswith(".slack-edge.com")
                                    or h == "slack-files.com" or h.endswith(".slack-files.com"))


def slim(msg):
    out = {"text": msg.get("text") or ""}
    if msg.get("blocks"):
        out["blocks"] = msg["blocks"]
    if msg.get("files"):
        out["files"] = [{k: f[k] for k in FILE_KEYS if f.get(k) is not None} for f in msg["files"]]
    if msg.get("attachments"):
        out["attachments"] = [{k: a[k] for k in ATTACHMENT_KEYS if a.get(k) is not None} for a in msg["attachments"]]
    return out


def info(c, req):
    fid = re.sub(r"[^A-Za-z0-9]", "", req.get("file") or "")
    if not fid:
        raise SlackError("no file id")
    f = c.call("files.info", {"file": fid}).get("file") or {}
    out = {k: f[k] for k in FILE_KEYS + ("created", "user") if f.get(k) is not None}
    shares = []
    for kind in ("public", "private"):
        for channel, items in ((f.get("shares") or {}).get(kind) or {}).items():
            for it in items or []:
                shares.append({"channel": channel, "ts": it.get("ts"), "thread_ts": it.get("thread_ts")})
    return {"file": out, "shares": shares}


def scope_verdict(header, probe_error):
    """What the token can do with files: the probe (a `files.list` that worked or did not) decides; Slack's X-OAuth-Scopes
    header is only the fallback when the probe failed for another reason. A signed-in desktop session lists the classic
    scopes (`client`, `read`, `post`, …), of which `read` covers files; a granular token needs `files:read`."""
    scopes = sorted(x.strip() for x in header.split(",") if x.strip()) if header else None
    if probe_error is None:
        files_read = True
    elif probe_error in ("missing_scope", "not_allowed_token_type", "no_permission", "access_denied"):
        files_read = False
    elif scopes is not None:
        files_read = bool({"files:read", "read", "client", "admin"} & set(scopes))
    else:
        files_read = None
    out = {"scopes": scopes, "files_read": files_read}
    if probe_error is not None:
        out["error"] = probe_error
    return out


def scopes(c, req):
    headers = dict(c._headers())
    headers["Content-Type"] = "application/x-www-form-urlencoded"
    request = urllib.request.Request("https://slack.com/api/auth.test", data=b"", headers=headers, method="POST")
    with urllib.request.urlopen(request, timeout=30) as resp:
        header = resp.headers.get("X-OAuth-Scopes")
        payload = json.loads(resp.read().decode())
    if not payload.get("ok"):
        raise SlackError(payload.get("error") or "auth.test failed")
    probe_error = None
    try:
        c.call("files.list", {"count": "1"})
    except SlackError as e:
        probe_error = str((getattr(e, "payload", None) or {}).get("error") or e)[:100]
    out = scope_verdict(header, probe_error)
    # Only the kind of token (xoxc = the desktop session, xoxb = an app's bot, xoxp = a user token), never the token.
    out["token_kind"] = str(getattr(getattr(c, "session", None), "token", "") or "").split("-")[0][:4] or None
    return out


def fetch(c, req):
    channel = req["channel"]
    items = req.get("items") or []
    found = {}
    wanted = {i["ts"] for i in items}
    main = [i["ts"] for i in items if not i.get("thread_ts") or i["thread_ts"] == i["ts"]]
    threads = {}
    for i in items:
        if i.get("thread_ts") and i["thread_ts"] != i["ts"]:
            threads.setdefault(i["thread_ts"], []).append(i["ts"])
    if main:
        cursor = ""
        for _ in range(5):
            payload = {"channel": channel, "limit": "200", "oldest": min(main), "latest": max(main), "inclusive": "true"}
            if cursor:
                payload["cursor"] = cursor
            r = c.call("conversations.history", payload)
            for m in r.get("messages") or []:
                if m.get("ts") in wanted:
                    found[m["ts"]] = slim(m)
            cursor = (r.get("response_metadata") or {}).get("next_cursor") or ""
            if not cursor or all(t in found for t in main):
                break
    for parent, tss in threads.items():
        cursor = ""
        for _ in range(5):
            payload = {"channel": channel, "ts": parent, "limit": "200", "oldest": min(tss), "latest": max(tss),
                       "inclusive": "true"}
            if cursor:
                payload["cursor"] = cursor
            r = c.call("conversations.replies", payload)
            for m in r.get("messages") or []:
                if m.get("ts") in wanted:
                    found[m["ts"]] = slim(m)
            cursor = (r.get("response_metadata") or {}).get("next_cursor") or ""
            if not cursor or all(t in found for t in tss):
                break
    return {"messages": found}


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *a, **k):
        return None  # redirects are followed by hand, only to Slack's own hosts: the cookie never goes elsewhere


def safe_name(name):
    base = re.sub(r"[^A-Za-z0-9._ -]", "_", os.path.basename(name or "file")).strip(" .") or "file"
    return base[:120]


def get(c, url, max_bytes):
    opener = urllib.request.build_opener(NoRedirect)
    for _ in range(4):
        if not host_ok(url):
            raise SlackError("not a Slack file address")
        req = urllib.request.Request(url, headers=c._headers(), method="GET")
        try:
            resp = opener.open(req, timeout=60)
        except urllib.error.HTTPError as e:
            if e.code in (301, 302, 303, 307, 308) and e.headers.get("Location"):
                url = urllib.parse.urljoin(url, e.headers["Location"])
                continue
            raise SlackError(f"HTTP {e.code}")
        with resp:
            ctype = (resp.headers.get("Content-Type") or "").lower()
            data = resp.read(max_bytes + 1)
        if len(data) > max_bytes:
            raise SlackError("larger than the limit")
        return data, ctype
    raise SlackError("too many redirects")


def download(c, req):
    d = req["dir"]
    os.makedirs(d, mode=0o700, exist_ok=True)
    os.chmod(d, 0o700)
    out = {}
    for f in req.get("files") or []:
        fid = re.sub(r"[^A-Za-z0-9]", "", f.get("id") or "") or "x"
        path = os.path.join(d, f"{fid}-{safe_name(f.get('name'))}")
        try:
            if os.path.isfile(path) and os.path.getsize(path) > 0:
                out[f["id"]] = {"path": path, "bytes": os.path.getsize(path), "cached": True}
                continue
            data, ctype = get(c, f["url"], int(req.get("max_bytes") or 25 * 1024 * 1024))
            if ctype.startswith("text/html") and not path.lower().endswith((".html", ".htm")):
                raise SlackError("Slack answered with a page instead of the file (signed out?)")
            tmp = path + ".part"
            fd = os.open(tmp, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
            with os.fdopen(fd, "wb") as fh:
                fh.write(data)
            os.replace(tmp, path)
            out[f["id"]] = {"path": path, "bytes": len(data)}
        except (SlackError, OSError, urllib.error.URLError, TimeoutError) as e:
            out[f.get("id") or "?"] = {"error": str(e)[:200]}
    return {"files": out}


def main():
    op = sys.argv[1] if len(sys.argv) > 1 else ""
    try:
        req = json.load(sys.stdin)
        c = SlackClient()
        if op == "fetch":
            res = fetch(c, req)
        elif op == "download":
            res = download(c, req)
        elif op == "info":
            res = info(c, req)
        elif op == "scopes":
            res = scopes(c, req)
        else:
            raise SlackError(f"unknown op {op!r}")
        print(json.dumps(res))
    except (SessionError, SlackError, KeyError, ValueError, OSError, urllib.error.URLError) as e:
        print(json.dumps({"ok": False, "error": str(e)[:300]}))


if __name__ == "__main__":
    main()
