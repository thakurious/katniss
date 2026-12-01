#!/usr/bin/env bash
# Puts the current web app where the installed gateway serves it, and stamps it with a version so a phone that has the old one open
# reloads itself when it comes back to the front. No restart needed: the gateway reads the files per request.
#   scripts/phone-deploy.sh [dir]     default ~/.local/share/katniss/phone
set -euo pipefail
cd "$(dirname "$0")/.."
dest="${1:-$HOME/.local/share/katniss/phone}"
rm -rf "$dest.new" && cp -r ui/phone "$dest.new"
v=$(node scripts/phone-version.mjs "$dest.new")
rm -rf "$dest" && mv "$dest.new" "$dest"
echo "phone web app $v -> $dest"
