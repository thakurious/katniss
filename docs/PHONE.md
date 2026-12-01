# The phone: turning it on, running it, taking it off (PLAN A33, D67)

Katniss on the phone is three pieces: the **web app** (`ui/phone/`, plain files), the **gateway** (`katniss-gateway`, a user
service that serves the files and `/v1` on a unix socket) and the **daemon** (`katnissd`, which decides what a phone may do).
`tailscale serve` puts the gateway on your tailnet over HTTPS. Nothing here is on by default: `phone.enabled` is false until you
say so, the unit is a file in `packaging/` that no script installs, and `tailscale serve` is a command only you run.

```
iPhone (Home Screen web app)  --HTTPS, tailnet only-->  tailscale serve --https=8443
   --> unix:$XDG_RUNTIME_DIR/katniss/gateway.sock (0600) --> katniss-gateway --> katnissd.sock (hello scope "gateway" / "phone")
```

Each call a phone makes passes four checks, the daemon's last: the tailnet (and your ACL, if you set one), the device token (and,
when it comes, the tailnet login that paired it), the gateway's edge (Host, Origin, sizes, rate limits), and the verdict of the op
(`allow`, `tap`, `slide`, `laptop`: default-deny, in `katniss-core/src/phone.rs`, listed in `docs/CAPABILITIES.md`).

## Turn it on (the commands you run; an agent never runs them)

Read `CLAUDE.md`'s rule on live config first: back up what you change and write the revert down. Every step below has its undo at
the end.

1. **Build and install the two binaries** (from the repo, release build):
   ```sh
   cargo build --release -p katnissd -p katniss -p katniss-gateway
   install -m 0755 target/release/katniss-gateway ~/.local/bin/katniss-gateway
   # katnissd and katniss as you normally install them (the gateway needs the daemon of this same version)
   ```
2. **Put the web app where the gateway looks.** The default is `~/.local/share/katniss/phone` (`phone.static_dir` changes it):
   ```sh
   mkdir -p ~/.local/share/katniss && cp -r ui/phone ~/.local/share/katniss/phone
   # or keep it live with the repo:  ln -s ~/Projects/katniss/ui/phone ~/.local/share/katniss/phone
   ```
   A file that is missing is a 404; nothing outside that folder is ever served. The page loads no script, font or image from the
   internet (`Content-Security-Policy: default-src 'self'`).
3. **Say what name `tailscale serve` will answer to** and switch the phone on, in `~/.config/katniss/config.toml`
   (back it up first: `cp config.toml config.toml.bak.katniss-$(date +%Y%m%d-%H%M%S)`):
   ```toml
   [phone]
   enabled = true
   host = "LAPTOP.TAILNET.ts.net:8443"   # exactly what the browser's address bar shows; with the port when it isn't 443
   # allow_hosts = ["localhost"]          # more names to accept (Host and Origin); `localhost` for a trial through the socket
   # login_header = "optional"            # required | optional | off: see "What is unverified"
   ```
   (`katniss settings set phone.enabled true` does the first line from Settings; `host` lives only in config.toml.) Restart
   the daemon to read `host`: `systemctl --user restart katnissd`.
4. **Install and start the gateway's unit** (a file copy and two `systemctl` lines; nothing else changes):
   ```sh
   mkdir -p ~/.config/systemd/user
   cp packaging/katniss-gateway.service ~/.config/systemd/user/
   systemctl --user daemon-reload
   systemctl --user enable --now katniss-gateway
   systemctl --user status katniss-gateway        # "listening on …/katniss/gateway.sock"
   ```
5. **Publish it on your tailnet: this is the line only you run.** It takes its own HTTPS port (8443: a separate origin, so nothing
   is shared with T3 Code on :443) and **never** `tailscale serve reset`, which would remove T3's:
   ```sh
   tailscale serve --bg --https=8443 unix:$XDG_RUNTIME_DIR/katniss/gateway.sock
   tailscale serve status                          # lists :443 (T3) and :8443 (this)
   ```
   Whether the installed Tailscale allows 8443 and a `unix:` target is spike P0 (A33.15 step 1); if it refuses, `tailscale serve
   --help` lists the ports, and the fallback is a `127.0.0.1:<port>` target with the same checks (the device token still stands).
6. **Pair the phone.** On the laptop: `katniss phone pair` (or say "pair my phone"). It prints an 8-character code (one use, five
   minutes) and, if `host` is set, a link and a **QR** drawn with the installed `qrencode` (`--svg FILE`, `--png FILE` write the
   image; with no `qrencode` it says so and prints the link). On the phone: scan the QR, or open `https://LAPTOP.TAILNET.ts.net:8443`
   in Safari → Share → Add to Home Screen → open it → type the code. The laptop then asks, in the terminal or in the console's
   confirm card, "A phone named iPhone is pairing from …. Allow?" The code alone is never enough.
   The QR holds `https://<host>/#p=<CODE>`: the code is in the URL **fragment**, so it never reaches the gateway or a log.

## Day to day

| | |
|---|---|
| `katniss phone status` | is the gateway running, is the phone on, what is paired, is it paused |
| `katniss phone list` | paired phones (last seen) and any waiting for your yes |
| `katniss phone approve [N]` / `--no` | say yes or no to a phone that is pairing |
| `katniss phone revoke [NAME]` | remove one: its stream drops within two seconds, its next call is a 401, its push sign-up is deleted |
| `katniss phone pause --minutes 60` / `resume` | every phone call is refused meanwhile |
| `systemctl --user stop katniss-gateway` | the off switch (the daemon keeps running; the phone says "The phone gateway is stopped") |
| `journalctl --user -u katniss-gateway` | the gateway's log: method, path, status; never a token or a body |

By voice: "pair my phone", "which phones are paired", "revoke my phone" (she asks first), "pause my phone for an hour". Every
phone call is audited (device, op, outcome, a line of words) and shown in the phone's Settings → Activity.

Limits (A33.3): 60 ops and 6 requests to her a minute per device (a spoken request is one of the six; its audio pieces are not ops), 5 wrong tokens or codes from one source in ten minutes lock it for
fifteen, bodies are capped (a request 64 kB at the gateway and 2000 characters at the daemon, a pairing 2 kB), one stream per
device, six calls in flight per device, tokens replaced every 7 days on use (the old one lives five more minutes).

## What a phone may not do

`laptop` verdicts (shell, windows, files, screen, root, her own repair, settings, sign-ins, deleting or forgetting data, the
clipboard, social posts, anything secret) are refused with "That needs your laptop." before anything runs, and the same list
applies to what *she* does during a turn that came from the phone. `tap` verdicts (mail, other Slack and Jira writes, a recording)
are previews the phone answers by id, once; `slide` verdicts (merging a pull request, deleting a Jira issue or a release,
removing a coding project, connecting) refuse a tap and need the app to say it was a slide. A spoken or typed "yes" on the phone is a request, never
a confirm.

## What is unverified (needs your iPhone; each is a spike in A33.15)

- **P0, partly settled on 2026-12-01 (Tailscale 1.104.2, from the laptop through its own tailnet name):** `tailscale serve --bg
  --https=8443 unix:…/gateway.sock` is accepted and serves; `Tailscale-User-Login` (and `-Name`, `-Profile-Pic`, `X-Forwarded-For`,
  `X-Forwarded-Proto`) arrive; **`Host` is rewritten to `localhost` and the name asked for arrives in `X-Forwarded-Host`** (the gateway
  reads that when `Host` is a loopback name); a client-sent `X-Forwarded-Host` is replaced by `serve`. Still open: that the event
  stream is not buffered, and iPhone Safari's own load. Original wording:
- **P0:** that `tailscale serve --https=8443` is allowed and accepts a `unix:` target, that `Tailscale-User-Login` arrives
  through it (with `login_header = "optional"` the device token is the authority and the header is an extra layer when it comes;
  `required` refuses a request without it; `off` ignores it), that the event stream is not buffered by `serve`, and that
  iPhone Safari loads it without a warning.
- **The QR and the Home Screen:** whether iOS honours the manifest's `start_url` when the page is added to the Home Screen after
  scanning. The gateway serves `/manifest.webmanifest?p=<CODE>` with `start_url` = `/#p=<CODE>` (only for eight letters and
  digits, `Cache-Control: no-store`), but a Home Screen app has its own storage and may start at `/` without the code. The code can
  always be typed.
- **Voice in** is built (A33.8; `design/system/08-views-phone.md` § Voice in): tested with a stand-in for whisper, through the real
  gateway and daemon. **Not verified on the iPhone:** the microphone and the AudioWorklet inside a Home Screen app (spike P2), the
  fragmented-mp4 fallback from Safari's MediaRecorder, and the speed target (press → text p50 ≤ 2.5 s) and the accuracy gate (the
  11-request set recorded on the phone, 11/11 key terms, names ≥ 14/15): those need the human's iPhone and voice; nothing here
  fakes them. Her ears need `katniss-hear` and the whisper model installed (`native/hear.sh`), as for the talk key; whisper stays
  loaded five minutes after the last request (the ears' own idle timer) and then exits.
- Web Push and the Shortcut are later steps (the gateway answers `/v1/shortcut` and `/v1/push` with `not_ready` and words).
- **Today, away and undo** are built from the laptop's own data (no calendar), see § Wire shapes of the design file.

## Take it off (the undo of each step above)

```sh
tailscale serve --https=8443 off                       # only that port; T3 on :443 is untouched
systemctl --user disable --now katniss-gateway
rm ~/.config/systemd/user/katniss-gateway.service && systemctl --user daemon-reload
katniss settings set phone.enabled false               # or restore config.toml from its .bak.katniss-* file
rm -rf ~/.local/share/katniss/phone ~/.local/bin/katniss-gateway
katniss phone revoke                                    # for each paired phone, before the line above if you still need the CLI
```
Also remove the phone from the Tailscale admin console if it is lost, and from iOS (Home Screen → remove app).
