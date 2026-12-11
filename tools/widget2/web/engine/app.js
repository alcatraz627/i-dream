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
import * as patternsPane from "./patterns.js";
import * as ledgerPane from "./ledger.js";
import * as readerPane from "./reader.js";
import * as landingPane from "./landing.js";
import * as changesPane from "./changes.js";
import * as listPane from "./list.js";
import * as settingsPane from "./settings.js";
import { themeFor, paletteFor, paletteHref } from "./looks.js";
import * as searchOverlay from "./search.js";

const t0 = performance.now();
const H = new URLSearchParams(location.hash.slice(1));
const root = document.documentElement;
const SCALE = { S: 1, M: 1.12, L: 1.26 };
let theme = null;
let flow = null;
let patterns = null;
let ledger = null;
let reader = null;
let landing = null;
let changes = null;
let search = null;
let settings = null;
let prefs = null;
/** The eight list homes, by pane id, in sidebar order. */
const LISTS = ["proposals", "hints", "intentions", "insights", "sessions", "evidence", "gates", "runs"];
const lists = {};

window.app = {
  ready: false,
  stats,
  store,
  changed,
  command,
  // A dive closes the search, as today's `open` does.
  dive: (d) => { search?.close(); return nav.dive(d); },
  snapshot: () => snapshot.capture(),
  restore: (s) => snapshot.restore(s),
  watches: watchCount,
  actions: bridge.actions,
  setDry: bridge.setDry,
  get lastDive() { return nav.lastDive; },
  /** The look the page wears now: its id, palette and scheme, and its palettes. */
  looks: {
    theme: () => theme.id, palette: () => root.dataset.palette, scheme: () => root.dataset.scheme,
    palettes: () => theme.palettes.map(({ id, name, scheme }) => ({ id, name, scheme })),
    /** Resolves once every stylesheet the look asked for has loaded. */
    ready: () => Promise.all(Object.values(sheets)),
  },
  /** Adds a palette to the look (the browser lane's test palette); the Palette picker lists it at once. */
  addPalette(p) { if (!theme.palettes.some((x) => x.id === p.id)) theme.palettes.push(p); applyPrefs(prefs); settings?.setData({ theme }); },
  pane: () => nav.pane(),
  openId: (id) => nav.openId(id),
  backStack: () => nav.backStack(),
};

// Each stylesheet the look adds, by id, as a promise that settles once it has loaded (or failed).
const sheets = {};

/** Points a stylesheet link at href; `sheets[id]` settles when that sheet is in. */
function link(id, href) {
  let l = document.getElementById(id);
  if (!l) { l = document.createElement("link"); l.id = id; l.rel = "stylesheet"; document.head.append(l); }
  if (l.getAttribute("href") !== href) {
    sheets[id] = new Promise((res) => { l.addEventListener("load", res, { once: true }); l.addEventListener("error", res, { once: true }); });
    l.setAttribute("href", href);
  }
  return l;
}

/**
 * Puts the owner's look on the page, live: the scheme Swift resolved (Appearance, or the
 * system's while it follows the system), that scheme's palette, and the size. A palette is a
 * stylesheet of tokens, so a switch swaps one link and nothing is rebuilt.
 */
function applyPrefs(p) {
  if (p) prefs = p;
  const scheme = p?.scheme || H.get("t") || "dark";
  root.dataset.scheme = scheme;
  root.dataset.theme = theme.id;
  const pal = paletteFor(theme, scheme, p?.palettes);
  root.dataset.palette = pal.id;
  link("palette", paletteHref(theme, pal));
  root.style.setProperty("--k", SCALE[p?.scale || H.get("size")] ?? 1);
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
  if (name.startsWith("pane:")) { search.close(); nav.go(name.slice(5)); return; }
  // Back steps out of an open search or card first, as Swift's goBack does.
  if (name === "back") { if (!search.back()) nav.goBack(); return; }
  if (name === "search") { search.open(); return; }
  if (name === "toggleSearch") { search.toggle(); return; }
  if (name === "next" || name === "previous") { search.step(name === "next" ? 1 : -1); return; }
  if (["zoomIn", "zoomOut", "fit"].includes(name) && nav.pane() === "patterns") patterns.command(name);
}

async function boot() {
  const mode = await bridge.init();
  if (mode === "fixture" && H.get("still")) root.classList.add("still");
  // A page that loads hidden (behind a native pane, or offscreen) shows its final frame:
  // its entrance would otherwise wait, invisible, for a first frame that never comes.
  if (document.hidden) root.classList.add("still");
  // Only Librarium is built; a stored look that is not built falls back to it.
  const mod = (await themeFor(null).load()).default;
  theme = { ...mod, palettes: [...mod.palettes] };
  link("skin", `themes/${theme.id}/${theme.skin}`);
  applyPrefs(null);

  const side = sidebar.mount(document.getElementById("side"), { search: () => search.open() });
  statusline.mount(document.getElementById("status"));
  // What a look may use: read the motion setting, animate and watch sizes only
  // through the engine, and ask for a destination or a hover line.
  const apiFor = (owner) => ({
    follow: nav.follow, hover: statusline.setHelp, changed: snapshot.changed,
    observeResize: (el, fn) => observeResize(owner, el, fn),
    animate: (fn, ms) => animate(owner, fn, ms),
    reducedMotion,
  });
  flow = flowPane.create(document.getElementById("panes"), theme, apiFor("flow"));
  flow.hide();
  nav.register("flow", flow);
  window.app.flow = flow.api;
  patterns = patternsPane.create(document.getElementById("panes"), theme, apiFor("patterns"));
  patterns.hide();
  nav.register("patterns", patterns);
  window.app.patterns = patterns.api;
  ledger = ledgerPane.create(document.getElementById("panes"), theme, apiFor("ledger"));
  ledger.hide();
  nav.register("ledger", ledger);
  window.app.ledger = ledger.api;
  reader = readerPane.create(document.getElementById("panes"), theme, apiFor("reader"));
  reader.hide();
  nav.register("reader", reader);
  window.app.reader = reader.api;
  landing = landingPane.create(document.getElementById("panes"), theme, apiFor("landing"));
  landing.hide();
  nav.register("landing", landing);
  window.app.landing = landing.api;
  changes = changesPane.create(document.getElementById("panes"), theme, apiFor("changes"));
  changes.hide();
  nav.register("changes", changes);
  window.app.changes = changes.api;
  window.app.lists = {};
  for (const id of LISTS) {
    lists[id] = listPane.create(document.getElementById("panes"), theme, apiFor(id), id);
    lists[id].hide();
    nav.register(id, lists[id]);
    window.app.lists[id] = lists[id].api;
  }
  settings = settingsPane.create(document.getElementById("panes"), theme, apiFor("settings"));
  settings.hide();
  nav.register("settings", settings);
  window.app.settings = settings.api;
  search = searchOverlay.create(document.getElementById("app"), { follow: nav.follow });
  nav.onOpenIdReply((r) => search.idReply(r));
  window.app.search = search.api;
  window.app.searchOverlay = search;
  nav.onNavigate((id) => { side.update({ pane: id }); statusline.setHint(HINTS[id] ?? (lists[id] ? HINTS.list : HINTS.work)); snapshot.changed(); });

  store.on("prefs", (p) => { applyPrefs(p); side.update({ prefs: p }); settings.setData({ prefs: p }); });
  store.on("meta", (m) => { side.update({ meta: m }); statusline.setMeta(m); for (const p of [flow, ledger, reader, landing, changes]) p.setData({ meta: m }); });
  store.on("copy", (c) => { for (const p of [flow, patterns, ledger, reader, landing, changes, settings, ...Object.values(lists)]) p.setData({ copy: c }); });
  store.on("settings", (s) => settings.setData({ settings: s }));
  store.on("lists", (l) => { for (const p of Object.values(lists)) p.setData({ lists: l }); });
  store.on("changes", (c) => changes.setData({ changes: c }));
  store.on("patterns", (p) => patterns.setData({ patterns: p }));
  store.on("ledger", (l) => ledger.setData({ ledger: l }));
  store.on("reader", (r) => reader.setData({ reader: r }));
  store.on("landing", (l) => landing.setData({ landing: l }));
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
  // A dive scrolls to its target and reports whether it is in view; both are measured
  // in the look's layout, so the skin and palette must be in first.
  await Promise.all(Object.values(sheets));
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
  // palette=alt: the test palette (web/test/palettes/night-alt.css) added as a second dark palette and picked, on any pane.
  if (H.get("palette") === "alt") {
    window.app.addPalette({ id: "night-alt", name: "Night, slate", scheme: "dark", href: "test/palettes/night-alt.css" });
    await bridge.post("ui.set", { key: `ui.palette.${theme.id}.dark`, value: "night-alt" });
    await bridge.post("ui.set", { key: "ui.appearance", value: "dark" });
    await new Promise((r) => setTimeout(r, 50));
    await window.app.looks.ready();
  }
  await paneState();
  if (H.get("term")) await termInView(H.get("term"));
  if (H.get("search") || H.get("card")) await searchState();
}

/**
 * Browser lane: term=<name> scrolls the open term card until that term is at its top, so a
 * term below the card's fold (Patterns caps the card's height to keep the map in view) is read
 * on screen. The probe's meaning check draws one frame per term this way.
 */
async function termInView(term) {
  await document.fonts.ready;
  const want = term.trim().toLowerCase();
  const dt = [...document.querySelectorAll(".pane:not([hidden]) .pglossary dt")].find((d) => d.textContent.trim().toLowerCase() === want);
  dt?.scrollIntoView({ block: "start" });
}

async function paneState() {
  if (H.get("p") === "patterns") return patternsState();
  if (H.get("p") === "ledger") return ledgerState();
  if (H.get("p") === "reader") return readerState();
  if (H.get("p") === "landing") return landingState();
  if (H.get("p") === "settings") return settingsState();
  if (H.get("p") === "changes") { nav.go("changes"); if (H.get("terms")) window.app.changes.openTerms(true); return; }
  if (LISTS.includes(H.get("p"))) return listState(H.get("p"));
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

/**
 * Browser lane: search over the pane. search=<query> opens it on that query, ssel=N selects the Nth
 * result; card=@nohome opens the card of the first association, the kind no pane carries.
 */
async function searchState() {
  const S = window.app.searchOverlay, A = window.app.search;
  if (H.get("card")) {
    S.open({ keepQuery: false });
    const idx = await A.ready();
    const e = idx?.entries.find((x) => (H.get("card") === "@nohome" ? x.kind === "association" && x.related?.length : x.uid === H.get("card")));
    if (e) S.showCard(e.kind, e.id);
    return;
  }
  S.open({ keepQuery: false });
  A.setQuery(H.get("search"));
  // A wait state is the frame itself: nothing to wait for.
  if (!H.get("indexState")) await A.ready();
  if (H.get("ssel")) A.select(+H.get("ssel"));
}

/** Browser lane: the Patterns states a frame names. "@rank1" is the strongest pattern, "@group3" the third member of the first group of three or more. */
async function patternsState() {
  const P = window.app.patterns;
  nav.go("patterns");
  await P.whenLaid();
  // Scrolling inside the desk is measured in the bundled faces, so wait for them.
  await document.fonts.ready;
  const sec = store.get("patterns");
  const group = sec?.associations?.find((a) => a.members.length >= 3);
  const named = { "@rank1": sec?.nodes?.[0]?.id, "@group3": group?.members?.[2] };
  const list = (k) => (H.get(k) ? H.get(k).split(",") : []);
  if (H.get("q") || H.get("cats") || H.get("trends")) P.setFilter({ search: H.get("q") ?? "", cats: list("cats"), trends: list("trends") });
  if (H.get("cursor")) P.setCursor(+H.get("cursor"));
  const press = (k, n = 1) => { for (let i = 0; i < n; i++) document.body.dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true })); };
  const sel = named[H.get("sel")] ?? H.get("sel");
  if (sel) P.select(sel);
  if (H.get("sel") === "@group3" && group) P.revealAssoc(group.id);
  if (H.get("j")) press("j", +H.get("j"));
  if (H.get("enter")) press("Enter");
  if (H.get("j2")) press("j", +H.get("j2"));
  P.settle();
  if (H.get("cam")) { const [x, y, k] = H.get("cam").split(",").map(Number); P.camera(x, y, k); }
  if (H.get("hover")) { const id = named[H.get("hover")] ?? H.get("hover"); const at = P.nodeAt(id); if (at) P.hoverAt(at[0], at[1]); }
  if (H.get("terms")) P.openTerms(true);
}

/** Browser lane: the Ledger states a frame names. "@first" is the first row, "@fix" the first with a fix line. */
async function ledgerState() {
  const L = window.app.ledger;
  nav.go("ledger");
  const list = (k) => (H.get(k) ? H.get(k).split(",") : []);
  if (H.get("q") || H.get("states") || H.get("kinds")) L.setFilter({ search: H.get("q") ?? "", states: list("states"), kinds: list("kinds") });
  if (H.get("j")) for (let i = 0; i < +H.get("j"); i++) document.body.dispatchEvent(new KeyboardEvent("keydown", { key: "j", bubbles: true }));
  const rows = L.state().rows;
  const sec = store.get("ledger");
  const named = { "@first": rows[0], "@fix": [...(sec?.sources ?? []), ...(sec?.retired ?? [])].find((s) => s.fix && rows.includes(s.id))?.id ?? rows[0] };
  const open = named[H.get("open")] ?? H.get("open");
  if (open) L.expand(open);
  if (H.get("terms")) L.openTerms(true);
  if (H.get("scroll") === "bottom") { const s = document.querySelector(".pane-ledger .pane-scroll"); s.scrollTop = s.scrollHeight; }
}

const press = (k, n = 1) => { for (let i = 0; i < n; i++) document.body.dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true })); };
const listOf = (k) => (H.get(k) ? H.get(k).split(",") : []);

/** Browser lane: the Reader states a frame names. "@first" is the first card, "@older" the run before the latest. */
async function readerState() {
  const R = window.app.reader;
  nav.go("reader");
  // Opening and scrolling are measured in the bundled faces, so wait for them. A face is
  // asked for only when layout first uses it, so lay out before waiting.
  void document.body.offsetHeight;
  await document.fonts.ready;
  const sec = store.get("reader");
  const run = H.get("run") === "@older" ? sec?.runs?.[1]?.week : H.get("run");
  if (run || H.get("q") || H.get("kinds") || H.get("domains")) R.setFilter({ run, search: H.get("q") ?? "", kinds: listOf("kinds"), domains: listOf("domains") });
  if (H.get("j")) press("j", +H.get("j"));
  const named = { "@first": R.state().rows.length ? sec.findings.find((f) => f.id === R.state().rows[0])?.cluster : null };
  const open = named[H.get("open")] ?? H.get("open");
  if (open) R.expand(open);
  if (H.get("folds")) R.openFolds();
  if (H.get("terms")) R.openTerms(true);
  if (H.get("scroll") === "bottom") { const s = document.querySelector(".pane-reader .pane-scroll"); s.scrollTop = s.scrollHeight; }
}

/** Browser lane: the Landing states a frame names. "@first" is the first effect row; scroll=book brings the register up. */
async function landingState() {
  const L = window.app.landing;
  nav.go("landing");
  void document.body.offsetHeight;
  await document.fonts.ready;
  if (H.get("q") || H.get("groups")) L.setFilter({ search: H.get("q") ?? "", groups: listOf("groups").map((g) => g.replace(/-/g, " ")) });
  if (H.get("j")) press("j", +H.get("j"));
  const open = H.get("open") === "@first" ? L.state().rows[0] : H.get("open");
  if (open) L.focus(open);
  if (H.get("focus") === "chain") L.focusChain();
  if (H.get("terms")) L.openTerms(true);
  if (H.get("scroll") === "book") L.scrollTo("book");
}

/**
 * Browser lane: a list's states. q and chip filter it; open=@first opens the first row, @hint the
 * first hint, @deep the first row past the 200 drawn (by a dive, as a link would open it); j moves
 * the cursor; flip=busy|note|failed shows the opened hint's promotion running, answered, or failed.
 */
async function listState(id) {
  const L = window.app.lists[id];
  nav.go(id);
  // The index arrives as Swift would send it; a wait state is the frame itself.
  if (!H.get("indexState")) await window.app.search.ready();
  void document.body.offsetHeight;
  await document.fonts.ready;
  if (H.get("q") || H.get("chip")) L.setFilter({ search: H.get("q") ?? "", chip: H.get("chip") });
  if (H.get("j")) press("j", +H.get("j"));
  const rows = () => window.app.search.index()?.entries ?? [];
  const named = {
    "@first": () => L.state().drawn[0],
    "@hint": () => L.state().drawn.find((x) => rows().some((e) => e.id === x && e.kind === "hint")),
  };
  if (H.get("open") === "@deep") {
    const deep = L.firstPastCap();
    if (deep) await nav.dive({ pane: id, scope: { kind: "item", value: deep } });
  } else {
    const open = named[H.get("open")]?.() ?? H.get("open");
    if (open) L.expand(open);
  }
  const f = H.get("flip");
  if (f && L.state().expanded) {
    const exp = L.state().expanded;
    const note = { note: { id: exp, text: "✓ promoted to live (stand-in answer)", failed: false },
      failed: { id: exp, text: "could not flip: i-dream promotions exited 1 (stand-in answer)", failed: true } }[f] ?? null;
    L.showFlip({ busy: f === "busy" ? [exp] : [], note });
  }
  if (H.get("terms")) L.openTerms(true);
}

/**
 * Browser lane: the Settings states a frame names. tab=all opens All settings; the fixture
 * bridge has already put in Swift's busy, failed, pending, inactive or no-tool section when
 * settingsState names one.
 */
async function settingsState() {
  nav.go("settings");
  if (H.get("tab")) await bridge.post("ui.set", { key: "ui.settingsTab", value: H.get("tab") });
  await new Promise((r) => setTimeout(r, 50));
  await window.app.looks.ready();
  void document.body.offsetHeight;
  await document.fonts.ready;
  if (H.get("terms")) settings.api.openTerms(true);
  if (H.get("scroll") === "bottom") { const s = document.querySelector(".pane-settings .pane-scroll"); s.scrollTop = s.scrollHeight; }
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

/** A start that threw, before or after the first data: tell Swift, so the cover offers Retry and not "Loading" for ever. */
function startFailed(e) {
  bridge.post("loadFailed", { status: e?.status ?? 0, why: String(e?.message ?? e).slice(0, 200) }).catch(() => {});
}

boot().catch(startFailed);
