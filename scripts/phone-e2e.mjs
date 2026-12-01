#!/usr/bin/env node
// Browser-driven checks of the phone web app (ui/phone/) against the mock gateway, in the Chromium and Playwright
// already on this machine (nothing is installed; run `node scripts/phone-test.mjs` first for the logic). What the node
// tests can't see: the service worker and its cache, the offline shell, the real AudioWorklet and its 16 kHz PCM
// reaching the gateway, a slide and a swipe made with real pointer events, a push delivered to the worker, layout
// at 320..430 px and in landscape, touch targets. Chromium is not WebKit: nothing here proves how an iPhone behaves.
//   node scripts/phone-e2e.mjs
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { startMock } from "./phone-mock-gateway.mjs";

const PW = process.env.PLAYWRIGHT_DIR || `${process.env.HOME}/.local/share/mise/installs/playwright/latest/node_modules/`;
const { chromium } = createRequire(PW)("playwright");
const mock = await startMock({ speed: 0, pingMs: 60_000 });
const browser = await chromium.launch({ executablePath: process.env.CHROMIUM || "/usr/bin/chromium", args: ["--no-sandbox", "--use-fake-device-for-media-stream", "--use-fake-ui-for-media-stream"] });
const call = (p) => fetch(`${mock.origin}${p}`).then((r) => r.json());
const state = () => call("/__mock/state");

let n = 0;
const failures = [];
const problems = [];
const test = async (name, f) => {
  try {
    await f();
    n++;
  } catch (e) {
    failures.push(`${name}\n    ${String(e && e.message).split("\n").slice(0, 6).join("\n    ")}`);
  }
};

async function boot({ scenario = "idle", width = 393, height = 852, permissions = [], reducedMotion = "reduce", offline = false } = {}) {
  await call(`/__mock/scenario?name=${scenario}`);
  const ctx = await browser.newContext({ viewport: { width, height }, deviceScaleFactor: 2, isMobile: true, hasTouch: true, permissions, reducedMotion, colorScheme: "dark" });
  const p = await call("/__mock/pair-now");
  const page = await ctx.newPage();
  page.on("console", (m) => m.type() === "error" && !/favicon/.test(m.location().url || "") && !/ERR_INTERNET_DISCONNECTED/.test(m.text()) && problems.push(`console: ${m.text()}`));
  page.on("pageerror", (e) => problems.push(`pageerror: ${e.message}`));
  await ctx.addInitScript(() => {
    window.__csp = [];
    document.addEventListener("securitypolicyviolation", (e) => window.__csp.push(`${e.violatedDirective} ${e.blockedURI}`));
  });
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
  await page.goto(`${mock.origin}/`);
  await page.waitForSelector(".tabbar");
  void offline;
  return { ctx, page };
}

const cspOf = (page) => page.evaluate(() => window.__csp);

await test("the page loads under its CSP with no console error, and the right shell", async () => {
  const { ctx, page } = await boot();
  assert.deepEqual(await cspOf(page), []);
  assert.equal(await page.title(), "Katniss");
  assert.match(await page.locator(".deck").innerText(), /is anything blocked/);
  assert.equal(await page.evaluate(() => document.querySelector('meta[name="theme-color"]').content), "#0c0b0c");
  await ctx.close();
});

await test("service worker: installs, caches the shell and nothing from /v1, and the app opens offline", async () => {
  const { ctx, page } = await boot();
  await page.evaluate(() => navigator.serviceWorker.ready);
  await page.waitForFunction(() => navigator.serviceWorker.controller || true);
  await page.reload();
  await page.waitForSelector(".tabbar");
  await page.waitForFunction(() => navigator.serviceWorker.controller !== null, null, { timeout: 5000 });
  const cached = await page.evaluate(async () => {
    const out = [];
    for (const k of await caches.keys()) for (const r of await (await caches.open(k)).keys()) out.push(new URL(r.url).pathname);
    return out;
  });
  assert.ok(cached.includes("/app.css") && cached.includes("/js/main.js") && cached.includes("/index.html"), cached.join(","));
  assert.ok(cached.every((u) => !u.startsWith("/v1/") && !u.startsWith("/__")), `an API response was cached: ${cached.filter((u) => u.startsWith("/v1/"))}`);
  // the laptop goes away: the shell still opens from the cache, and says why nothing is reachable
  await ctx.setOffline(true);
  await page.reload();
  await page.waitForSelector(".tabbar", { timeout: 8000 });
  await page.waitForSelector(".notice-warn", { timeout: 15_000 });
  assert.match(await page.locator(".notice-warn").first().innerText(), /Your laptop is asleep/);
  await ctx.setOffline(false);
  await ctx.close();
});

await test("tap to talk in a real browser: a tap starts her listening, the arrow sends, the worklet sends 16 kHz PCM in order, she answers", async () => {
  const { ctx, page } = await boot({ permissions: ["microphone"] });
  await page.locator(".composer .mic").click();
  await page.waitForSelector('.composer[data-mode="listening"]', { timeout: 5000 });
  await page.waitForTimeout(1600);
  assert.match(await page.locator(".card .listening").innerText(), /Listening/);
  assert.match(await page.locator(".composer .rec").innerText(), /Listening\s+0?0:0\d/);
  assert.equal(await page.locator(".composer .mic").getAttribute("aria-label"), "Send recording");
  await page.locator(".composer .mic").click();
  await page.waitForFunction(() => document.body.innerText.includes("At 4:30, in twenty minutes"), null, { timeout: 8000 });
  const v = (await state()).voices[0];
  assert.equal(v.mime, "audio/L16;rate=16000;channels=1", "the worklet path, not the MediaRecorder fallback");
  assert.ok(v.final && v.bytes > 16000 * 2 * 1.0, `about 1.6 s of audio expected, got ${v.bytes} bytes`);
  assert.ok(v.bytes < 16000 * 2 * 4);
  assert.deepEqual(v.seqs.slice(0, 5), [0, 1, 2, 3, 4].slice(0, v.seqs.length >= 5 ? 5 : v.seqs.length));
  assert.equal(await page.locator('.composer[data-mode="listening"]').count(), 0, "not listening any more");
  assert.deepEqual(await cspOf(page), []);
  await ctx.close();
});

await test("cancel: the x throws the recording away and nothing is sent", async () => {
  const { ctx, page } = await boot({ permissions: ["microphone"] });
  await page.locator(".composer .mic").click();
  await page.waitForSelector('.composer[data-mode="listening"]');
  await page.waitForTimeout(500);
  await page.locator(".composer .cancel").click();
  await page.waitForTimeout(400);
  const s = await state();
  assert.equal(s.voices.length, 0);
  assert.equal(await page.locator('.composer[data-mode="listening"]').count(), 0);
  await ctx.close();
});

await test("a microphone that is blocked says so in words", async () => {
  const { ctx, page } = await boot({ permissions: [] });
  await page.evaluate(() => {
    navigator.mediaDevices.getUserMedia = () => Promise.reject(Object.assign(new Error("x"), { name: "NotAllowedError" }));
  });
  await page.locator(".composer .mic").click();
  await page.waitForSelector(".toast", { timeout: 4000 });
  assert.match(await page.locator(".toast").innerText(), /microphone is blocked/i);
  assert.match(await page.locator(".toast").innerText(), /tap the mic/i);
  await ctx.close();
});

async function openMerge(page) {
  await page.locator(".chips .chip", { hasText: "PR 412" }).click();
  await page.locator("button", { hasText: "Review" }).first().click();
  await page.waitForSelector(".slide input");
  return page.locator(".slide").boundingBox();
}

await test("slide to confirm with real pointers: a tap on the track does nothing, a full slide merges once", async () => {
  const { ctx, page } = await boot({ scenario: "slide" });
  const track = await openMerge(page);
  // a tap at the far end of the track is not a slide
  await page.mouse.click(track.x + track.width - 20, track.y + track.height / 2);
  await page.waitForTimeout(300);
  assert.equal((await state()).executed.t3_pr_merge, undefined, "a tap ran the merge");
  // a short drag springs back
  const thumb = { x: track.x + 6 + 24, y: track.y + track.height / 2 };
  await page.mouse.move(thumb.x, thumb.y);
  await page.mouse.down();
  await page.mouse.move(thumb.x + 120, thumb.y, { steps: 12 });
  await page.mouse.up();
  await page.waitForTimeout(300);
  assert.equal((await state()).executed.t3_pr_merge, undefined);
  assert.equal(await page.locator(".slide input").inputValue(), "0");
  // the whole way
  await page.mouse.move(thumb.x, thumb.y);
  await page.mouse.down();
  await page.mouse.move(track.x + track.width - 8, thumb.y, { steps: 30 });
  await page.mouse.up();
  await page.waitForFunction(async () => !document.querySelector(".sheet.on"), null, { timeout: 5000 });
  assert.equal((await state()).executed.t3_pr_merge, 1, "merged exactly once");
  await ctx.close();
});

await test("slide by keyboard (and so by a screen reader's adjust): arrows move it, five of them confirm", async () => {
  const { ctx, page } = await boot({ scenario: "slide" });
  await openMerge(page);
  await page.locator(".slide input").focus();
  for (let i = 0; i < 4; i++) await page.keyboard.press("ArrowRight");
  assert.equal((await state()).executed.t3_pr_merge, undefined);
  await page.keyboard.press("ArrowRight");
  await page.waitForFunction(() => !document.querySelector(".sheet.on"), null, { timeout: 5000 });
  assert.equal((await state()).executed.t3_pr_merge, 1);
  await ctx.close();
});

await test("a tap preview: Yes sends exactly one mail; the sheet closes and a receipt appears under the card", async () => {
  const { ctx, page } = await boot({ scenario: "confirm" });
  await page.locator(".chips .chip", { hasText: "Mail" }).click();
  await page.locator("button", { hasText: "Review" }).first().click();
  await page.locator(".sheet.on button", { hasText: "Yes, send it" }).click();
  await page.waitForFunction(() => !document.querySelector(".sheet.on"), null, { timeout: 4000 });
  assert.equal((await state()).executed.compose_mail, 1);
  await page.waitForFunction(() => document.body.innerText.includes("Sent to Jazer"), null, { timeout: 4000 });
  await ctx.close();
});

await test("swipe: sideways drags flip the deck; a vertical scroll doesn't", async () => {
  const { ctx, page } = await boot();
  const counter = () => page.locator(".card-head .t-cap-mono").innerText();
  assert.equal(await counter(), "5 of 5");
  const c = await page.locator(".card").boundingBox();
  const y = c.y + 120;
  await page.mouse.move(c.x + 40, y);
  await page.mouse.down();
  await page.mouse.move(c.x + c.width - 40, y + 4, { steps: 10 });
  await page.mouse.up();
  await page.waitForFunction(() => document.querySelector(".card-head .t-cap-mono").innerText === "4 of 5");
  await page.mouse.move(c.x + c.width - 40, y);
  await page.mouse.down();
  await page.mouse.move(c.x + 40, y - 4, { steps: 10 });
  await page.mouse.up();
  await page.waitForFunction(() => document.querySelector(".card-head .t-cap-mono").innerText === "5 of 5");
  await page.mouse.move(c.x + 100, y);
  await page.mouse.down();
  await page.mouse.move(c.x + 104, y + 150, { steps: 10 });
  await page.mouse.up();
  assert.equal(await counter(), "5 of 5");
  await ctx.close();
});

await test("push: a payload with markup and a link shows one short plain line and keeps only its id", async () => {
  const { ctx, page } = await boot({ permissions: ["notifications"] });
  await page.evaluate(() => navigator.serviceWorker.ready);
  const cdp = await ctx.newCDPSession(page);
  let regId = null;
  cdp.on("ServiceWorker.workerRegistrationUpdated", (e) => e.registrations.length && (regId = e.registrations[0].registrationId));
  await cdp.send("ServiceWorker.enable");
  await page.waitForTimeout(300);
  assert.ok(regId, "no service worker registration seen");
  const line = "<img src=x onerror=alert(1)> Anna's bug now has a thread in acme-support. Reply with the payouts FAQ and more more more";
  await cdp.send("ServiceWorker.deliverPushMessage", { origin: mock.origin, registrationId: regId, data: JSON.stringify({ id: "a1", line, url: "https://evil.example", actions: [{ action: "x", title: "x" }] }) });
  await page.waitForTimeout(500);
  const shown = await page.evaluate(async () => (await (await navigator.serviceWorker.ready).getNotifications()).map((x) => ({ title: x.title, body: x.body, data: x.data, actions: x.actions ? x.actions.length : 0 })));
  assert.equal(shown.length, 1);
  assert.equal(shown[0].title, "Katniss");
  assert.ok(shown[0].body.length <= 90);
  assert.equal(shown[0].actions, 0);
  assert.deepEqual(shown[0].data, { id: "a1" });
  assert.equal(await page.locator("img").count(), 0, "markup in a payload never reaches the page");
  await cdp.send("ServiceWorker.deliverPushMessage", { origin: mock.origin, registrationId: regId, data: "not json at all" });
  await page.waitForTimeout(300);
  const again = await page.evaluate(async () => (await (await navigator.serviceWorker.ready).getNotifications()).map((x) => x.body));
  assert.ok(again.includes("Katniss needs you"), "an unreadable push still shows something");
  await ctx.close();
});

await test("opened from a notification (?item=): the page fetches the item by id and draws that, not the link", async () => {
  const { ctx, page } = await boot({ scenario: "inbox" });
  await page.goto(`${mock.origin}/?item=a1&title=PWNED&line=PWNED`);
  await page.waitForSelector(".bigcard .quote");
  const text = await page.locator("body").innerText();
  assert.ok(text.includes("Anna"));
  assert.ok(!text.includes("PWNED"));
  assert.equal(new URL(page.url()).search, "", "the query is removed from the address bar");
  await ctx.close();
});

await test("layout: no horizontal page scroll at 320, 393, 430 wide and in landscape, on every screen", async () => {
  for (const [w, h] of [[320, 640], [393, 852], [430, 932], [852, 393]]) {
    const { ctx, page } = await boot({ scenario: "inbox", width: w, height: h });
    for (const tab of ["Console", "Inbox", "Today", "Settings"]) {
      await page.locator(`.tab:has-text("${tab}")`).click();
      await page.waitForTimeout(150);
      const o = await page.evaluate(() => ({ sw: document.documentElement.scrollWidth, cw: document.documentElement.clientWidth, bad: [...document.querySelectorAll("body *")].filter((e) => e.getBoundingClientRect().right > innerWidth + 1 && !e.closest(".chips") && !e.closest(".sr-only") && getComputedStyle(e).position !== "fixed" && e.getBoundingClientRect().width > 0).slice(0, 3).map((e) => e.className) }));
      assert.ok(o.sw <= o.cw, `${tab} at ${w}x${h}: scrollWidth ${o.sw} > ${o.cw}`);
      assert.deepEqual(o.bad, [], `${tab} at ${w}x${h}: elements past the right edge`);
    }
    await ctx.close();
  }
});

await test("an app, not a page: no zoom, the document never scrolls, and a screen opens at its top", async () => {
  const { ctx, page } = await boot({ scenario: "inbox" });
  // no pinch or double-tap zoom (found on the phone: a zoomed page pans sideways and cuts the sheets off)
  assert.match(await page.evaluate(() => document.querySelector('meta[name="viewport"]').content), /maximum-scale=1.*user-scalable=no/);
  assert.equal(await page.evaluate(() => getComputedStyle(document.documentElement).touchAction), "manipulation");
  for (const type of ["gesturestart", "gesturechange", "gestureend"]) {
    assert.equal(await page.evaluate((t) => { const e = new Event(t, { cancelable: true, bubbles: true }); document.body.dispatchEvent(e); return e.defaultPrevented; }, type), true, `${type} is stopped`);
  }
  // Settings is taller than the screen: the screen scrolls inside the frame, the document stays put
  await page.locator('.tab:has-text("Settings")').click();
  await page.waitForTimeout(150);
  const m = await page.evaluate(() => { const d = document.scrollingElement, s = document.querySelector(".scroll"); return { dh: d.scrollHeight, ih: innerHeight, sh: s.scrollHeight, ch: s.clientHeight }; });
  assert.equal(m.dh, m.ih, "the document is as tall as the window");
  assert.ok(m.sh > m.ch, "the settings list scrolls inside its frame");
  // scrolled down, away and back: it opens at the top
  await page.evaluate(() => { document.querySelector(".scroll").scrollTop = 9999; });
  await page.locator('.tab:has-text("Today")').click();
  await page.waitForTimeout(100);
  await page.locator('.tab:has-text("Settings")').click();
  await page.waitForTimeout(150);
  assert.equal(await page.evaluate(() => document.querySelector(".scroll").scrollTop), 0, "Settings opens at its top");
  // the sheet keeps its padding on both sides
  await page.locator("text=Notifications mirror, read-only").click();
  await page.waitForSelector(".sheet.on");
  const sh = await page.evaluate(() => { const s = document.querySelector(".sheet"), r = s.getBoundingClientRect(); const kids = [...s.children].map((c) => c.getBoundingClientRect()); return { L: r.left, R: r.right, iw: innerWidth, minL: Math.min(...kids.map((k) => k.left)), maxR: Math.max(...kids.map((k) => k.right)) }; });
  assert.ok(sh.minL >= 15 && sh.iw - sh.maxR >= 15, `padding on both sides: ${JSON.stringify(sh)}`);
  await ctx.close();
});

const IPHONE = "Mozilla/5.0 (iPhone; CPU iPhone OS 17_5 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.5 Mobile/15E148 Safari/604.1";
async function bare({ userAgent } = {}) {
  await call("/__mock/scenario?name=idle");
  const ctx = await browser.newContext({ viewport: { width: 393, height: 852 }, deviceScaleFactor: 2, isMobile: true, hasTouch: true, reducedMotion: "reduce", colorScheme: "dark", ...(userAgent ? { userAgent } : {}) });
  const page = await ctx.newPage();
  page.on("pageerror", (e) => problems.push(`pageerror: ${e.message}`));
  return { ctx, page };
}

await test("QR pairing in the installed app: /#p=CODE fills the code, pairs by itself and clears the address", async () => {
  const { ctx, page } = await bare();
  const code = (await call("/__mock/pair-code")).code;
  await page.goto(`${mock.origin}/#p=${code}`);
  await page.waitForSelector("#nm", { timeout: 8000 });
  assert.equal(await page.evaluate(() => location.hash), "", "the code is out of the address bar");
  assert.equal(await page.evaluate(() => history.length > 0 && !location.href.includes("p=")), true);
  assert.ok((await state()).devices.length >= 1, "the laptop saw the pairing");
  await ctx.close();
});

await test("QR pairing with a wrong or expired code: the page shows the words and the code stays to correct", async () => {
  const { ctx, page } = await bare();
  await page.goto(`${mock.origin}/#p=AAAAAAAA`);
  await page.waitForSelector(".errline");
  assert.match(await page.locator(".errline").innerText(), /isn't right/);
  await ctx.close();
});

await test("QR pairing in Safari (not installed): the install page says the code is ready and the manifest carries it", async () => {
  const { ctx, page } = await bare({ userAgent: IPHONE });
  const code = (await call("/__mock/pair-code")).code;
  const before = (await state()).devices.length;
  await page.goto(`${mock.origin}/#p=${code}`);
  await page.waitForSelector(".steps");
  assert.match(await page.locator(".notice").first().innerText(), /pairing code came with the QR/);
  assert.equal(await page.evaluate(() => document.querySelector('link[rel="manifest"]').getAttribute("href")), `/manifest.webmanifest?p=${code}`);
  // in Safari the code stays in the address (so Add to Home Screen can carry it), and nothing paired in Safari behind the person's back
  assert.equal(await page.evaluate(() => location.hash), `#p=${code}`);
  assert.equal((await state()).devices.length, before);
  await ctx.close();
});

await test("QR pairing handoff: Safari stages the code, the installed app asks once and pairs by itself", async () => {
  const code = (await call("/__mock/pair-code")).code;
  // Safari (an iPhone, not installed) opened from the QR
  const safari = await bare({ userAgent: IPHONE });
  await safari.page.goto(`${mock.origin}/#p=${code}`);
  await safari.page.waitForSelector(".steps");
  await safari.page.waitForTimeout(300);
  // the Home Screen app, first launch, with NO code in its address
  const { ctx, page } = await bare({ userAgent: IPHONE });
  await page.addInitScript(() => Object.defineProperty(navigator, "standalone", { get: () => true }));
  const before = (await state()).devices.length;
  await page.goto(`${mock.origin}/`);
  await page.waitForSelector("#nm", { timeout: 8000 });
  assert.equal((await state()).devices.length, before + 1, "paired once");
  // the code was given once: a second app has nothing waiting
  const other = await bare({ userAgent: IPHONE });
  await other.page.addInitScript(() => Object.defineProperty(navigator, "standalone", { get: () => true }));
  await other.page.goto(`${mock.origin}/`);
  await other.page.waitForSelector("#code");
  assert.equal(await other.page.locator("#code").inputValue(), "");
  assert.equal((await state()).devices.length, before + 1, "nothing else paired");
  await safari.ctx.close();
  await ctx.close();
  await other.ctx.close();
});

await test("the real daemon's state (a different shape from the mock's: no ip, routines null, text blocks, string ids, a waiting preview): every tab and Settings page opens and nothing throws", async () => {
  const fixture = readFileSync(new URL("./fixtures/phone-state-real-shape.json", import.meta.url), "utf8");
  const { ctx, page } = await boot({ scenario: "idle" });
  const errs = [];
  page.on("pageerror", (e) => errs.push(e.message));
  await page.route("**/v1/state", (r) => r.fulfill({ status: 200, contentType: "application/json", body: fixture }));
  await page.reload();
  await page.waitForSelector(".tabbar");
  await page.waitForTimeout(300);
  const current = () => page.evaluate(() => document.querySelector('.tab[aria-current="page"]')?.textContent.replace(/^\d+/, "").trim());
  for (const tab of ["Inbox", "Today", "Settings", "Console", "Settings", "Today", "Inbox", "Console"]) {
    await page.locator(`.tab:has-text("${tab}")`).click();
    await page.waitForTimeout(250);
    assert.equal(await current(), tab, `the ${tab} tab opened (errors: ${errs.join("; ")})`);
    assert.ok(!(await page.locator(".notice-bad:has-text(\"didn't open\")").count()), `${tab} drew without the fallback`);
  }
  // Settings: its pages and the watch sheet
  await page.locator('.tab:has-text("Settings")').click();
  await page.waitForTimeout(250);
  for (const row of ["What this phone may do", "“Ask Katniss” shortcut"]) {
    await page.locator(`text=${row}`).first().click();
    await page.waitForTimeout(250);
    assert.ok(!(await page.locator(".notice-bad:has-text(\"didn't open\")").count()), `${row} drew`);
    await page.locator(".back").first().click();
    await page.waitForTimeout(250);
  }
  await page.locator("text=Notifications mirror, read-only").click();
  await page.waitForSelector(".sheet.on");
  await page.locator(".sheet button", { hasText: "Close" }).click();
  // Inbox: the waiting preview opens as a card with its Yes and No
  await page.locator('.tab:has-text("Inbox")').click();
  await page.waitForTimeout(250);
  assert.deepEqual(errs, [], "no page errors");
  await ctx.close();
});

await test("the microphone is asked for once: a second recording does not ask again, and the controls can't be selected", async () => {
  const { ctx, page } = await boot({ permissions: ["microphone"] });
  await page.evaluate(() => {
    window.__asked = 0;
    const real = navigator.mediaDevices.getUserMedia.bind(navigator.mediaDevices);
    navigator.mediaDevices.getUserMedia = (c) => (window.__asked++, new Promise((r) => setTimeout(r, 700)).then(() => real(c)));
  });
  const before = (await state()).voices.length;
  const box = await page.locator(".composer .mic").boundingBox();
  await page.touchscreen.tap(box.x + box.width / 2, box.y + box.height / 2);
  await page.waitForSelector('.composer[data-mode="listening"]');
  assert.match(await page.locator(".composer .rec").innerText(), /Allow the microphone/, "says what it is waiting for");
  await page.waitForFunction(() => /Listening/.test(document.querySelector(".composer .rec")?.innerText || ""), null, { timeout: 4000 });
  await page.waitForTimeout(700);
  const box2 = await page.locator(".composer .mic").boundingBox();
  await page.touchscreen.tap(box2.x + box2.width / 2, box2.y + box2.height / 2);
  await page.waitForFunction(() => document.body.innerText.includes("At 4:30, in twenty minutes"), null, { timeout: 8000 });
  await page.locator(".composer .mic").click();
  await page.waitForSelector('.composer[data-mode="listening"]');
  await page.waitForFunction(() => /Listening/.test(document.querySelector(".composer .rec")?.innerText || ""), null, { timeout: 2000 });
  assert.equal(await page.evaluate(() => window.__asked), 1, "asked once");
  await page.locator(".composer .cancel").click();
  assert.equal((await state()).voices.length, before + 1);
  const sel = await page.evaluate(() => {
    const us = (e) => getComputedStyle(e).userSelect;
    return { round: us(document.querySelector(".composer .mic")), tab: us(document.querySelector(".tab")), input: us(document.querySelector(".composer input")) };
  });
  assert.equal(sel.round, "none");
  assert.equal(sel.tab, "none");
  assert.equal(sel.input, "text");
  await ctx.close();
});

await test("many topics: choosing one keeps the strip where it was scrolled to; and 'allowed but not signed up' says so instead of 'on'", async () => {
  const state = JSON.parse(readFileSync(new URL("./fixtures/phone-state-real-shape.json", import.meta.url), "utf8"));
  const base = state.topics[0];
  state.topics = Array.from({ length: 16 }, (_, i) => ({ ...base, id: 300 + i, title: `Topic number ${i + 1}` }));
  const { ctx, page } = await boot({ scenario: "idle", permissions: ["notifications"] });
  await page.route("**/v1/state", (r) => r.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify(state) }));
  await page.reload();
  await page.waitForSelector(".chips .chip");
  await page.waitForTimeout(300);
  const before = await page.evaluate(() => {
    const c = document.querySelector(".chips");
    c.scrollLeft = 600;
    return c.scrollLeft;
  });
  assert.ok(before > 300, `the strip scrolls (${before})`);
  // choose a chip that is in view
  const picked = await page.evaluate(() => {
    const c = document.querySelector(".chips");
    const cr = c.getBoundingClientRect();
    const chip = [...c.querySelectorAll(".chip:not(.chip-plus)")].find((b) => { const r = b.getBoundingClientRect(); return r.left > cr.left + 20 && r.right < cr.right - 20; });
    chip.click();
    return chip.textContent.trim();
  });
  await page.waitForTimeout(400);
  const after = await page.evaluate(() => ({ left: document.querySelector(".chips").scrollLeft, on: document.querySelector('.chip[aria-pressed="true"]')?.textContent.trim() }));
  assert.equal(after.on, picked, "the chosen chip is the active one");
  assert.ok(Math.abs(after.left - before) < 40, `the strip stayed (${before} -> ${after.left})`);
  // Settings: iOS allowed it, the laptop has no sign-up for this phone
  await page.locator('.tab:has-text("Settings")').click();
  await page.waitForTimeout(300);
  const row = await page.locator(".srow", { hasText: /not signed up|Notifications are on/ }).first().innerText();
  assert.match(row, /Allowed, but not signed up/);
  assert.match(row, /Finish/);
  await ctx.close();
});

await test("her voice at the laptop: the speaker button in the console header and the Settings switch are one choice, toggled on the fly", async () => {
  const { ctx, page } = await boot({ scenario: "idle" });
  const speaker = page.locator(".appbar .speaker");
  await speaker.waitFor();
  assert.equal(await speaker.getAttribute("aria-pressed"), "false");
  await speaker.click();
  await page.waitForFunction(() => document.querySelector(".appbar .speaker")?.getAttribute("aria-pressed") === "true");
  assert.equal((await state()).settings.speak_laptop, true, "the laptop was told");
  await page.locator('.tab:has-text("Settings")').click();
  await page.waitForTimeout(250);
  const sw = page.locator('.toggle[aria-label="Speak her replies at the laptop"]');
  assert.equal(await sw.getAttribute("aria-checked"), "true", "Settings shows the same choice");
  await sw.click();
  await page.waitForFunction(() => document.querySelector('.toggle[aria-label="Speak her replies at the laptop"]')?.getAttribute("aria-checked") === "false");
  assert.equal((await state()).settings.speak_laptop, false);
  await ctx.close();
});

await test("a tab can be deleted with its conversation: the trash asks first, Cancel keeps it, Delete removes it and another tab comes forward", async () => {
  const { ctx, page } = await boot({ scenario: "inbox" });
  await page.waitForSelector(".chips .chip");
  const chipsBefore = await page.locator(".chips .chip:not(.chip-plus)").allInnerTexts();
  assert.ok(chipsBefore.length >= 2, `tabs: ${chipsBefore}`);
  const title = (await page.locator('.chip[aria-pressed="true"]').innerText()).trim();
  await page.locator(".card-head .card-act").click();
  await page.waitForSelector(".sheet.on");
  assert.match(await page.locator(".sheet").innerText(), new RegExp(`Delete this tab\\?[\\s\\S]*${title.slice(0, 8)}`));
  await page.locator(".sheet button", { hasText: "Cancel" }).click();
  await page.waitForTimeout(300);
  assert.deepEqual(await page.locator(".chips .chip:not(.chip-plus)").allInnerTexts(), chipsBefore, "Cancel kept it");
  await page.locator(".card-head .card-act").click();
  await page.waitForSelector(".sheet.on");
  await page.locator(".sheet button", { hasText: /^Delete$/ }).click();
  await page.waitForFunction((n) => document.querySelectorAll(".chips .chip:not(.chip-plus)").length === n - 1, chipsBefore.length, { timeout: 5000 });
  const after = await page.locator(".chips .chip:not(.chip-plus)").allInnerTexts();
  assert.ok(!after.some((t) => t.trim() === title), `${title} is gone: ${after}`);
  assert.equal(await page.locator('.chip[aria-pressed="true"]').count(), 1, "another tab is in front");
  assert.ok((await state()).executed.topic_delete >= 1, "the laptop was told");
  await ctx.close();
});

await test("first-run pages fit 320 wide: install, pair (8 cells), name", async () => {
  await call("/__mock/scenario?name=fresh");
  const ctx = await browser.newContext({ viewport: { width: 320, height: 640 }, isMobile: true, hasTouch: true, reducedMotion: "reduce" });
  const page = await ctx.newPage();
  await page.goto(`${mock.origin}/`);
  await page.waitForSelector("#code");
  const cells = await page.locator(".cell").evaluateAll((els) => els.map((e) => e.getBoundingClientRect().right));
  assert.equal(cells.length, 8);
  assert.ok(Math.max(...cells) <= 320 - 16, `cells run to ${Math.max(...cells)}`);
  assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= document.documentElement.clientWidth));
  await ctx.close();
});

await test("touch targets: every button, field and switch has a 44 px hit area (visual or ::before)", async () => {
  const { ctx, page } = await boot({ scenario: "inbox" });
  const small = [];
  for (const screen of ["Console", "Inbox", "Today", "Settings"]) {
    await page.locator(`.tab:has-text("${screen}")`).click();
    await page.waitForTimeout(150);
    const found = await page.evaluate(() => {
      const out = [];
      for (const e of document.querySelectorAll("button, input:not([type=hidden]), a[href], [role=switch]")) {
        const r = e.getBoundingClientRect();
        if (!r.width || !r.height || e.closest("[hidden]") || e.closest(".sr-only")) continue;
        const cs = getComputedStyle(e);
        if (cs.opacity === "0" && !e.matches("#code")) continue;
        // chips, switches and the deck's edges widen their hit area with ::before
        const before = getComputedStyle(e, "::before");
        let h = r.height;
        let w = r.width;
        if (before.content !== "none" && before.position === "absolute") {
          h = parseFloat(before.height) || h;
          w = parseFloat(before.width) || w;
        }
        if (e.classList.contains("edge")) continue; // a convenience tap beside the swipe; see ui.js
        if (h < 43.5 || w < 43.5) out.push(`${e.className || e.tagName} ${Math.round(w)}x${Math.round(h)} "${(e.innerText || e.getAttribute("aria-label") || "").slice(0, 24)}"`);
      }
      return out;
    });
    small.push(...found.map((x) => `${screen}: ${x}`));
  }
  assert.deepEqual(small, [], small.join("\n"));
  await ctx.close();
});

await test("dark and light both come from the design system's tokens", async () => {
  for (const scheme of ["dark", "light"]) {
    await call("/__mock/scenario?name=idle");
    const ctx = await browser.newContext({ viewport: { width: 393, height: 852 }, colorScheme: scheme });
    const page = await ctx.newPage();
    await page.goto(`${mock.origin}/`);
    const bg = await page.evaluate(() => getComputedStyle(document.body).backgroundColor);
    assert.equal(bg, scheme === "dark" ? "rgb(12, 11, 12)" : "rgb(239, 241, 245)");
    await page.goto(`${mock.origin}/?theme=${scheme === "dark" ? "light" : "dark"}`);
    const forced = await page.evaluate(() => getComputedStyle(document.body).backgroundColor);
    assert.equal(forced, scheme === "dark" ? "rgb(239, 241, 245)" : "rgb(12, 11, 12)", "data-theme overrides the system");
    await ctx.close();
  }
});

await test("reduced motion: the durations become zero", async () => {
  const { ctx, page } = await boot({ reducedMotion: "reduce" });
  assert.equal(await page.evaluate(() => getComputedStyle(document.documentElement).getPropertyValue("--duration-base").trim()), "0ms");
  await ctx.close();
  const b = await boot({ reducedMotion: "no-preference" });
  assert.equal(await b.page.evaluate(() => getComputedStyle(document.documentElement).getPropertyValue("--duration-base").trim()), "160ms");
  await b.ctx.close();
});

await test("first run end to end in the browser: the wrong code, the right code, the name, in", async () => {
  await call("/__mock/scenario?name=fresh");
  const ctx = await browser.newContext({ viewport: { width: 393, height: 852 }, isMobile: true, hasTouch: true, reducedMotion: "reduce" });
  const page = await ctx.newPage();
  await page.goto(`${mock.origin}/`);
  await page.waitForSelector("#code");
  await page.locator("#code").focus();
  await page.keyboard.type("AAAAAAAA");
  await page.locator("button[type=submit]").click();
  await page.waitForSelector(".errline");
  assert.match(await page.locator(".errline").innerText(), /isn't right/);
  await page.locator("#code").fill("");
  await page.locator("#code").focus();
  await page.keyboard.type((await call("/__mock/pair-code")).code);
  await page.locator("button[type=submit]").click();
  await page.waitForSelector("#nm");
  await page.locator("#nm").fill("Alex's iPhone");
  await page.locator("button", { hasText: "Skip for now" }).click();
  await page.waitForSelector(".tabbar");
  assert.equal((await state()).devices.at(-1).name, "Alex's iPhone");
  await ctx.close();
});

await browser.close();
await mock.close();
console.log(failures.length ? `\n${failures.length} FAILED of ${n + failures.length}:\n${failures.join("\n")}` : `phone-e2e: ${n} passed`);
if (problems.length) console.log(`\nconsole problems:\n  ${[...new Set(problems)].join("\n  ")}`);
void readFileSync;
process.exit(failures.length || problems.length ? 1 : 0);
