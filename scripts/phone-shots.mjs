#!/usr/bin/env node
// Screenshots of the phone web app (ui/phone/) at 393x852 against the mock gateway, board by board, next to the
// signed-off canvas ("Katniss on the phone and the watch"). Dev tool: it uses the Playwright and Chromium already
// installed on this machine (it installs nothing) and writes only to --out (default: a temp folder), never into the repo.
//
//   node scripts/phone-shots.mjs [--out DIR] [--only 2a,3b] [--canvas DIR_OF_dc.html_FILES] [--theme dark|light|both]
//
// Env: PLAYWRIGHT_DIR (default ~/.local/share/mise/installs/playwright/latest/node_modules/), CHROMIUM (default /usr/bin/chromium).
// With --canvas (the folder holding the canvas's project/*.dc.html, from the Artifact tool's read) it renders each board
// to <out>/canvas/<id>-<theme>.png and puts "app | canvas" side by side in <out>/pair/. The app's screenshots also fail the
// run on a console error, an uncaught exception or a CSP violation (the page's CSP is `default-src 'self'`).
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import path from "node:path";
import { startMock } from "./phone-mock-gateway.mjs";

const arg = (name, dflt) => {
  const i = process.argv.indexOf(`--${name}`);
  return i > 0 ? process.argv[i + 1] : dflt;
};
const OUT = arg("out", mkdtempSync(path.join(tmpdir(), "phone-shots-")));
const ONLY = (arg("only", "") || "").split(",").filter(Boolean);
const CANVAS = arg("canvas", "");
const THEMES = arg("theme", "both") === "both" ? ["dark", "light"] : [arg("theme", "dark")];
const PW = process.env.PLAYWRIGHT_DIR || `${process.env.HOME}/.local/share/mise/installs/playwright/latest/node_modules/`;
const { chromium } = createRequire(PW)("playwright");

const W = 393;
const H = 852;
const IOS = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_4 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.4 Mobile/15E148 Safari/604.1";
const ANDROID = "Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0 Mobile Safari/537.36";

mkdirSync(path.join(OUT, "app"), { recursive: true });
mkdirSync(path.join(OUT, "canvas"), { recursive: true });
mkdirSync(path.join(OUT, "pair"), { recursive: true });

const mock = await startMock({ speed: 0, pingMs: 60_000 });
const browser = await chromium.launch({ executablePath: process.env.CHROMIUM || "/usr/bin/chromium", args: ["--no-sandbox", "--use-fake-device-for-media-stream", "--use-fake-ui-for-media-stream"] });
const problems = [];

const call = (p) => fetch(`${mock.origin}${p}`).then((r) => r.json());

async function context(theme, { ios = false, height = H, permissions = [] } = {}) {
  const ctx = await browser.newContext({
    viewport: { width: W, height },
    deviceScaleFactor: 2,
    isMobile: true,
    hasTouch: true,
    userAgent: ios ? IOS : ANDROID,
    colorScheme: theme,
    reducedMotion: "reduce",
    permissions,
  });
  // the canvas draws a 59 px status area and a 34 px home indicator; a phone reports them as safe-area insets
  await ctx.addInitScript(() => {
    const insets = () => {
      const el = document.documentElement;
      if (!el) return;
      el.style.setProperty("--inset-top", "59px");
      el.style.setProperty("--inset-bottom", "34px");
    };
    insets();
    document.addEventListener("readystatechange", insets);
    document.addEventListener("DOMContentLoaded", insets);
    window.__csp = [];
    document.addEventListener("securitypolicyviolation", (e) => window.__csp.push(`${e.violatedDirective} ${e.blockedURI}`));
  });
  return ctx;
}

async function seeded(ctx, name = "iPhone") {
  const p = await call(`/__mock/pair-now?name=${encodeURIComponent(name)}`);
  const page = await ctx.newPage();
  watch(page);
  await page.goto(`${mock.origin}/icons/icon.svg`);
  await page.evaluate(
    ({ token, device }) =>
      new Promise((resolve, reject) => {
        const req = indexedDB.open("katniss-phone", 1);
        req.onupgradeneeded = () => req.result.createObjectStore("kv");
        req.onsuccess = () => {
          const tx = req.result.transaction("kv", "readwrite");
          tx.objectStore("kv").put(token, "token");
          tx.objectStore("kv").put(device, "device");
          tx.oncomplete = resolve;
          tx.onerror = () => reject(tx.error);
        };
      }),
    p,
  );
  return page;
}

function watch(page) {
  page.on("console", (m) => m.type() === "error" && !/favicon\.ico$/.test(m.location().url || "") && problems.push(`console: ${m.text()} ${m.location().url || ""}`));
  page.on("pageerror", (e) => problems.push(`pageerror: ${e.message}`));
  page.on("response", (r) => r.status() >= 400 && r.status() !== 401 && problems.push(`http ${r.status()}: ${r.url()}`));
}

async function open(page, theme, query = "") {
  await page.goto(`${mock.origin}/?theme=${theme}${query}`);
  await page.waitForSelector(".tabbar, .hero", { timeout: 5000 });
  await page.waitForTimeout(250);
}

const shot = async (page, id, theme, height = H) => {
  await page.waitForTimeout(350);
  const csp = await page.evaluate(() => window.__csp || []);
  for (const v of csp) problems.push(`csp: ${v}`);
  const file = path.join(OUT, "app", `${id}-${theme}.png`);
  await page.screenshot({ path: file, clip: { x: 0, y: 0, width: W, height } });
  return file;
};

const chip = (page, text) => page.locator(".chips .chip", { hasText: text }).first().click();
const tab = (page, label) => page.locator(`.tab:has-text("${label}")`).click();

// Each board: how to get the app into that state. {id, height?, ios?, run(page, theme, ctx)}
const BOARDS = [
  { id: "1a", ios: true, scenario: "fresh", fresh: true, run: async (p, t) => void (await p.goto(`${mock.origin}/?theme=${t}`), await p.waitForSelector(".hero")) },
  {
    id: "1b",
    scenario: "fresh",
    fresh: true,
    run: async (p, t) => {
      await p.goto(`${mock.origin}/?theme=${t}`);
      await p.waitForSelector("#code");
      await p.locator("#code").focus();
      await p.keyboard.type("K7QM4D");
    },
  },
  {
    id: "1c",
    scenario: "fresh",
    fresh: true,
    permissions: ["notifications"],
    run: async (p, t) => {
      // headless Chromium reports the microphone as denied; a phone that hasn't been asked says "prompt"
      await p.addInitScript(() => {
        const q = navigator.permissions.query.bind(navigator.permissions);
        navigator.permissions.query = (d) => (d && d.name === "microphone" ? Promise.resolve({ state: "prompt" }) : q(d));
      });
      await p.goto(`${mock.origin}/?theme=${t}`);
      await p.waitForSelector("#code");
      await p.locator("#code").focus();
      await p.keyboard.type(mock.code);
      await p.locator("button[type=submit]").click();
      await p.waitForSelector("#nm");
    },
  },
  {
    id: "2a",
    scenario: "idle",
    run: async (p, t) => {
      await open(p, t);
      await p.locator(".edge-mid").click();
      await p.locator(".edge-mid").click();
    },
  },
  {
    id: "2b",
    scenario: "idle",
    permissions: ["microphone"],
    run: async (p, t) => {
      await open(p, t);
      const box = await p.locator(".composer .round").boundingBox();
      await p.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
      await p.mouse.down();
      await p.waitForTimeout(1300);
    },
    after: async (p) => {
      await p.mouse.move(10, 700);
      await p.mouse.up();
    },
  },
  { id: "2c", scenario: "working", run: async (p, t) => void (await open(p, t), await chip(p, "Tidal links")) },
  { id: "2d", scenario: "receipts", run: async (p, t) => void (await open(p, t), await chip(p, "Tidal links")) },
  {
    id: "3a",
    scenario: "confirm",
    run: async (p, t) => {
      await open(p, t);
      await chip(p, "Mail");
      await p.locator("button", { hasText: "Review" }).first().click();
      await p.waitForSelector(".sheet.on");
    },
  },
  {
    id: "3b",
    scenario: "slide",
    run: async (p, t) => {
      await open(p, t);
      await chip(p, "PR 412");
      await p.locator("button", { hasText: "Review" }).first().click();
      await p.waitForSelector(".sheet.on");
    },
  },
  { id: "3c", scenario: "laptop", run: async (p, t) => void (await open(p, t), await chip(p, "Bluetooth")) },
  {
    id: "3d",
    scenario: "idle",
    run: async (p, t) => {
      await open(p, t);
      await p.locator(".composer .field").fill("when is my standup");
      await call("/__mock/asleep?mode=drop");
      await p.waitForSelector(".draft", { timeout: 8000 });
    },
  },
  { id: "4a", scenario: "inbox", run: async (p, t) => void (await open(p, t), await tab(p, "Inbox"), await p.waitForSelector(".item")) },
  { id: "4b", scenario: "inbox", run: async (p, t) => void (await p.goto(`${mock.origin}/?theme=${t}&item=a1`), await p.waitForSelector(".bigcard .quote")) },
  { id: "4c", scenario: "today", run: async (p, t) => void (await open(p, t), await tab(p, "Today"), await p.waitForSelector(".tiles")) },
  { id: "5a", scenario: "idle", height: 1180, run: async (p, t) => void (await open(p, t), await tab(p, "Settings"), await p.waitForSelector(".toggle")) },
  { id: "5b", scenario: "idle", height: 1180, run: async (p, t) => void (await open(p, t), await tab(p, "Settings"), await p.locator(".srow", { hasText: "What this phone may do" }).click(), await p.waitForSelector(".gpanel")) },
  { id: "5c", scenario: "idle", height: 1180, run: async (p, t) => void (await open(p, t), await tab(p, "Settings"), await p.locator(".srow", { hasText: "Action Button" }).click(), await p.waitForSelector(".recipe")) },
  { id: "6a", themes: ["light"], scenario: "idle", run: async (p, t) => void (await open(p, t), await p.locator(".edge-mid").click(), await p.locator(".edge-mid").click()) },
  {
    id: "6b",
    themes: ["light"],
    scenario: "confirm",
    run: async (p, t) => {
      await open(p, t);
      await chip(p, "Mail");
      await p.locator("button", { hasText: "Review" }).first().click();
      await p.waitForSelector(".sheet.on");
    },
  },
  { id: "6c", themes: ["light"], scenario: "inbox", run: async (p, t) => void (await open(p, t), await tab(p, "Inbox"), await p.waitForSelector(".item")) },
  // not canvas boards: extra states worth looking at
  { id: "x-watch", scenario: "idle", run: async (p, t) => void (await open(p, t), await tab(p, "Settings"), await p.locator(".srow", { hasText: "Apple Watch" }).click(), await p.waitForSelector(".sheet.on")), extra: true },
  { id: "x-quiet", scenario: "idle", run: async (p, t) => void (await open(p, t), await tab(p, "Settings"), await p.locator(".srow", { hasText: "Quiet hours" }).click(), await p.waitForSelector(".sheet.on")), extra: true },
  { id: "x-empty", scenario: "fresh", run: async (p, t) => void (await open(p, t)), extra: true },
  { id: "x-tailnet", scenario: "idle", run: async (p, t) => void (await open(p, t), await call("/__mock/asleep?mode=drop"), await p.waitForSelector(".awaygap", { timeout: 8000 })), extra: true },
];

const done = [];
for (const b of BOARDS) {
  if (ONLY.length && !ONLY.includes(b.id)) continue;
  for (const theme of b.themes || THEMES) {
    await call(`/__mock/scenario?name=${b.scenario}`);
    await call("/__mock/awake");
    const ctx = await context(theme, { ios: b.ios, height: b.height || H, permissions: b.permissions || [] });
    const page = b.fresh ? await ctx.newPage() : await seeded(ctx);
    if (b.fresh) watch(page);
    try {
      await b.run(page, theme);
      await shot(page, b.id, theme, b.height || H);
      if (b.after) await b.after(page);
      done.push(`${b.id}-${theme}`);
    } catch (e) {
      problems.push(`${b.id}-${theme}: ${e.message.split("\n")[0]}`);
      await page.screenshot({ path: path.join(OUT, "app", `${b.id}-${theme}-FAILED.png`) }).catch(() => {});
    }
    await ctx.close();
  }
}

// ---- the canvas boards, rendered static ------------------------------------------------------------------------------

const BOARD_FILE = { "1a": "Main", "1b": "Pair", "1c": "Allow", "2a": "Console", "2b": "Listen", "2c": "Working", "2d": "Receipts", "3a": "Confirm", "3b": "Slide", "3c": "Laptop", "3d": "Away", "4a": "Inbox", "4b": "Opened", "4c": "Today", "5a": "Settings", "5b": "May", "5c": "Siri", "6a": "Console", "6b": "Confirm", "6c": "Inbox" };
if (CANVAS) {
  for (const b of BOARDS.filter((x) => !x.extra)) {
    if (ONLY.length && !ONLY.includes(b.id)) continue;
    for (const theme of b.themes || THEMES) {
      let html;
      try {
        html = readFileSync(path.join(CANVAS, `${BOARD_FILE[b.id]}.dc.html`), "utf8");
      } catch {
        continue;
      }
      html = html
        .replace(/<script[\s\S]*?<\/script>/g, "")
        .replace(/<link[^>]*fonts\.googleapis[^>]*>/g, "")
        .replace(/<\/?x-dc>|<\/?helmet>/g, "")
        .replace(/\{\{theme\}\}/g, theme)
        .replace(/<dc-import[^>]*><\/dc-import>/g, "");
      const file = path.join(OUT, "canvas", `${b.id}-${theme}.html`);
      writeFileSync(file, html);
      const page = await browser.newPage({ viewport: { width: W, height: b.height || H }, deviceScaleFactor: 2 });
      await page.goto(`file://${file}`);
      await page.waitForTimeout(150);
      await page.screenshot({ path: path.join(OUT, "canvas", `${b.id}-${theme}.png`), clip: { x: 0, y: 0, width: W, height: b.height || H } });
      await page.close();
      const a = path.join(OUT, "app", `${b.id}-${theme}.png`);
      const c = path.join(OUT, "canvas", `${b.id}-${theme}.png`);
      spawnSync("magick", [a, c, "+append", path.join(OUT, "pair", `${b.id}-${theme}.png`)]);
    }
  }
}

await browser.close();
await mock.close();
console.log(`shots: ${done.length} taken -> ${OUT}`);
if (problems.length) {
  console.log(`\n${problems.length} problem(s):\n  ${[...new Set(problems)].join("\n  ")}`);
  process.exitCode = 1;
}
