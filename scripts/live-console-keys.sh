#!/bin/bash
# The console's keys on the live desktop, as a person presses them (2026-11-30: Esc did nothing live while every
# offscreen test passed: the keyboard never reached her window). Opens the console with a tap of the talk key, then
# types and presses keys with `wtype`, each only while the shell's `katniss-keys` trace says her typing line holds the
# keyboard (otherwise it stops: a key would land in whatever window has focus). Never presses Enter: nothing is sent
# to her. Reads what the panel draws with `katniss-panel island list`.
#   scripts/live-console-keys.sh
d=$(for x in $(ls -td /run/user/"$(id -u)"/quickshell/by-id/*/); do grep -aq "omarchy/shell" "$x/log.log" && { echo "$x"; break; }; done)
[ -n "$d" ] || { echo "no live shell log"; exit 1; }
focused() { grep -a "katniss-keys" "$d/log.log" | tail -1 | grep -q '"wanted":true.*"active":true,"typing":true'; }
state() { katniss-panel island list 2>/dev/null | python3 -c '
import json,sys
a=[x for x in json.load(sys.stdin) if x.get("id")=="katniss.voice"]
c=(a[0].get("console") if a else None) or {}
print(json.dumps({"shown": bool(c), "shape": c.get("shape"), "focus": c.get("focus"), "tabs": len(c.get("tabs") or [])}))'; }
send() { if focused; then wtype "$@"; sleep 0.8; else echo "STOP: the console doesn't hold the keyboard"; exit 1; fi; }
katniss listen start >/dev/null; katniss listen stop >/dev/null; sleep 1.5
echo "tap, open to type: $(state)"
send "hi"
send -M ctrl -M shift n -m shift -m ctrl; echo "Ctrl Shift N, a new tab: $(state)"
send -M ctrl -k Delete -m ctrl; echo "Ctrl Delete with text typed (the tab stays): $(state)"
send -k BackSpace -k BackSpace; send -M ctrl -k Delete -m ctrl; echo "Ctrl Delete on an empty line (closed): $(state)"
send -k Escape; echo "Esc (folded): $(state)"
