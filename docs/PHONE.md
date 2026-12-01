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

## Notifications (push): turn it on, check it

What she pushes, and when, is `docs/PLAN.md` A33.7 as built in `crates/katnissd/src/phone/{push,notify}.rs`. Short version: **a redacted
line of at most 90 characters and an id**, encrypted to the phone (RFC 8291), through the push service the phone's own subscription names
(Apple's `web.push.apple.com`: the one external hop; Apple sees ciphertext, its size and timing). Never the content: that is fetched after
the tap. It goes out only for a question of hers (a routine's, `ask_person`), a preview waiting for a tap, a finished coding thread, and, if
the phone asked for them, news and a routine's result; only if the item is **still unanswered**, has waited 20 seconds on the laptop, and
**you are not at the laptop** (locked, idle two minutes, or no console touch for three) unless the phone's "only when I'm away" is off;
never in her quiet rules, Do Not Disturb or the phone's quiet hours; **once** per item and phone (a table survives restarts); three at
once are one digest ("3 things need you"); a badge says how many need you.

1. **The key.** The laptop makes its push key (ES256, "VAPID") the first time it is asked and keeps it `0600` in
   `~/.local/share/katniss/phone-push/vapid.pkcs8` (not in the folder the gateway serves, never printed). Its public half is in
   `GET /v1/hello` as `vapid`; the app subscribes to *this* laptop with it. A new key (delete the file, restart the daemon) strands the
   phone's subscription: turn notifications off and on in the app.
2. **On the phone** (iOS 16.4 or later, the app on the Home Screen): Settings, Notifications, Allow. iOS asks once; the app posts the
   subscription to `POST /v1/push`, where the daemon checks that it names a real push service (Apple, Google, Mozilla, Microsoft; a
   `phone.push_hosts` entry adds one) before it keeps it. Turning it off in the app is `DELETE /v1/push`.
3. **Check it.** In the app, Settings, Notifications, *Send me a test notification*; or at the laptop `katniss phone test`; or say "send my
   phone a test notification". A test ignores the quiet rules and where you are (you asked). The words say what went wrong: no sign-up
   yet, the service refused it, it can't be reached, the sign-up had expired (and was dropped).
4. **Turn it off.** The app's switch; `katniss phone revoke` (its sign-up is deleted with it); or say "stop notifying my phone". Turning it
   *on* is only the phone's (iOS asks there).

Config (`~/.config/katniss/config.toml`, `[phone]`; every one has a default): `push_subject` (VAPID's contact, `mailto:` or `https:`; the
default `mailto:katniss@example.com` names nobody: change it if Apple ever refuses the push for it), `push_hosts` (more push services),
`push_format` (`classic`, the default: the service worker shows the notification, iOS 16.4+; or `declarative`: Declarative Web Push, iOS
18.4+, the phone draws it itself), `push_wait_secs` (20), `shortcut_wait_secs` (25).

**Not detectable here** (so not used): the lid (a closed lid is a sleeping laptop, and a sleeping laptop pushes nothing; when it wakes what
still waits is looked at afresh and the table keeps anything already pushed from going out again), and "idle for two minutes" is the
compositor's idle notice after `general.idle_after_secs` (five minutes by default), so away means locked, idle that long, or no console
touch for three minutes.

## The Siri Shortcut ("Ask Katniss")

`POST /v1/shortcut {text, speak?}` answers one request in one reply: `{said, state}` where `state` is `done`, `preview` (what you asked
changes something: it waits in the app, and a push says "Tap to confirm"), `needs_laptop`, `asleep` (the laptop is asleep or off), or
`working` (she needed more than `shortcut_wait_secs`: the answer is pushed when it is ready). It has a token of its own, narrower than the
app's: it works only on this one address (the app's token doesn't open it, and it opens nothing of the app's), it reads as the app does,
changes only what has an undo (a todo, a note), turns mail, Slack, Jira, a recording and anything that costs into previews that wait for
your tap, never answers a preview, and gets nothing that is the laptop's (shell, windows, files, settings, the clipboard). Her turn for it
is a phone turn: a Shortcut can be shared with its token inside, so what it asks never runs at once (D64's run-at-once is the app's and
the laptop's).

1. **Make the token** (shown once; a new one ends the old one; it is kept only as a hash): in the app, Settings, "Ask Katniss" shortcut,
   *Copy token*; or at the laptop `katniss phone token` (it prints the token, the whole header, the address and a QR of the token for the
   Shortcut's *Scan QR/Barcode*, `--svg FILE` writes it; the phone is told a token was made at the laptop). `katniss phone token --off`
   ends it. It shows in Settings, paired devices, as "Shortcut", and goes with its phone if the phone is removed.
2. **Build it** in the Shortcuts app, four actions: *Dictate Text* (stop listening after a pause) → *Get Contents of URL* (the address the
   app shows, `https://LAPTOP.TAILNET.ts.net:8443/v1/shortcut`; Method POST; Request Body JSON, field `text` = Dictated Text; header
   `Authorization` = `Bearer <token>`) → *Get Dictionary Value* for `said` → *Speak Text* (Siri's voice) or *Show Result*. Name it "Ask
   Katniss": "Hey Siri, ask Katniss", the Action Button or Back Tap run it. To branch on the answer, *Get Dictionary Value* for `state`.
   No signed `.shortcut` file can be made on Linux, so the recipe is by hand.
3. **Audio is not built.** `speak: "audio"` answers in words with `audio_note` saying so: her voice (Phonon, Delia) plays through the
   laptop's own speaker from a warm helper and can't hand back a WAV without taking the speaker, which would talk over a conversation in
   the room. Siri's *Speak Text* reads `said`.
4. **If it misbehaves:** `403 wrong_token` is the app's token in the Shortcut (or the Shortcut's elsewhere); `401` is a removed or wrong
   token (make a new one); `429` is more than six requests a minute; `503` with `state: "asleep"` is the laptop asleep. Every request is in
   Settings, Activity, as how it ended (`done`, `preview`, ...); her words are not kept there. The phone is told the first time a token is used.

## Day to day

| | |
|---|---|
| `katniss phone status` | is the gateway running, is the phone on, what is paired, is it paused |
| `katniss phone list` | paired phones (last seen) and any waiting for your yes |
| `katniss phone approve [N]` / `--no` | say yes or no to a phone that is pairing |
| `katniss phone revoke [NAME]` | remove one: its stream drops within two seconds, its next call is a 401, its push sign-up is deleted |
| `katniss phone pause --minutes 60` / `resume` | every phone call is refused meanwhile |
| `katniss phone test [NAME]` | send the phone a test notification |
| `katniss phone token [NAME]` / `--off` | make (or end) the Siri Shortcut's token; shown once |
| `systemctl --user stop katniss-gateway` | the off switch (the daemon keeps running; the phone says "The phone gateway is stopped") |
| `journalctl --user -u katniss-gateway` | the gateway's log: method, path, status; never a token or a body |

By voice: "pair my phone", "which phones are paired", "revoke my phone" (she asks first), "pause my phone for an hour", "send my phone a test
notification", "stop notifying my phone" (turning notifications on is the phone's: iOS asks there), "how do I set up the Siri shortcut?" (she says
where the token is shown; she never sees it). Every
phone call is audited (device, op, outcome, a line of words) and shown in the phone's Settings → Activity.

Limits (A33.3): 60 ops and 6 requests to her a minute per device (a spoken request is one of the six; its audio pieces are not ops), 5 wrong tokens or codes from one source in ten minutes lock it for
fifteen, bodies are capped (a request 64 kB at the gateway and 2000 characters at the daemon, a pairing 2 kB), one stream per
device, six calls in flight per device, tokens replaced every 7 days on use (the old one lives five more minutes).

## Full control (D71)

`phone.full_control` (Settings: "My phone has full control") lifts every phone-only limit below for the paired **app**: it can do what the
laptop can, with a tap as the yes on a preview and no slide. A Siri Shortcut's token and the watch stay narrower. Starting and approving
a pairing stay at the laptop. Turn it off with `katniss settings set phone.full_control false`. If a phone is lost: `katniss phone revoke`.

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
- **Today, away and undo** are built from the laptop's own data (no calendar), see § Wire shapes of the design file.
- **Push, on a real iPhone (spike P1, A33.15 step 3's live line):** that Apple's `web.push.apple.com` accepts what is sent (the VAPID
  header, `Topic`, `Urgency`, the encrypted body: all checked against RFC 8291/8292 and a fake service, none against Apple), and that it
  accepts `push_subject`'s default; that a **classic** push arrives on the lock screen in under five seconds (and a **Declarative** one on
  iOS 18.4+: `push_format = "declarative"` is written to Safari's format and never seen to work, and whether a page with a push handler
  shows a declarative push twice is unknown); that the **badge** draws; that a notification **mirrors to the Apple Watch** (read-only);
  and that a **tap opens the app on the item** (`/?item=<id>`, fetched with `GET /v1/item/<id>`; off the tailnet the page says "Connect to
  Tailscale to read more"). The iOS version of the iPhone is also still the assumption (18.4+ for Declarative).
- **The Shortcut, on a real iPhone (spikes S1, S2):** the recipe's actions and the `{said, state}` branch; *Dictate Text* and *Speak Text* in
  one run, p50 under six seconds on Wi-Fi; that *Get Contents of URL* waits out a 25-second answer; that a notification's tap opens the
  installed app (an *Open URL* action opens Safari, not the Home Screen app). **Audio** (`speak: "audio"`) is not built, so there is
  nothing to verify.
- **Web Push, end to end on a real iPhone** (A33.15 step 3's live acceptance) and **the Shortcut on a real iPhone** (step 6's): see the
  two sections below. The code, the encryption (RFC 8291's own example reproduces byte for byte) and the policy are tested against a fake
  push service and the real gateway; nothing has been sent to Apple yet.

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
