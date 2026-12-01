// Line icons on Lucide's 24-unit geometry (design system → Iconography), drawn at the size a class gives them.
import { s } from "./dom.js";

const P = (d) => ["path", { d }];
const C = (cx, cy, r) => ["circle", { cx, cy, r }];
const L = (x1, y1, x2, y2) => ["line", { x1, y1, x2, y2 }];
const R = (x, y, width, height, rx) => ["rect", { x, y, width, height, rx }];

const PATHS = {
  chat: [P("M21 15a2 2 0 0 1-2 2H7l-4 4V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2z")],
  inbox: [["polyline", { points: "22 12 16 12 14 15 10 15 8 12 2 12" }], P("M5.45 5.11 2 12v6a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2v-6l-3.45-6.89A2 2 0 0 0 16.76 4H7.24a2 2 0 0 0-1.79 1.11z")],
  sun: [C(12, 12, 4), P("M12 2v2M12 20v2M4.93 4.93l1.41 1.41M17.66 17.66l1.41 1.41M2 12h2M20 12h2M6.34 17.66l-1.41 1.41M19.07 4.93l-1.41 1.41")],
  sliders: [L(21, 4, 14, 4), L(10, 4, 3, 4), L(21, 12, 12, 12), L(8, 12, 3, 12), L(21, 20, 16, 20), L(12, 20, 3, 20), L(14, 2, 14, 6), L(8, 10, 8, 14), L(16, 18, 16, 22)],
  mic: [P("M12 2a3 3 0 0 0-3 3v7a3 3 0 0 0 6 0V5a3 3 0 0 0-3-3Z"), P("M19 10v2a7 7 0 0 1-14 0v-2"), L(12, 19, 12, 22)],
  plus: [P("M12 5v14"), P("M5 12h14")],
  trash: [P("M3 6h18"), P("M19 6v14a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6"), P("M8 6V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2"), L(10, 11, 10, 17), L(14, 11, 14, 17)],
  check: [P("M5 12l5 5 9-10")],
  "check-circle": [P("M20 6 9 17l-5-5"), C(12, 12, 10)],
  clock: [C(12, 12, 10), ["polyline", { points: "12 6 12 12 16 14" }]],
  circle: [C(12, 12, 9)],
  share: [P("M4 12v8a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-8"), ["polyline", { points: "16 6 12 2 8 6" }], L(12, 2, 12, 15)],
  "square-plus": [R(3, 3, 18, 18, 2), P("M8 12h8"), P("M12 8v8")],
  phone: [R(5, 2, 14, 20, 2), P("M12 18h.01")],
  bell: [P("M6 8a6 6 0 0 1 12 0c0 7 3 9 3 9H3s3-2 3-9"), P("M10.3 21a1.94 1.94 0 0 0 3.4 0")],
  lock: [R(3, 11, 18, 11, 2), P("M7 11V7a5 5 0 0 1 10 0v4")],
  moon: [P("M12 3a6 6 0 0 0 9 9 9 9 0 1 1-9-9Z")],
  ban: [C(12, 12, 9), P("m5.6 5.6 12.8 12.8")],
  back: [P("m15 18-6-6 6-6")],
  next: [P("m9 18 6-6-6-6")],
  "chevrons-right": [P("m9 18 6-6-6-6"), ["path", { d: "m15 18 6-6-6-6", opacity: "0.5" }]],
  send: [P("m22 2-7 20-4-9-9-4Z"), P("M22 2 11 13")],
  "arrow-up": [P("m5 12 7-7 7 7"), P("M12 19V5")],
  terminal: [["polyline", { points: "4 17 10 11 4 5" }], L(12, 19, 20, 19)],
  monitor: [R(2, 3, 20, 14, 2), L(8, 21, 16, 21), L(12, 17, 12, 21)],
  shield: [P("M20 13c0 5-3.5 7.5-7.66 8.95a1 1 0 0 1-.67-.01C7.5 20.5 4 18 4 13V6a1 1 0 0 1 1-1c2 0 4.5-1.2 6.24-2.72a1.17 1.17 0 0 1 1.52 0C14.51 3.81 17 5 19 5a1 1 0 0 1 1 1z")],
  clipboard: [R(8, 2, 8, 4, 1), P("M16 4h2a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2h2")],
  merge: [C(18, 18, 3), C(6, 6, 3), P("M6 21V9a9 9 0 0 0 9 9")],
  archive: [P("M20 16V7a2 2 0 0 0-2-2H6a2 2 0 0 0-2 2v9m16 0H4m16 0 1.28 2.55a1 1 0 0 1-.9 1.45H3.62a1 1 0 0 1-.9-1.45L4 16")],
  calendar: [R(3, 4, 18, 18, 2), L(16, 2, 16, 6), L(8, 2, 8, 6), L(3, 10, 21, 10)],
  volume: [P("M11 5 6 9H2v6h4l5 4V5Z"), P("M15.5 8.5a5 5 0 0 1 0 7"), P("M19 5a9 9 0 0 1 0 14")],
  copy: [R(8, 8, 14, 14, 2), P("M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2")],
  watch: [C(12, 12, 6), ["polyline", { points: "12 10 12 12 13 13" }], P("m16.13 7.66-.81-4.05a2 2 0 0 0-2-1.61h-2.68a2 2 0 0 0-2 1.61l-.78 4.05"), P("m7.88 16.36.8 4a2 2 0 0 0 2 1.64h2.72a2 2 0 0 0 2-1.64l.8-4")],
  x: [P("M18 6 6 18"), P("m6 6 12 12")],
  "help-circle": [C(12, 12, 10), P("M9.09 9a3 3 0 0 1 5.83 1c0 2-3 3-3 3"), P("M12 17h.01")],
  user: [P("M19 21v-2a4 4 0 0 0-4-4H9a4 4 0 0 0-4 4v2"), C(12, 7, 4)],
  "square-terminal": [R(3, 3, 18, 18, 2), ["polyline", { points: "7 9 10 12 7 15" }], L(13, 15, 17, 15)],
};

export function icon(name, className = "") {
  const parts = PATHS[name] || PATHS["help-circle"];
  const svg = s("svg", { class: `icon ${className}`.trim(), viewBox: "0 0 24 24", "aria-hidden": "true", focusable: "false" });
  for (const [tag, attrs] of parts) svg.append(s(tag, attrs));
  return svg;
}

// Her mark (PLAN A30, from the bar widget): three 88-degree arcs with 32-degree gaps and a dot.
const polar = (cx, cy, r, deg) => [cx + r * Math.cos((deg * Math.PI) / 180), cy + r * Math.sin((deg * Math.PI) / 180)];
function arcPath(cx, cy, r, start, sweep) {
  const [x0, y0] = polar(cx, cy, r, start);
  const [x1, y1] = polar(cx, cy, r, start + sweep);
  return `M${x0.toFixed(2)} ${y0.toFixed(2)}A${r} ${r} 0 0 1 ${x1.toFixed(2)} ${y1.toFixed(2)}`;
}

export function mark({ still = false, turning = false, large = false } = {}) {
  const svg = s("svg", { class: ["mark", still && "still", turning && "turning", large && "mark-lg"].filter(Boolean).join(" "), viewBox: "0 0 28 28", "aria-hidden": "true", focusable: "false" });
  const arcs = s("g", { class: "mark-arcs", fill: "none", stroke: "currentColor", "stroke-width": "2.4", "stroke-linecap": "round" });
  for (const start of [-82, 38, 158]) arcs.append(s("path", { d: arcPath(14, 14, 10, start, 88) }));
  svg.append(arcs, s("circle", { cx: 14, cy: 14, r: 3.5, fill: "currentColor" }));
  return svg;
}
