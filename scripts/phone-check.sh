#!/usr/bin/env bash
# Everything that checks the phone web app (ui/phone/), in the order that fails fastest. No network, no model, no install.
#   scripts/phone-check.sh            logic + lint (node and python only)
#   scripts/phone-check.sh --browser  also the browser-driven checks (Playwright + Chromium already on the machine)
set -euo pipefail
cd "$(dirname "$0")/.."
node scripts/phone-tokens.mjs --check
python3 -I scripts/ds-lint.py
python3 -I scripts/ds-lint.py --phone
node scripts/phone-test.mjs
if [ "${1:-}" = "--browser" ]; then
  node scripts/phone-e2e.mjs
fi
