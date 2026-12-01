#!/usr/bin/env bash
# Everything that checks the phone web app (ui/phone/), in the order that fails fastest. No network, no model, no install.
#   scripts/phone-check.sh            logic + lint (node and python only)
#   scripts/phone-check.sh --browser  also the browser-driven checks (Playwright + Chromium already on the machine)
#   scripts/phone-check.sh --gateway  also the app against the REAL gateway (build it first: cargo build -p katniss-gateway;
#                                     KATNISS_GATEWAY_BIN or CARGO_TARGET_DIR say where it is)
set -euo pipefail
cd "$(dirname "$0")/.."
node scripts/phone-tokens.mjs --check
python3 -I scripts/ds-lint.py
python3 -I scripts/ds-lint.py --phone
node scripts/phone-test.mjs
if [ "${1:-}" = "--browser" ]; then
  node scripts/phone-e2e.mjs
fi
if [ "${1:-}" = "--gateway" ]; then
  node scripts/phone-e2e.mjs
  node scripts/phone-gateway-e2e.mjs
fi
