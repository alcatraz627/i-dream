// Building DOM from record data. Every string reaches the page as text: `h`
// sets textContent, and `html` (the one place markup is parsed) escapes each
// value it interpolates, so a record string can never become markup.

const SVG = "http://www.w3.org/2000/svg";

/** Data text keeps the mocks' display rule: an em dash shows as a comma. */
export const shown = (s) => String(s ?? "").replace(/\s*—\s*/g, ", ");

/** "<1m", "4m", "3h", "2d": the age grammar every row uses (Swift's `ageText`). */
export function ageText(seconds) {
  if (seconds == null || !isFinite(seconds)) return "—";
  if (seconds < 60) return "<1m";
  if (seconds < 3600) return `${Math.floor(seconds / 60)}m`;
  if (seconds < 86400 * 2) return `${Math.floor(seconds / 3600)}h`;
  return `${Math.floor(seconds / 86400)}d`;
}

const PROPER = { ui: "UI", css: "CSS", html: "HTML", pr: "PR", rca: "RCA", rcas: "RCAs", ai: "AI", tui: "TUI", url: "URL", api: "API", id: "ID", gcc: "gcc", mcp: "MCP", json: "JSON",
  goahead: "go-ahead", ux: "UX", cli: "CLI", ipc: "IPC", claude: "Claude" };
/** A mistake's name in words: "ui-copy-cut" reads "UI copy cut". `mid` keeps it lower case, for inside a sentence. Swift's `mistakeName`. */
export function mistakeName(id, mid = false) {
  const said = String(id ?? "").split("-").filter(Boolean).map((w) => PROPER[w] ?? w).join(" ");
  return mid ? said : said.charAt(0).toUpperCase() + said.slice(1);
}

const DAYS = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/** A moment as a person writes it down: "Sun 6 Dec 04:31" (Swift's `absoluteTime`). */
export function absTime(d) {
  const p = (n) => String(n).padStart(2, "0");
  return `${DAYS[d.getDay()]} ${d.getDate()} ${MONTHS[d.getMonth()]} ${p(d.getHours())}:${p(d.getMinutes())}`;
}

function build(el, attrs, kids) {
  for (const [k, v] of Object.entries(attrs || {})) {
    if (v == null || v === false) continue;
    if (k === "class") el.setAttribute("class", Array.isArray(v) ? v.filter(Boolean).join(" ") : v);
    else if (k === "text") el.textContent = shown(v);
    else if (k === "style" && typeof v === "object") for (const [sk, sv] of Object.entries(v)) { if (sk.startsWith("--")) el.style.setProperty(sk, sv); else el.style[sk] = sv; }
    else if (k === "on") for (const [ev, fn] of Object.entries(v)) el.addEventListener(ev, fn);
    else if (k === "data") for (const [dk, dv] of Object.entries(v)) { if (dv != null) el.dataset[dk] = dv; }
    else el.setAttribute(k, v === true ? "" : String(v));
  }
  for (const kid of kids.flat(Infinity)) {
    if (kid == null || kid === false) continue;
    el.append(kid instanceof Node ? kid : document.createTextNode(shown(kid)));
  }
  return el;
}

/** An HTML element: h("div", {class: "x", title: "y"}, child, "text"). */
export const h = (tag, attrs, ...kids) => build(document.createElement(tag), attrs, kids);

/** An SVG element, same shape as `h`. */
export const s = (tag, attrs, ...kids) => build(document.createElementNS(SVG, tag), attrs, kids);

const esc = (v) => String(v).replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));

/** Fixed markup with escaped values, for icons and other static shapes. */
export function html(strings, ...vals) {
  const t = document.createElement("template");
  t.innerHTML = strings.reduce((acc, str, i) => acc + str + (i < vals.length ? esc(vals[i]) : ""), "");
  return t.content;
}

export function clear(el) { while (el.firstChild) el.firstChild.remove(); return el; }

/** Replaces el's children, skipping null and false (native append would write "null"). */
export function fill(el, ...kids) { clear(el); return build(el, null, kids); }

const ICONS = {
  flow: '<path d="M4 12a8 8 0 0 1 14-5.3M20 12a8 8 0 0 1-14 5.3"/><path d="M18 3v4h-4M6 21v-4h4"/>',
  ledger: '<rect x="4" y="3" width="16" height="18" rx="1.5"/><path d="M8 3v18M11 8h6M11 12h6M11 16h4"/>',
  patterns: '<path d="M5 20V6M9 20V4M13 20V8M17.5 20l2.5-13"/><path d="M3 20h18"/>',
  reader: '<path d="M3 5h6a3 3 0 0 1 3 3v12a2 2 0 0 0-2-2H3zM21 5h-6a3 3 0 0 0-3 3v12a2 2 0 0 1 2-2h7z"/>',
  landing: '<path d="M4 14h4l2 3h4l2-3h4M4 14l3-8h10l3 8v5H4z"/>',
  changes: '<path d="M12 7v5l3 2"/><circle cx="12" cy="12" r="8"/>',
  proposals: '<path d="M6 3h9l4 4v14H6z"/><path d="M14 3v5h5"/>',
  hints: '<path d="M9 18h6M10 21h4M12 3a6 6 0 0 0-3.5 10.9V16h7v-2.1A6 6 0 0 0 12 3z"/>',
  intentions: '<path d="M6 4h12v17l-6-4-6 4z"/>',
  insights: '<path d="M12 3l2.2 5.8L20 9l-4.6 3.8L17 19l-5-3.3L7 19l1.6-6.2L4 9l5.8-.2z"/>',
  sessions: '<rect x="3" y="5" width="18" height="12" rx="2"/><path d="M8 21h8"/>',
  evidence: '<circle cx="11" cy="11" r="6"/><path d="M20 20l-4.5-4.5"/>',
  gates: '<path d="M12 3l7 3v6c0 4.5-3 7.5-7 9-4-1.5-7-4.5-7-9V6z"/>',
  runs: '<path d="M20 12a8 8 0 1 1-3-6.2"/><path d="M20 4v4h-4"/>',
  settings: '<circle cx="12" cy="12" r="3"/><path d="M12 2v3M12 19v3M2 12h3M19 12h3M4.9 4.9l2.1 2.1M17 17l2.1 2.1M4.9 19.1L7 17M17 7l2.1-2.1"/>',
  external: '<path d="M14 4h6v6M20 4l-9 9"/><path d="M18 14v5H5V6h5"/>',
  copy: '<rect x="9" y="9" width="11" height="11" rx="2"/><path d="M5 15V6a2 2 0 0 1 2-2h8"/>',
  code: '<path d="M5 7l5 5-5 5M12 18h7"/>',
  rows: '<path d="M4 7h16M4 12h16M4 17h10"/>',
  search: '<circle cx="11" cy="11" r="6"/><path d="M20 20l-4.5-4.5"/>',
  back: '<path d="M14.5 5.5L8 12l6.500 6.500"/>',
  forward: '<path d="M9.500 5.500L16 12l-6.500 6.500"/>',
  dice: '<rect x="4" y="4" width="16" height="16" rx="3.500"/><g fill="currentColor" stroke="none"><circle cx="8.700" cy="8.700" r="1.500"/><circle cx="15.300" cy="8.700" r="1.500"/><circle cx="12" cy="12" r="1.500"/><circle cx="8.700" cy="15.300" r="1.500"/><circle cx="15.300" cy="15.300" r="1.500"/></g>',
  close: '<path d="M6 6l12 12M18 6L6 18"/>',
  size: '<path d="M4 18l5-12 5 12M6 14h6M15 18l3-7 3 7M16 16h4"/>',
  contrast: '<circle cx="12" cy="12" r="8"/><path d="M12 4a8 8 0 0 1 0 16z" fill="currentColor"/>',
  system: '<rect x="3" y="4" width="18" height="12" rx="1.5"/><path d="M8 20h8M12 16v4"/>',
  moon: '<path d="M15.5 3.5a8.5 8.5 0 1 0 5 15.2A7 7 0 0 1 15.5 3.5z"/>',
  sun: '<circle cx="12" cy="12" r="4"/><path d="M12 2v2M12 20v2M2 12h2M20 12h2M5 5l1.5 1.5M17.5 17.5L19 19M5 19l1.5-1.5M17.5 6.5L19 5"/>',
  cycle: '<path d="M20 12a8 8 0 1 1-3-6.2"/><path d="M20 4v4h-4"/>',
  book: '<path d="M3 5h6a3 3 0 0 1 3 3v12a2 2 0 0 0-2-2H3zM21 5h-6a3 3 0 0 0-3 3v12a2 2 0 0 1 2-2h7z"/>',
  promote: '<circle cx="12" cy="12" r="9"/><path d="M12 16V8M8.5 11.5L12 8l3.5 3.5"/>',
  demote: '<circle cx="12" cy="12" r="9"/><path d="M12 8v8M8.5 12.5L12 16l3.5-3.5"/>',
  help: '<circle cx="12" cy="12" r="9"/><path d="M9.5 9.5a2.5 2.5 0 1 1 3.5 2.3c-.6.3-1 .9-1 1.6V14M12 17.5v.01"/>',
  clock: '<circle cx="12" cy="12" r="8"/><path d="M12 7.5V12l3 2"/>',
  gauge: '<path d="M4.5 17a8.5 8.5 0 1 1 15 0"/><path d="M12 13l3.5-4"/><circle cx="12" cy="13" r="1"/>',
  stack: '<path d="M12 4l8 4-8 4-8-4z"/><path d="M4 12l8 4 8-4M4 16l8 4 8-4"/>',
  card: '<rect x="3" y="6" width="18" height="13" rx="2"/><path d="M3 10h18M7 15h4"/>',
  tray: '<path d="M4 13l2.5-7h11L20 13v6H4z"/><path d="M4 13h4l1.5 2.5h5L16 13h4"/>',
  link: '<path d="M10 14a4 4 0 0 0 5.7 0l3-3a4 4 0 0 0-5.7-5.7l-1 1"/><path d="M14 10a4 4 0 0 0-5.7 0l-3 3a4 4 0 0 0 5.7 5.7l1-1"/>',
  gear: '<circle cx="12" cy="12" r="3"/><path d="M12 3v2.5M12 18.5V21M3 12h2.5M18.5 12H21M5.6 5.6l1.8 1.8M16.6 16.6l1.8 1.8M5.6 18.4l1.8-1.8M16.6 7.4l1.8-1.8"/>',
  lock: '<rect x="5" y="11" width="14" height="9" rx="1.5"/><path d="M8 11V8a4 4 0 0 1 8 0v3"/>',
  doc: '<path d="M6 3h9l4 4v14H6z"/><path d="M14 3v5h5M9 13h7M9 17h5"/>',
  window: '<rect x="3" y="4" width="18" height="16" rx="2"/><path d="M3 8.5h18M6 6.3h.01M8.5 6.3h.01"/>',
};

/** A line icon by name, drawn in the current text colour. */
export function icon(name, size = 15) {
  const frag = document.createElement("template");
  frag.innerHTML = `<svg class="ic" style="--s:${+size}px" width="${+size}" height="${+size}" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${ICONS[name] || ""}</svg>`;
  return frag.content.firstChild;
}
