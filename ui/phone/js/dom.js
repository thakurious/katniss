// A tiny element builder. Text is always set as text (never parsed as markup), so nothing the laptop sends can
// become HTML on the page; the page's CSP also forbids inline script and style.
const SVG = "http://www.w3.org/2000/svg";

export function h(tag, props, ...kids) {
  const el = document.createElement(tag);
  apply(el, props);
  add(el, kids);
  return el;
}

export function s(tag, props, ...kids) {
  const el = document.createElementNS(SVG, tag);
  apply(el, props);
  add(el, kids);
  return el;
}

function apply(el, props) {
  if (!props) return;
  for (const [k, v] of Object.entries(props)) {
    if (v === undefined || v === null || v === false) continue;
    if (k === "class") el.setAttribute("class", v);
    else if (k === "text") el.textContent = v;
    else if (k.startsWith("on") && typeof v === "function") el.addEventListener(k.slice(2), v);
    else if (k === "value" || k === "checked" || k === "disabled" || k === "hidden") el[k] = v;
    else if (k === "ref") v(el);
    else el.setAttribute(k, v === true ? "" : String(v));
  }
}

function add(el, kids) {
  for (const k of kids.flat(Infinity)) {
    if (k === null || k === undefined || k === false) continue;
    el.append(k instanceof Node ? k : document.createTextNode(String(k)));
  }
}

export const clear = (el) => el.replaceChildren();
export const cls = (...names) => names.filter(Boolean).join(" ");
