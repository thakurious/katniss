// Unit tests for ui/qml/Katniss/Fmt.js (a QML `.pragma library` file) under node: the design system's dates and
// durations (README → Content and voice).
//   node scripts/fmt-test.mjs
import { readFileSync } from "node:fs";
import vm from "node:vm";
import assert from "node:assert/strict";

const src = readFileSync(new URL("../ui/qml/Katniss/Fmt.js", import.meta.url), "utf8").replace(/^\.pragma library\s*$/m, "");
const M = {};
vm.runInNewContext(src + "\nthis.M = { day, dayTime, time, duration, times, count, escapeHtml };", M);
const F = M.M;
let n = 0;
const test = (name, f) => {
  f();
  n++;
};
// Local noon on a Wednesday, so ±6 days stays inside the week either way.
const at = (y, mo, d, h = 12, mi = 0) => new Date(y, mo - 1, d, h, mi).getTime() / 1000;
const now = at(2026, 11, 25, 12);

test("days", () => {
  assert.equal(F.day(at(2026, 11, 25, 8), now), "Today");
  assert.equal(F.day(at(2026, 11, 24, 23), now), "Yesterday");
  assert.equal(F.day(at(2026, 11, 26, 1), now), "Tomorrow");
  assert.equal(F.day(at(2026, 11, 20), now), "Fri");
  assert.equal(F.day(at(2026, 12, 1), now), "Tue");
  assert.equal(F.day(at(2026, 10, 13), now), "13 Oct");
  assert.equal(F.day(at(2025, 11, 27), now), "27 Nov 2025");
  assert.equal(F.day(0, now), "");
});

test("day and time, 24-hour", () => {
  assert.equal(F.dayTime(at(2026, 11, 25, 14, 5), now), "Today 14:05");
  assert.equal(F.dayTime(at(2026, 10, 13, 9, 30), now), "13 Oct 09:30");
  assert.equal(F.dayTime(at(2025, 1, 2, 9, 30), now), "2 Jan 2025");
});

test("durations", () => {
  assert.equal(F.duration(20), "under a minute");
  assert.equal(F.duration(45 * 60), "45 min");
  assert.equal(F.duration(82 * 60), "1 h 22 min");
  assert.equal(F.duration(4 * 3600), "4 h");
  assert.equal(F.duration(3 * 86400), "3 days");
});

test("counts", () => {
  assert.equal(F.times(0), "Never");
  assert.equal(F.times(1), "Once");
  assert.equal(F.times(12), "12 times");
  assert.equal(F.count(1204, "character", "characters"), "1,204 characters");
  assert.equal(F.escapeHtml('<a href="x">&'), "&lt;a href=&quot;x&quot;&gt;&amp;");
});

console.log(`fmt: ${n} tests passed`);
