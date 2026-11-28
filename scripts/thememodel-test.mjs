// Unit tests for ui/qml/Katniss/ThemeModel.js (Phase 17, design system tokens) under node:
//   node scripts/thememodel-test.mjs [--print]
// Derives every token for each Omarchy theme the way Theme.qml does and asserts the design system's
// contrast promises on the worst ground (Frosted 0.94 over a black and a white backdrop, and Solid 0.98).
import { readFileSync, readdirSync, existsSync } from "node:fs";
import { homedir } from "node:os";
import vm from "node:vm";
import assert from "node:assert/strict";

const src = readFileSync(new URL("../ui/qml/Katniss/ThemeModel.js", import.meta.url), "utf8")
  .replace(/^\.pragma library\s*$/m, "");
const M = {};
vm.runInNewContext(src + "\nthis.M = { derive, pairs, floor, hex, toHex, mix, contrast, oklch, isLight };", M);
const T = M.M;
const print = process.argv.includes("--print");
let n = 0;
const test = (name, f) => { f(); n++; };

// Theme.qml's loadColors: background/foreground/accent, falling back to color0/color7/color4.
function parse(text) {
  const v = {};
  for (const line of text.split("\n")) {
    const m = line.match(/^\s*([A-Za-z0-9_-]+)\s*=\s*["']?(#[0-9A-Fa-f]{6})/);
    if (m) v[m[1]] = m[2];
  }
  return { background: v.background || v.color0, foreground: v.foreground || v.color7, accent: v.accent || v.color4 || v.foreground };
}

const dirs = ["/usr/share/omarchy/themes", `${homedir()}/.config/omarchy/themes`];
const themes = [];
for (const d of dirs) {
  if (!existsSync(d)) continue;
  for (const name of readdirSync(d).sort()) {
    const f = `${d}/${name}/colors.toml`;
    if (existsSync(f)) themes.push({ name, colors: parse(readFileSync(f, "utf8")) });
  }
}

test("every Omarchy theme keeps every promised contrast", () => {
  assert.ok(themes.length >= 20, `found ${themes.length} themes`);
  const failures = [];
  for (const { name, colors } of themes) {
    for (const alpha of [0.94, 0.98]) {
      const p = T.pairs(colors, alpha);
      for (const [pair, r] of Object.entries(p))
        if (r < T.floor(pair) - 0.005) failures.push(`${name} @${alpha} ${pair} ${r.toFixed(2)}`);
      if (print && alpha === 0.94)
        console.log(name.padEnd(18), Object.entries(p).map(([k, v]) => `${k.split(" ")[0]} ${v.toFixed(1)}`).join("  "));
    }
  }
  assert.deepEqual(failures, []);
});

test("the live theme reproduces the design system's published dark values", () => {
  // The design system's dark column is this theme (a solid panel, so the overlays composite on the background).
  const live = { background: "#0c0b0c", foreground: "#fafcfb", accent: "#b59790" };
  const t = T.derive(live, 1);
  const bg = T.hex(live.background);
  const solid = (c) => T.toHex(c[3] < 1 ? T.mix(c, bg, c[3]) : c);
  assert.equal(t.mode, "dark");
  assert.equal(solid(t.surface1), "#161516");
  assert.equal(solid(t.surface2), "#1b1b1c");
  assert.equal(solid(t.selected), "#242324");
  assert.equal(T.toHex(t.raised), "#1e1d1e");
  assert.equal(solid(t.border), "#242324");
  assert.equal(solid(t.borderStrong), "#3c3b3c");
  assert.equal(T.toHex(t.accentText), "#b59790");
  assert.equal(T.toHex(t.onAccent), "#000000");
  assert.equal(T.toHex(t.success), "#89d298");
  assert.equal(T.toHex(t.warning), "#ebb16c");
  assert.equal(T.toHex(t.danger), "#fda19a");
  assert.equal(T.toHex(t.info), "#7fc5ff");
});

test("light themes are detected and use the light tone set", () => {
  const latte = themes.find((t) => t.name === "catppuccin-latte");
  assert.ok(latte, "catppuccin-latte installed");
  const t = T.derive(latte.colors, 1); // the published light column is a solid panel; Frosted may step a tone darker
  assert.equal(t.mode, "light");
  assert.equal(T.toHex(t.raised), "#ffffff");
  assert.equal(T.toHex(t.success), "#007026");
  assert.equal(T.toHex(t.onAccent), "#ffffff");
});

test("status tones keep their meaning whatever the theme's ANSI colours say", () => {
  // The live theme's `yellow` is a purple (#6B5E73); warning must still be amber.
  const t = T.derive({ background: "#0c0b0c", foreground: "#fafcfb", accent: "#b59790" }, 0.94);
  const [r, g, b] = t.warning;
  assert.ok(r > g && g > b, "warning is amber (r > g > b)");
  const [r2, g2, b2] = t.info;
  assert.ok(b2 > r2, "info is blue");
});

test("text tiers are ordered: text > secondary > tertiary in contrast", () => {
  for (const { name, colors } of themes) {
    const t = T.derive(colors, 0.94);
    const bg = T.hex(colors.background);
    const c = (x) => T.contrast(x, bg);
    assert.ok(c(t.text) >= c(t.textSecondary) && c(t.textSecondary) > c(t.textTertiary), name);
  }
});

console.log(`thememodel: ${n} tests passed over ${themes.length} themes`);
