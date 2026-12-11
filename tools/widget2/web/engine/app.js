// The page's start: find the bridge, load the look, fetch every section the
// manifest names, put the owner back where they were, apply any dive that
// opened the window, then tell Swift the page is ready. Swift calls back
// through window.app: changed (sections moved), command (a menu item),
// dive, and snapshot (the window is closing).

import * as bridge from "./bridge.js";
import * as store from "./store.js";
import * as nav from "./nav.js";
import * as snapshot from "./snapshot.js";
import * as statusline from "./statusline.js";
import * as sidebar from "./sidebar.js";
import { HINTS } from "./keys.js";
import { stats, animate, reducedMotion } from "./scheduler.js";
import { watchCount, observeResize } from "./observe.js";
import * as flowPane from "./flow.js";

const t0 = performance.now();
const H = new URLSearchParams(location.hash.slice(1));
const root = document.documentElement;
const SCALE = { S: 1, M: 1.12, L: 1.26 };
let theme = null;
let flow = null;

window.app = {
  ready: false,
  stats,
  store,
  changed,
  command,
  dive: (d) => nav.dive(d),
  snapshot: () => snapshot.capture(),
  watches: watchCount,
  actions: bridge.actions,
  setDry: bridge.setDry,
};

function link(id, href) {
  let l = document.getElementById(id);
  if (!l) { l = document.createElement("link"); l.id = id; l.rel = "stylesheet"; document.head.append(l); }
  if (l.getAttribute("href") !== href) l.setAttribute("href", href);
  return l;
}

function applyPrefs(p) {
  const scheme = H.get("t") || p?.scheme || "dark";
  root.dataset.scheme = scheme;
  const pal = theme.palettes.find((x) => x.scheme === scheme) ?? theme.palettes[0];
  root.dataset.palette = pal.id;
  link("palette", `themes/${theme.id}/${pal.css}`);
  root.style.setProperty("--k", SCALE[H.get("size") || p?.scale] ?? 1);
}

/** Swift says which sections moved; fetch each newer one. */
async function changed(v) {
  for (const [name, seq] of Object.entries(v || {})) {
    bridge.load(name, seq).catch((e) => { if (e.status === 404) remanifest(); });
  }
}

async function remanifest() {
  const man = await bridge.post("manifest");
  await Promise.allSettled(Object.entries(man?.versions || {}).map(([n, s]) => bridge.load(n, s)));
}

/** A native menu item, by name. */
function command(name) {
  if (name.startsWith("pane:")) { nav.go(name.slice(5)); return; }
  if (name === "back") { nav.goBack(); return; }
  if (["search", "toggleSearch", "next", "previous"].includes(name)) { bridge.post("nav.search"); return; }
  // Zoom belongs to the pattern map, which the page does not draw yet.
}

async function boot() {
  const mode = await bridge.init();
  if (mode === "fixture" && H.get("still")) root.classList.add("still");
  // A page that loads hidden (behind a native pane, or offscreen) shows its final frame:
  // its entrance would otherwise wait, invisible, for a first frame that never comes.
  if (document.hidden) root.classList.add("still");
  theme = (await import("../themes/librarium/theme.js")).default;
  link("skin", `themes/${theme.id}/${theme.skin}`);
  applyPrefs(null);

  const side = sidebar.mount(document.getElementById("side"));
  statusline.mount(document.getElementById("status"));
  // What a look may use: read the motion setting, animate and watch sizes only
  // through the engine, and ask for a destination or a hover line.
  const api = {
    follow: nav.follow, hover: statusline.setHelp, changed: snapshot.changed,
    observeResize: (el, fn) => observeResize("flow", el, fn),
    animate: (fn, ms) => animate("flow", fn, ms),
    reducedMotion,
  };
  flow = flowPane.create(document.getElementById("panes"), theme, api);
  flow.hide();
  nav.register("flow", flow);
  window.app.flow = flow.api;
  nav.onNavigate((id) => { side.update({ pane: id }); statusline.setHint(HINTS[id] ?? HINTS.work); snapshot.changed(); });

  store.on("prefs", (p) => { applyPrefs(p); side.update({ prefs: p }); });
  store.on("meta", (m) => { side.update({ meta: m }); statusline.setMeta(m); flow.setData({ meta: m }); });
  store.on("copy", (c) => flow.setData({ copy: c }));
  store.on("flow", (f) => { side.update({ flow: f }); flow.setData({ flow: f }); });

  const man = await bridge.post("manifest");
  let firstData = -1;
  try {
    await Promise.all(Object.entries(man?.versions || {}).map(([n, s]) => bridge.load(n, s)));
    firstData = performance.now() - t0;
  } catch (e) {
    await bridge.post("loadFailed", { status: e.status ?? 0 });
    return;
  }
  if (!snapshot.restore(man.snapshot)) nav.go("flow");
  if (man.dive) await nav.dive(man.dive);
  if (mode === "fixture") await fixtureState(side);
  await document.fonts.ready;
  window.app.ready = true;
  await bridge.post("ready", { t0, firstData });
  if (mode === "fixture" && H.get("drive")) await runDrive(H.get("drive"));
}

/** Browser lane only: hash parameters put the page in the state a frame names. */
async function fixtureState() {
  const f = window.app.flow;
  const X = window.__FIXTURE__?.expected ?? {};
  // "@1" names the fixture's second Flow range; "@ordinary" and "@reader" name its cycles.
  const range = H.get("range")?.startsWith("@") ? X.flowRanges?.[+H.get("range").slice(1)]?.range : null;
  if (range) await f.setRange(range.from, range.to);
  else if (H.get("range")) { const [a, b] = H.get("range").split(",").map(Number); await f.setRange(a, b); }
  const sel = { "@ordinary": X.ordinaryCycle, "@reader": X.readerRun }[H.get("sel")] ?? H.get("sel");
  if (sel) f.pick(sel);
  if (H.get("terms")) f.openTerms(true);
  if (H.get("hover")) document.querySelector(`[data-stage="${CSS.escape(H.get("hover"))}"]`)?.classList.add("force-hover");
  if (H.get("focus") === "chain") f.focusChain();
  if (H.get("scroll") === "bottom") { const s = document.getElementById("side"); s.scrollTop = s.scrollHeight; }
}

async function runDrive(name) {
  await new Promise((res, rej) => {
    const s = document.createElement("script");
    s.src = "test/drive.js";
    s.onload = res;
    s.onerror = rej;
    document.head.append(s);
  });
  const out = await window.__drive(name, window.__FIXTURE__?.expected, {});
  const pre = document.createElement("pre");
  pre.id = "drive-log";
  pre.textContent = out.join("\n");
  document.body.append(pre);
}

boot();
