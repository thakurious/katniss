#!/usr/bin/env python3
"""A15.0 spike: check the LinkedIn and X API details the docs leave open (docs/PLAN.md A15.0).

Throwaway: `almanac social …` replaces it in A15.1. Standard library only. Client ids and secrets come from the
keyring (`secret-tool`, see docs/SOCIAL-SETUP.md); tokens are stored there too and never printed. Nothing public
happens unless a `post`/`length` subcommand runs and the human types yes (or the agent passes --yes after the
human said yes in chat).

  a15-spike.py selftest                  local checks only (escaping, PKCE, test media, free port)
  a15-spike.py li auth | whoami          sign in to LinkedIn / show who the token belongs to
  a15-spike.py li video-status           upload a 4 s test video WITHOUT posting it; can w_member_social read its status?
  a15-spike.py li post [--raw] [--twice] [--public]   post typed text (Connections only unless --public)
  a15-spike.py li length                 post 3 001 characters (Connections only): is there a limit? deleted at once if it posts
  a15-spike.py li get <urn> | delete <urn>
  a15-spike.py x auth | whoami | refresh sign in to X / show the handle / rotate the refresh token once
  a15-spike.py x media                   upload one tiny image WITHOUT posting it ($0.015): check the console's usage after
  a15-spike.py x post [--twice]          post typed text ($0.015; a URL in it makes it $0.20)
  a15-spike.py x recent | delete <id>    my last 5 posts ($0.001 each) / delete one
"""
import argparse
import base64
import hashlib
import http.server
import json
import os
import secrets
import socket
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.parse
import urllib.request
import webbrowser

PORT = 47823
REDIRECT = f"http://127.0.0.1:{PORT}/callback"
LI_SCOPES = "openid profile w_member_social"
X_SCOPES = "tweet.read tweet.write users.read media.write offline.access"
LI_RESERVED = set("|{}@[]()<>#\\*_~")
WORK = tempfile.mkdtemp(prefix="a15-spike-")


# ---------- keyring, HTTP, sign-in ----------

def kr_get(key):
    r = subprocess.run(["secret-tool", "lookup", "service", "almanac", "key", key], capture_output=True, text=True)
    if r.returncode != 0 or not r.stdout.strip():
        sys.exit(f"keyring: no '{key}' yet (docs/SOCIAL-SETUP.md)")
    return r.stdout.strip()


def kr_put(key, label, value):
    r = subprocess.run(["secret-tool", "store", "--label", label, "service", "almanac", "key", key],
                       input=value, text=True, capture_output=True)
    if r.returncode != 0:
        sys.exit(f"keyring: could not store '{key}': {r.stderr.strip()}")


def call(method, url, token=None, headers=None, body=None, form=None, raw=None):
    """Returns (status, headers, bytes). Never raises on HTTP errors."""
    h = dict(headers or {})
    data = None
    if body is not None:
        data, h["Content-Type"] = json.dumps(body).encode(), "application/json"
    elif form is not None:
        data, h["Content-Type"] = urllib.parse.urlencode(form).encode(), "application/x-www-form-urlencoded"
    elif raw is not None:
        data, h["Content-Type"] = raw, "application/octet-stream"
    if token:
        h["Authorization"] = f"Bearer {token}"
    req = urllib.request.Request(url, data=data, method=method, headers=h)
    try:
        with urllib.request.urlopen(req, timeout=120) as r:
            return r.status, r.headers, r.read()
    except urllib.error.HTTPError as e:
        return e.code, e.headers, e.read()


def short(b, n=500):
    t = b.decode("utf-8", "replace") if isinstance(b, bytes) else str(b)
    return t if len(t) <= n else t[:n] + f"… ({len(t)} chars)"


def token_error(st, b):
    try:
        j = json.loads(b)
    except ValueError:
        j = {}
    return f"HTTP {st} {j.get('error', '')} {j.get('error_description', '')}".strip()


def confirm(args, what):
    if getattr(args, "yes", False):
        print(f"(--yes) {what}")
        return
    if not sys.stdin.isatty():
        sys.exit(f"needs a terminal to confirm, or --yes after the human agreed: {what}")
    if input(f"{what}\nType yes to go on: ").strip() != "yes":
        sys.exit("not done")


def wait_for_code(auth_url, state):
    got = {}

    class H(http.server.BaseHTTPRequestHandler):
        def do_GET(self):
            u = urllib.parse.urlparse(self.path)
            if u.path != "/callback":
                self.send_response(404)
                self.end_headers()
                return
            got.update({k: v[0] for k, v in urllib.parse.parse_qs(u.query).items()})
            ok = "code" in got and got.get("state") == state
            self.send_response(200)
            self.send_header("Content-Type", "text/plain; charset=utf-8")
            self.end_headers()
            self.wfile.write(b"Signed in. You can close this tab." if ok else b"Sign-in failed: see the terminal.")

        def log_message(self, *a):
            pass

    srv = http.server.HTTPServer(("127.0.0.1", PORT), H)
    srv.timeout = 5
    print("A browser tab opens to sign in (waiting up to 5 minutes)…")
    if not webbrowser.open(auth_url):
        print(f"Open this URL yourself:\n{auth_url}")
    deadline = time.time() + 300
    while "code" not in got and "error" not in got and time.time() < deadline:
        srv.handle_request()
    srv.server_close()
    if "error" in got:
        sys.exit(f"sign-in refused: {got.get('error')} {got.get('error_description', '')}")
    if "code" not in got:
        sys.exit("no answer within 5 minutes")
    if got.get("state") != state:
        sys.exit("state mismatch: ignoring this answer")
    return got["code"]


def pkce():
    verifier = secrets.token_urlsafe(64)  # 86 chars, within 43–128
    challenge = base64.urlsafe_b64encode(hashlib.sha256(verifier.encode()).digest()).rstrip(b"=").decode()
    return verifier, challenge


# ---------- test media ----------

def ffmpeg(*a):
    r = subprocess.run(["ffmpeg", "-hide_banner", "-loglevel", "error", "-y", *a], capture_output=True, text=True)
    if r.returncode != 0:
        sys.exit(f"ffmpeg: {r.stderr.strip()}")


def test_video():
    p = os.path.join(WORK, "test.mp4")
    ffmpeg("-f", "lavfi", "-i", "testsrc2=size=1280x720:rate=30", "-f", "lavfi", "-i", "anullsrc=r=48000:cl=stereo",
           "-t", "4", "-c:v", "libx264", "-profile:v", "high", "-pix_fmt", "yuv420p", "-b:v", "1M",
           "-c:a", "aac", "-shortest", "-movflags", "+faststart", p)
    return p


def test_image():
    p = os.path.join(WORK, "test.png")
    ffmpeg("-f", "lavfi", "-i", "color=c=0x445566:s=64x64", "-frames:v", "1", p)
    return p


def li_escape(text):
    return "".join("\\" + c if c in LI_RESERVED else c for c in text)


# ---------- LinkedIn ----------

def lih(args):
    return {"Linkedin-Version": args.li_version, "X-Restli-Protocol-Version": "2.0.0"}


def li_token():
    t = json.loads(kr_get("social-linkedin-token"))
    if t["expires_at"] < time.time():
        sys.exit("LinkedIn token expired: run `li auth` again")
    return t["access_token"]


def li_person(tok):
    st, _, b = call("GET", "https://api.linkedin.com/v2/userinfo", tok)
    if st != 200:
        sys.exit(f"userinfo: HTTP {st} {short(b)}")
    j = json.loads(b)
    return f"urn:li:person:{j['sub']}", j.get("name", "?")


def li_auth(args):
    cid, sec = kr_get("social-linkedin-client-id"), kr_get("social-linkedin-client-secret")
    state = secrets.token_urlsafe(16)
    url = "https://www.linkedin.com/oauth/v2/authorization?" + urllib.parse.urlencode(
        {"response_type": "code", "client_id": cid, "redirect_uri": REDIRECT, "state": state, "scope": LI_SCOPES})
    code = wait_for_code(url, state)
    st, _, b = call("POST", "https://www.linkedin.com/oauth/v2/accessToken", form={
        "grant_type": "authorization_code", "code": code, "redirect_uri": REDIRECT,
        "client_id": cid, "client_secret": sec})
    j = json.loads(b or b"{}") if st == 200 else {}
    if "access_token" not in j:
        sys.exit(f"token exchange: {token_error(st, b)}")
    expires_in = int(j.get("expires_in", 0))
    kr_put("social-linkedin-token", "Almanac LinkedIn token",
           json.dumps({"access_token": j["access_token"], "expires_at": int(time.time()) + expires_in}))
    print(f"LinkedIn token stored: expires in {expires_in // 86400} days; scope: {j.get('scope')}; "
          f"refresh token offered: {'yes' if 'refresh_token' in j else 'no'}")
    li_whoami(args)


def li_whoami(args):
    urn, name = li_person(li_token())
    print(f"LinkedIn: {name} ({urn})")


def li_video_status(args):
    tok = li_token()
    urn, _ = li_person(tok)
    path = test_video()
    size = os.path.getsize(path)
    print(f"test video: 4 s, 1280x720, {size} bytes (not posted)")
    st, _, b = call("POST", "https://api.linkedin.com/rest/videos?action=initializeUpload", tok, lih(args), body={
        "initializeUploadRequest": {"owner": urn, "fileSizeBytes": size, "uploadCaptions": False, "uploadThumbnail": False}})
    if st != 200:
        sys.exit(f"initializeUpload: HTTP {st} {short(b)}")
    v = json.loads(b)["value"]
    video, parts = v["video"], v["uploadInstructions"]
    print(f"initializeUpload: {video}, {len(parts)} part(s)")
    data, etags = open(path, "rb").read(), []
    for p in parts:
        st, h, b = call("PUT", p["uploadUrl"], raw=data[p["firstByte"]:p["lastByte"] + 1])
        etags.append(h.get("ETag"))
        print(f"PUT part {p['firstByte']}-{p['lastByte']}: HTTP {st}, ETag {'present' if h.get('ETag') else 'MISSING'}")
        if st >= 300:
            sys.exit(short(b))
    st, _, b = call("POST", "https://api.linkedin.com/rest/videos?action=finalizeUpload", tok, lih(args), body={
        "finalizeUploadRequest": {"video": video, "uploadToken": v.get("uploadToken", ""), "uploadedPartIds": etags}})
    print(f"finalizeUpload: HTTP {st} {short(b)}")
    for _ in range(24):
        st, _, b = call("GET", "https://api.linkedin.com/rest/videos/" + urllib.parse.quote(video, safe=""), tok, lih(args))
        print(f"GET /rest/videos/<urn>: HTTP {st} {short(b, 300)}")
        if st != 200 or json.loads(b).get("status") in ("AVAILABLE", "PROCESSING_FAILED"):
            break
        time.sleep(5)


def li_create(args, tok, urn, commentary, visibility):
    return call("POST", "https://api.linkedin.com/rest/posts", tok, lih(args), body={
        "author": urn, "commentary": commentary, "visibility": visibility,
        "distribution": {"feedDistribution": "MAIN_FEED", "targetEntities": [], "thirdPartyDistributionChannels": []},
        "lifecycleState": "PUBLISHED", "isReshareDisabledByAuthor": False})


def li_report(st, h, b):
    post = h.get("x-restli-id") if st == 201 else None
    print(f"POST /rest/posts: HTTP {st}" + (f" → {post}\n  https://www.linkedin.com/feed/update/{post}/" if post else f" {short(b)}"))
    return post


def li_post(args):
    tok = li_token()
    urn, name = li_person(tok)
    text = args.text or input("Text to post: ")
    commentary = text if args.raw else li_escape(text)
    visibility = "PUBLIC" if args.public else "CONNECTIONS"
    confirm(args, f"Post to LinkedIn as {name}, visible to {visibility}{', twice' if args.twice else ''}:\n---\n{text}\n---"
                  + ("\n(sent unescaped: --raw)" if args.raw else ""))
    li_report(*li_create(args, tok, urn, commentary, visibility))
    if args.twice:
        print("same body again (is a repeat refused as a duplicate?):")
        li_report(*li_create(args, tok, urn, commentary, visibility))


def li_length(args):
    tok = li_token()
    urn, name = li_person(tok)
    text = ("Almanac length test, please ignore. " * 90)[:3001]
    confirm(args, f"Post 3 001 characters to LinkedIn as {name}, Connections only, deleted at once if it is accepted")
    post = li_report(*li_create(args, tok, urn, li_escape(text), "CONNECTIONS"))
    if post:
        li_delete_urn(args, tok, post)


def li_get(args):
    st, _, b = call("GET", "https://api.linkedin.com/rest/posts/" + urllib.parse.quote(args.urn, safe=""), li_token(), lih(args))
    print(f"GET /rest/posts/<urn>: HTTP {st} {short(b)}")


def li_delete_urn(args, tok, urn):
    st, _, b = call("DELETE", "https://api.linkedin.com/rest/posts/" + urllib.parse.quote(urn, safe=""), tok,
                    {**lih(args), "X-RestLi-Method": "DELETE"})
    print(f"DELETE /rest/posts/<urn>: HTTP {st} {short(b)}")


def li_delete(args):
    confirm(args, f"Delete LinkedIn post {args.urn}")
    li_delete_urn(args, li_token(), args.urn)


# ---------- X ----------

def x_tokens():
    return json.loads(kr_get("social-x-token"))


def x_store(j, username=None, old=None):
    t = {"access_token": j["access_token"], "refresh_token": j.get("refresh_token"),
         "expires_at": int(time.time()) + int(j.get("expires_in", 0)), "username": username or (old or {}).get("username")}
    kr_put("social-x-token", "Almanac X token", json.dumps(t))
    return t


def x_access():
    t = x_tokens()
    if t["expires_at"] - 60 < time.time():
        t = x_do_refresh(t)
    return t


def x_do_refresh(t):
    st, _, b = call("POST", "https://api.x.com/2/oauth2/token", form={
        "grant_type": "refresh_token", "refresh_token": t["refresh_token"], "client_id": kr_get("social-x-client-id")})
    j = json.loads(b or b"{}") if st == 200 else {}
    if "access_token" not in j:
        sys.exit(f"refresh: {token_error(st, b)} (run `x auth` again)")
    new = x_store(j, old=t)  # written before the new access token is used: the old refresh token is now spent
    print(f"refreshed: new refresh token {'differs (rotated)' if new['refresh_token'] != t['refresh_token'] else 'is THE SAME'}; "
          f"access token valid {int(j.get('expires_in', 0)) // 60} min")
    return new


def x_auth(args):
    cid = kr_get("social-x-client-id")
    verifier, challenge = pkce()
    state = secrets.token_urlsafe(16)
    url = "https://x.com/i/oauth2/authorize?" + urllib.parse.urlencode({
        "response_type": "code", "client_id": cid, "redirect_uri": REDIRECT, "scope": X_SCOPES, "state": state,
        "code_challenge": challenge, "code_challenge_method": "S256"})
    code = wait_for_code(url, state)  # X wants the exchange within 30 s, so it follows at once
    st, _, b = call("POST", "https://api.x.com/2/oauth2/token", form={
        "grant_type": "authorization_code", "code": code, "redirect_uri": REDIRECT, "code_verifier": verifier, "client_id": cid})
    j = json.loads(b or b"{}") if st == 200 else {}
    if "access_token" not in j:
        sys.exit(f"token exchange: {token_error(st, b)}")
    t = x_store(j)
    print(f"X token stored: access {int(j.get('expires_in', 0)) // 60} min; refresh token: "
          f"{'yes' if t['refresh_token'] else 'NO'}; scope: {j.get('scope')}")
    x_whoami(args)


def x_whoami(args):
    t = x_access()
    st, _, b = call("GET", "https://api.x.com/2/users/me", t["access_token"])
    if st != 200:
        sys.exit(f"users/me: HTTP {st} {short(b)}")
    d = json.loads(b)["data"]
    if t.get("username") != d["username"]:
        t["username"] = d["username"]
        kr_put("social-x-token", "Almanac X token", json.dumps(t))
    print(f"X: @{d['username']} (id {d['id']})")


def x_refresh(args):
    x_do_refresh(x_tokens())


def x_media(args):
    t = x_access()
    path = test_image()
    confirm(args, "Upload one 64x64 test image to X without posting it (billed like a post: $0.015)")
    st, _, b = call("POST", "https://api.x.com/2/media/upload", t["access_token"], body={
        "media": base64.b64encode(open(path, "rb").read()).decode(), "media_category": "tweet_image"})
    print(f"POST /2/media/upload: HTTP {st} {short(b)}\nNow look at the usage/billing page in console.x.com: one Post: Create?")


def x_create(t, text):
    st, _, b = call("POST", "https://api.x.com/2/tweets", t["access_token"], body={"text": text})
    if st == 201:
        pid = json.loads(b)["data"]["id"]
        print(f"POST /2/tweets: HTTP 201 → https://x.com/{t.get('username') or 'i/web'}/status/{pid}")
    else:
        print(f"POST /2/tweets: HTTP {st} {short(b)}")


def x_post(args):
    t = x_access()
    text = args.text or input("Text to post: ")
    has_url = "http://" in text or "https://" in text or "www." in text
    confirm(args, f"Post to X as @{t.get('username')}{', twice' if args.twice else ''} "
                  f"(${'0.20' if has_url else '0.015'} each):\n---\n{text}\n---")
    x_create(t, text)
    if args.twice:
        print("same text again (is a repeat refused as a duplicate?):")
        x_create(t, text)


def x_recent(args):
    t = x_access()
    st, _, b = call("GET", "https://api.x.com/2/users/me", t["access_token"])
    uid = json.loads(b)["data"]["id"] if st == 200 else sys.exit(f"users/me: HTTP {st}")
    st, _, b = call("GET", f"https://api.x.com/2/users/{uid}/tweets?max_results=5", t["access_token"])
    print(f"GET /2/users/<me>/tweets: HTTP {st}")
    for p in (json.loads(b).get("data") or []) if st == 200 else []:
        print(f"  {p['id']}  {p['text'][:60]!r}")
    if st != 200:
        print(short(b))


def x_delete(args):
    confirm(args, f"Delete X post {args.id}")
    st, _, b = call("DELETE", f"https://api.x.com/2/tweets/{args.id}", x_access()["access_token"])
    print(f"DELETE /2/tweets/<id>: HTTP {st} {short(b)}")


# ---------- selftest ----------

def selftest(args):
    assert li_escape("Built (v2) #rust @me_x *wow* ~1") == "Built \\(v2\\) \\#rust \\@me\\_x \\*wow\\* \\~1"
    assert li_escape("plain text, nothing reserved.") == "plain text, nothing reserved."
    v, c = pkce()
    assert 43 <= len(v) <= 128 and "=" not in c and len(c) == 43
    vid = test_video()
    assert os.path.getsize(vid) >= 75_000, "LinkedIn needs ≥ 75 KB"
    img = test_image()
    assert os.path.getsize(img) < 5_000_000
    with socket.socket() as s:
        s.bind(("127.0.0.1", PORT))
    for key in ("social-linkedin-client-id", "social-linkedin-client-secret", "social-x-client-id"):
        r = subprocess.run(["secret-tool", "lookup", "service", "almanac", "key", key], capture_output=True, text=True)
        print(f"keyring {key}: {'present' if r.returncode == 0 and r.stdout.strip() else 'missing'}")
    print(f"selftest ok: escaping, PKCE, test video {os.path.getsize(vid)} B, test image {os.path.getsize(img)} B, port {PORT} free")


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--yes", action="store_true", help="skip the typed confirmation (only after the human agreed)")
    ap.add_argument("--li-version", default="202611", help="Linkedin-Version header (YYYYMM)")
    sub = ap.add_subparsers(dest="platform", required=True)
    sub.add_parser("selftest").set_defaults(fn=selftest)
    li = sub.add_parser("li").add_subparsers(dest="cmd", required=True)
    li.add_parser("auth").set_defaults(fn=li_auth)
    li.add_parser("whoami").set_defaults(fn=li_whoami)
    li.add_parser("video-status").set_defaults(fn=li_video_status)
    p = li.add_parser("post")
    p.add_argument("--raw", action="store_true", help="send the text unescaped (what does '(' do?)")
    p.add_argument("--twice", action="store_true", help="send the same body twice (duplicate check)")
    p.add_argument("--public", action="store_true", help="PUBLIC instead of CONNECTIONS")
    p.add_argument("--text")
    p.set_defaults(fn=li_post)
    li.add_parser("length").set_defaults(fn=li_length)
    for name, fn in (("get", li_get), ("delete", li_delete)):
        q = li.add_parser(name)
        q.add_argument("urn")
        q.set_defaults(fn=fn)
    x = sub.add_parser("x").add_subparsers(dest="cmd", required=True)
    for name, fn in (("auth", x_auth), ("whoami", x_whoami), ("refresh", x_refresh), ("media", x_media), ("recent", x_recent)):
        x.add_parser(name).set_defaults(fn=fn)
    p = x.add_parser("post")
    p.add_argument("--twice", action="store_true")
    p.add_argument("--text")
    p.set_defaults(fn=x_post)
    q = x.add_parser("delete")
    q.add_argument("id")
    q.set_defaults(fn=x_delete)
    args = ap.parse_args()
    args.fn(args)


if __name__ == "__main__":
    main()
