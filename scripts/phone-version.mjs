#!/usr/bin/env node
// Writes `version.json` ({"v": "<12 hex>"}: a hash of every file of the web app) into a copy of ui/phone, so the app on the phone can see
// that the laptop has a newer one (js/update.js). Not kept in the repo: it changes with every edit.
//   node scripts/phone-version.mjs <dir>          the dir is the installed copy (default ~/.local/share/katniss/phone)
import { createHash } from "node:crypto";
import { readdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import path from "node:path";

export function versionOf(dir) {
  const h = createHash("sha256");
  const walk = (d) => {
    for (const name of readdirSync(d).sort()) {
      const p = path.join(d, name);
      if (statSync(p).isDirectory()) walk(p);
      else if (name !== "version.json") {
        h.update(path.relative(dir, p));
        h.update(readFileSync(p));
      }
    }
  };
  walk(dir);
  return h.digest("hex").slice(0, 12);
}

if (import.meta.url === new URL(`file://${process.argv[1]}`).href) {
  const dir = process.argv[2] || path.join(process.env.HOME, ".local/share/katniss/phone");
  const v = versionOf(dir);
  writeFileSync(path.join(dir, "version.json"), JSON.stringify({ v }) + "\n");
  console.log(v);
}
