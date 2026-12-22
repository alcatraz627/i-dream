// Patterns: the map of what dreaming found, and the desk beside it. The
// engine owns the state (search, category and trend filters, the open card,
// the list cursor, the camera), the keys, the counts and what a click leads
// to; the look draws the map. The map is two canvases: the main layer
// redraws when the data, filters, selection or camera change, and the
// overlay redraws alone for what follows the pointer, so a hover sweep never
// repaints the map (SPEC.md §4.2).
//
// A look may also export `patterns.controls(stage, api)`: extra controls laid
// over the map (a compass, a lens turret). It is called once per pane and
// returns `{ update(view), hide(), destroy() }`, all optional. `update` runs
// after each main-layer draw with the draw's view (`g`, `k`, `fitK`, `W`, `H`,
// `toS`, `shown`). `api` is `select(id)` (opens a pattern, flying the camera),
// `objective(n)` (zoom to n times the fit-all zoom), `animate`,
// `reducedMotion` and `redrawOverlay` (repaint the overlay layer once).

import { openInClaude as openInClaudeRow } from "./components/open-in-claude.js";
import { h, clear, fill, icon } from "./dom.js";
import * as bridge from "./bridge.js";
import * as keys from "./keys.js";
import * as header from "./pane-header.js";
import { patternRows, patternChipCounts } from "./select.js";
import { setShown, countDraw, stats } from "./scheduler.js";
import { buildGraph, neighbours } from "./graph/model.js";
import { layoutKey, computeLayout, apply as applyLayout } from "./graph/layout.js";
import { createCamera } from "./graph/camera.js";
import { bindPointer } from "./graph/pointer.js";
import { hull, labelPoint } from "./graph/hull.js";
import { createPlacer, shortText } from "./graph/labels.js";

const MAX_PX = 6e6;
const XREF_SHOWN = 3;
const NEIGHBOURS_SHOWN = 6;

export function create(root, theme, api) {
  const T = theme.patterns;
  const st = { search: "", cats: new Set(), trends: new Set(), sel: -1, cursor: -1, hov: -1, kf: -1, group: null, xrefAll: false, nAll: false, cmd: null, hot: null };
  let sec = null, copy = null, g = buildGraph(null), rows = [], rowPos = new Map(), shown = new Set(), match = null;
  let laid = false, shownNow = false, pendingCam = null, colorsKey = "", C = {}, dpr = 1, nlist = [];
  let fitStale = true, fitSize = "", fitKValue = 0;

  // ---- DOM ----
  const el = h("section", { class: "pane pane-patterns", data: { id: "patterns" }, "aria-label": "Patterns", hidden: true });
  const head = h("header", { class: "pane-head pt-head" });
  const high = h("div", { class: "pt-high" });
  const input = h("input", { id: "pt-q", type: "search", placeholder: "Search text or id", autocomplete: "off", spellcheck: "false", "aria-label": "Search patterns" });
  const tools = h("div", { class: "pt-tools" });
  const searchLabel = h("label", { class: "pt-search" }, icon("search", 13), input, h("kbd", {}, "/"));
  const chips = h("div", { class: "pt-chips" });
  tools.append(searchLabel, chips);
  const main = h("canvas", { class: "pt-main", "aria-label": "Pattern map", role: "img" });
  const over = h("canvas", { class: "pt-over", "aria-hidden": "true" });
  const scratch = document.createElement("canvas");
  const found = h("span", { class: "pt-found", hidden: true });
  const tip = h("div", { class: "pt-tip", hidden: true });
  const legend = h("div", { class: "pt-legend" }, T.legend.map((l) => h("span", { class: ["lg", `lg-${l.mark}`] }, h("i"), l.text)));
  const zoom = h("div", { class: "pt-zoom" },
    h("button", { title: "Zoom out (⌘-)", "aria-label": "Zoom out", data: { act: "zoomOut" }, on: { click: () => command("zoomOut") } }, "−"),
    h("button", { title: "Fit (⌘0)", "aria-label": "Fit", data: { act: "fit" }, on: { click: () => command("fit") } }, icon("system", 13)),
    h("button", { title: "Zoom in (⌘+)", "aria-label": "Zoom in", data: { act: "zoomIn" }, on: { click: () => command("zoomIn") } }, "+"));
  const stage = h("div", { class: "pt-stage", data: { id: "pattern-map" } }, main, over, found, zoom, tip);
  const cardEl = h("div", { class: "desk-card", hidden: true });
  const listHead = h("h3", { class: "desk-h" });
  const listEl = h("div", { class: "desk-list", role: "listbox", "aria-label": "Patterns, strongest first" });
  const desk = h("aside", { class: "desk" }, cardEl, h("div", { class: "desk-lower" }, listHead, listEl));
  el.append(h("div", { class: "pt" }, h("div", { class: "pt-left" }, head, high, tools, stage, legend), desk));
  root.append(el);

  const hdr = header.mount(head, "patterns", { changed: api.changed });
  const cam = createCamera(() => drawMain(), (fn, ms) => api.animate(fn, ms), T.spread);
  const ptr = bindPointer(over, cam, g, { hover: (i) => setHover(i), click: (i) => (i >= 0 ? select(i, { fly: true }) : select(-1)) });
  const unResize = api.observeResize(stage, () => resize());
  const ctl = T.controls?.(stage, {
    select: (id) => selectId(id),
    objective: (n) => { const fk = fitK(); if (fk) { cam.zoomAt((fk * n) / cam.cam.k); api.changed(); } },
    animate: (fn, ms) => api.animate(fn, ms),
    reducedMotion: api.reducedMotion,
    redrawOverlay: () => drawOver(),
  });

  // A new search starts from its best match: return opens that one until an arrow moves on.
  input.addEventListener("input", () => { st.search = input.value; st.cursor = -1; refilter(); api.changed(); });

  // ---- data and filters ----
  const node = (i) => g.nodes[i];
  const idx = (id) => g.byId.get(id) ?? -1;

  /** The category under the pointer in the chips: the map dims the rest while it is there. */
  function setHot(c) { if (st.hot === c) return; st.hot = c; drawMain(); }

  function refilter() {
    st.hot = null;
    const f = { search: st.search, cats: st.cats, trends: st.trends };
    rows = patternRows(g.nodes, f);
    rowPos = new Map(rows.map((n, k) => [n.i, k]));
    shown = new Set(rows.map((n) => n.i));
    fitStale = true;
    const q = st.search.trim().toLowerCase();
    match = q ? new Set(patternRows(g.nodes, { search: st.search, cats: new Set(), trends: new Set() }).map((n) => n.i)) : null;
    if (st.cursor >= rows.length) st.cursor = rows.length - 1;
    renderTools();
    renderList();
    found.hidden = !match;
    found.textContent = match ? `${rows.length} found` : "";
    drawMain();
  }

  function renderHeader() {
    hdr.update({ copy, chips: [], status: sec?.status ?? "" });
  }

  function renderHighlights() {
    const hl = sec?.highlights;
    if (!hl) { clear(high); return; }
    const on = st.trends.size === 1 && st.trends.has("worsening");
    fill(high,
      hl.strongest ? h("button", { class: "chip chip-btn", title: "Open the strongest pattern", data: { act: "strongest" },
        on: { click: () => openId(hl.strongest.id) } }, icon("insights", 12), hl.strongest.text) : null,
      hl.reinforced ? h("button", { class: "chip chip-btn", title: "Open the most reinforced pattern", data: { act: "reinforced" },
        on: { click: () => openId(hl.reinforced.id) } }, "↗ ", hl.reinforced.text) : null,
      // Nothing worsening is said once, by the filter below.
      hl.worsening || on ? h("button", { class: ["chip", "chip-btn", on && "on"], "aria-pressed": String(on), title: "Show only worsening patterns", data: { act: "worsening" },
        on: { click: () => { st.trends = on ? new Set() : new Set(["worsening"]); refilter(); api.changed(); } } },
        "worsening", h("b", {}, String(hl.worsening))) : null,
      h("span", { class: "stat" }, h("b", {}, String(hl.unlinked)), "drawn patterns with no link"));
  }

  function renderTools() {
    if (!sec) return;
    const f = { search: st.search, cats: st.cats, trends: st.trends };
    const n = patternChipCounts(g.nodes, f, sec.categories, sec.trends);
    const chip = (kind, v, label, count, on, color) => h("button", {
      class: ["fchip", `f-${kind}`, on && "on"], "aria-pressed": String(on), data: { chip: `${kind}:${v}` },
      style: color ? { "--c": color } : null, title: `${on ? "Remove" : "Add"} ${label}`,
      on: { mouseenter: () => { if (kind === "cat") setHot(v); }, mouseleave: () => setHot(null),
        click: () => { const s = kind === "cat" ? st.cats : st.trends; s.has(v) ? s.delete(v) : s.add(v); refilter(); api.changed(); } },
    }, color ? h("i") : null, label, h("b", {}, String(count)));
    const any = st.cats.size || st.trends.size || st.search;
    // Only the chips re-render; the field stays put, so typing keeps its focus and caret.
    chips.replaceChildren(
      h("div", { class: "fgroup", role: "group", "aria-label": "Category" }, sec.categories.map((c) =>
        chip("cat", c, T.wingName(c), n.cats[c], st.cats.has(c), `var(--c-${c})`))),
      h("div", { class: "fgroup", role: "group", "aria-label": "Trend" }, sec.trends.map((t) => chip("trend", t, t, n.trends[t], st.trends.has(t))),
        any ? h("button", { class: "linkish clear", data: { act: "clear" }, on: { click: () => clearFilters() } }, icon("close", 11), "clear") : null));
  }

  function clearFilters() {
    st.search = ""; input.value = ""; st.cats.clear(); st.trends.clear();
    refilter(); api.changed();
  }

  // ---- the desk ----
  function row(n, extra) {
    return h("button", {
      class: ["prow", rowPos.get(n.i) === st.cursor && "cursor", n.i === st.sel && "open"], role: "option",
      "aria-selected": String(n.i === st.sel), data: { id: n.id, i: String(n.i) }, style: { "--c": `var(--c-${n.category})` },
      on: { click: () => { st.cursor = rowPos.get(n.i) ?? st.cursor; select(n.i, { fly: true }); } },
    }, h("i"), h("span", { class: "pt-text" }, n.text), h("em", {}, extra ?? `rank ${n.rank} · ${n.strength.toFixed(2)} · ${n.trend}`));
  }

  function renderList() {
    fill(listHead, "Ranked", h("span", { class: "n" }, rows.length === g.nodes.length ? `${rows.length} drawn` : `${rows.length} of ${g.nodes.length} drawn`));
    if (!rows.length) {
      fill(listEl, h("div", { class: "empty-line" }, `No drawn pattern matches these filters${st.search ? ` and "${st.search}"` : ""}.`));
      return;
    }
    fill(listEl, rows.map((n) => row(n)));
    scrollCursor();
  }

  function scrollCursor() {
    const r = listEl.querySelector(".prow.cursor");
    if (r) r.scrollIntoView({ block: "nearest" });
  }

  function markList() {
    for (const r of listEl.children) {
      const i = +r.dataset.i;
      r.classList.toggle("cursor", rowPos.get(i) === st.cursor);
      r.classList.toggle("open", i === st.sel);
      r.setAttribute("aria-selected", String(i === st.sel));
    }
    scrollCursor();
  }

  function renderCard() {
    if (st.sel < 0) { cardEl.hidden = true; clear(cardEl); return; }
    const n = node(st.sel);
    nlist = neighbours(g, st.sel);
    const as = g.assocOf[st.sel];
    const shownX = st.xrefAll ? as : as.slice(0, XREF_SHOWN);
    cardEl.hidden = false;
    fill(cardEl,
      h("article", { class: "icard", data: { id: n.id }, style: { "--c": `var(--c-${n.category})` } },
        h("div", { class: "top" }, h("i"), `${T.wingName(n.category)} · ${n.valence} · ${n.trend}`,
          h("button", { class: "id", title: "Copy the id", data: { act: "copy-id" }, on: { click: () => bridge.post("copy", { text: n.id }) } }, n.id)),
        h("p", { class: "itext" }, n.text),
        h("div", { class: "stats" },
          stat(n.strength.toFixed(2), "strength"), stat((n.confidence ?? 0).toFixed(2), "confidence"),
          stat(`${n.rank}`, `rank of ${sec.drawn}`), stat(String(n.projects), n.projects === 1 ? "project" : "projects")),
        h("div", { class: "iline" }, [`${n.occurrences} ${n.occurrences === 1 ? "occurrence" : "occurrences"}, ${n.last7} this week, ${n.prior7} the week before`,
          n.firstSeen ? `first seen ${n.firstSeen}` : null, n.lastSeen ? `last seen ${n.lastSeen} ago` : null].filter(Boolean).join(" · ")),
        // The same Open in Claude row as every other pane: copy, and the command folded until asked for.
        h("div", { class: "iacts" }, openInClaudeRow("pattern", n.id))),
      h("h3", { class: "desk-h" }, "Neighbours", h("span", { class: "n" }, String(nlist.length))),
      nlist.length
        ? h("div", { class: "nlist", data: { group: "neighbours" } }, (st.nAll ? nlist : nlist.slice(0, NEIGHBOURS_SHOWN)).map((j) => row(node(j), `×${g.nbr[st.sel].get(j).assoc.size} · rank ${node(j).rank}`)))
        : h("div", { class: "empty-line" }, "No linked patterns yet"),
      nlist.length > NEIGHBOURS_SHOWN ? h("button", { class: "linkish more", data: { act: "neighbours-more" },
        on: { click: () => { st.nAll = !st.nAll; renderCard(); } } }, st.nAll ? "fewer" : `${nlist.length - NEIGHBOURS_SHOWN} more`) : null,
      as.length ? h("h3", { class: "desk-h" }, "Cross-references", h("span", { class: "n" }, String(as.length))) : null,
      shownX.map((a) => xref(a, n)),
      as.length > XREF_SHOWN ? h("button", { class: "linkish more", data: { act: "xref-more" },
        on: { click: () => { st.xrefAll = !st.xrefAll; renderCard(); } } }, st.xrefAll ? "fewer" : `${as.length - XREF_SHOWN} more`) : null);
    for (const r of cardEl.querySelectorAll(".nlist .prow")) {
      r.addEventListener("mouseenter", () => { st.kf = +r.dataset.i; drawOver(); });
      r.addEventListener("mouseleave", () => { st.kf = -1; drawOver(); });
    }
  }

  function stat(v, label) { return h("div", {}, h("b", {}, v), h("span", {}, label)); }

  function xref(a, self) {
    const others = a.members.map(idx).filter((j) => j >= 0 && j !== self.i);
    const group = a.members.map(idx).filter((j) => j >= 0);
    return h("div", { class: "xref", data: { assoc: a.id },
      on: { mouseenter: () => { st.group = group; drawOver(); }, mouseleave: () => { st.group = null; drawOver(); } } },
      h("span", { class: "hy" }, a.hypothesis),
      a.rule ? h("span", { class: "rule" }, h("b", {}, "Suggested rule: "), a.rule) : null,
      h("div", { class: "members" }, others.map((j) => h("button", { class: "mem", data: { id: node(j).id, i: String(j) }, title: node(j).text,
        style: { "--c": `var(--c-${node(j).category})` }, on: { click: () => select(j, { fly: true }) } }, h("i"), shortText(node(j).text, 44)))),
      h("div", { class: "meta" }, h("span", {}, `${a.confidence.toFixed(2)} confidence`), h("span", {}, `${a.size} patterns`),
        a.promoted ? h("span", { class: "pro" }, "promoted") : null));
  }

  // ---- selection, cursor, hover ----
  function select(i, opts = {}) {
    st.sel = i;
    st.kf = -1; st.group = null; st.xrefAll = false; st.nAll = false;
    tip.hidden = true;
    if (i >= 0 && rowPos.has(i) && !opts.keepCursor) st.cursor = rowPos.get(i);
    renderCard();
    markList();
    if (i >= 0 && opts.fly) focusFit(i, true);
    drawMain();
    drawOver();
    if (i >= 0) cardEl.scrollTop = 0;
    api.changed();
  }

  function openId(id) { const i = idx(id); if (i < 0) return; if (!shown.has(i)) clearFilters(); st.cursor = rowPos.get(i) ?? -1; select(i, { fly: true }); }

  function setHover(i) {
    st.hov = i;
    drawOver();
    const cat = i >= 0 ? `cat:${node(i).category}` : null;
    for (const c of chips.querySelectorAll(".f-cat")) c.classList.toggle("lit", c.dataset.chip === cat);
    if (i < 0 || i === st.sel) { tip.hidden = true; api.hover(""); return; }
    const n = node(i);
    const [x, y] = cam.toS(n.x, n.y);
    fill(tip, h("span", {}, n.text), h("span", { class: "k" }, `${T.wingName(n.category)} · ${n.strength.toFixed(2)} · ${g.nbr[i].size} links`));
    tip.style.left = `${Math.min(cam.cam.W - 270, x + 14)}px`;
    tip.hidden = false;
    // Under the mark, or over it when the text would run off the map.
    tip.style.top = `${y + 12 + tip.offsetHeight > cam.cam.H ? Math.max(4, y - 12 - tip.offsetHeight) : y + 12}px`;
    api.hover(`${n.category} · strength ${n.strength.toFixed(2)} · rank ${n.rank} of ${sec?.drawn ?? g.nodes.length} · ${n.trend} · click to open`);
  }

  function moveCursor(d) {
    if (!rows.length) return;
    st.cursor = st.cursor < 0 ? (d > 0 ? 0 : rows.length - 1) : Math.max(0, Math.min(rows.length - 1, st.cursor + d));
    // With a card open the card follows the cursor; otherwise the cursor only marks a row.
    if (st.sel >= 0) select(rows[st.cursor].i, { fly: true });
    else { markList(); drawOver(); api.changed(); }
  }

  function walk(dx, dy) {
    if (st.sel < 0) { const r = rows[Math.max(0, st.cursor)]; if (r) select(r.i, { fly: true, keepCursor: true }); return; }
    const s = node(st.sel);
    // Arrows follow threads: a loose card has nowhere to walk.
    const cand = [...g.nbr[st.sel].keys()];
    let best = -1, bs = Infinity;
    for (const j of cand) {
      const vx = node(j).x - s.x, vy = node(j).y - s.y, d = Math.hypot(vx, vy) || 1;
      const cos = (vx * dx + vy * dy) / d;
      if (cos < 0.35) continue;
      const score = d / (cos * cos);
      if (score < bs) { bs = score; best = j; }
    }
    if (best >= 0) select(best, { fly: true, keepCursor: true });
  }

  function escape() {
    if (st.search) { st.search = ""; input.value = ""; refilter(); api.changed(); return; }
    if (st.sel >= 0) { select(-1); return; }
    if (st.cats.size || st.trends.size) { clearFilters(); }
  }

  // ---- camera ----
  function focusFit(i, anim) {
    const n = node(i);
    const pts = [[n.x, n.y], ...[...g.nbr[i].keys()].map((j) => [node(j).x, node(j).y])];
    // The whole category too, so the selection keeps its wing in view (E8): the view takes the
    // larger of the category and the neighbours, and a neighbour in another category stays in.
    for (const m of g.nodes) if (m.category === n.category) pts.push([m.x, m.y]);
    cam.focusFit(pts, anim);
  }

  const fitPoints = () => g.nodes.filter((n) => shown.has(n.i) || !rows.length).map((n) => [n.x, n.y]);
  function fitAll(anim) { cam.fit(fitPoints(), anim); }
  /** The fit-all zoom, worked out again only after the size, the filters or the layout change. */
  function fitK() {
    const key = `${cam.cam.W}x${cam.cam.H}`;
    if (fitStale || key !== fitSize) { fitStale = false; fitSize = key; fitKValue = laid ? cam.fitZoom(fitPoints()) : 0; }
    return fitKValue;
  }
  function selectId(id) { const i = idx(id); if (i >= 0) select(i, { fly: !!cam.cam.W }); }

  function command(name) {
    if (name === "zoomIn") cam.zoomAt(1.3);
    else if (name === "zoomOut") cam.zoomAt(1 / 1.3);
    else if (name === "fit") fitAll(true);
    api.changed();
  }

  // ---- drawing ----
  /** Reads the palette's tokens; false while the palette stylesheet is still loading. */
  function readColors() {
    const r = document.documentElement;
    const key = `${r.dataset.scheme}/${r.dataset.palette}`;
    if (key === colorsKey) return true;
    const cs = getComputedStyle(r);
    const next = T.colors((n) => cs.getPropertyValue(n).trim());
    if (!next.surface || !next.lamp) return false;
    C = next;
    colorsKey = key;
    return true;
  }
  // A palette switch or a late stylesheet repaints the map in the new inks.
  const palette = document.getElementById("palette");
  const repaint = () => { colorsKey = ""; drawMain(); drawOver(); };
  palette?.addEventListener("load", repaint);

  function resize() {
    const r = stage.getBoundingClientRect();
    const W = stage.clientWidth, H = stage.clientHeight;
    if (!W || !H || !r.width) return false;
    // Backing store at most 6 M pixels per canvas (SPEC.md §4.3).
    dpr = Math.min(window.devicePixelRatio || 1, 2);
    while (W * H * dpr * dpr > MAX_PX && dpr > 0.5) dpr -= 0.25;
    for (const c of [main, over, scratch]) {
      const w = Math.round(W * dpr), hh = Math.round(H * dpr);
      if (c.width !== w || c.height !== hh) { c.width = w; c.height = hh; }
    }
    const first = !cam.cam.W;
    // A map still sitting at its fit keeps fitting when the stage changes size.
    const t = laid && !first && st.sel < 0 ? cam.fitTarget(fitPoints()) : null;
    const atFit = !!t && Math.abs(cam.cam.k - t.k) < 1e-6 && Math.abs(cam.cam.x - t.x) < 0.5 && Math.abs(cam.cam.y - t.y) < 0.5;
    cam.resize(W, H);
    if (atFit) fitAll(false);
    stats.canvasBytes = 3 * Math.round(W * dpr) * Math.round(H * dpr) * 4;
    if (laid && (first || pendingCam)) placeCamera();
    drawMain(); drawOver();
    return true;
  }

  function placeCamera() {
    if (pendingCam) { cam.set(pendingCam.x, pendingCam.y, pendingCam.k, false); pendingCam = null; return; }
    if (st.sel >= 0) focusFit(st.sel, false); else fitAll(false);
  }

  function view(ctx) {
    const sel = st.sel;
    const lit = new Set(sel >= 0 ? [sel, ...g.nbr[sel].keys()] : []);
    const hulls = {};
    return {
      g, W: cam.cam.W, H: cam.cam.H, k: cam.cam.k, fitK: fitK(), dpr, c: C, scratch, toS: cam.toS,
      sel, lit, match, hov: st.hov, kf: st.kf, group: st.group, cursor: rows[st.cursor]?.i ?? -1,
      shown: (i) => shown.has(i) && (!st.hot || node(i).category === st.hot),
      catOn: (c) => (st.hot ? c === st.hot : !st.cats.size || st.cats.has(c)),
      categories: sec?.categories ?? [],
      placer: createPlacer(), regionLabels: [],
      hull(c) {
        if (!hulls[c]) { const pts = hull(g.nodes.filter((n) => n.category === c).map((n) => cam.toS(n.x, n.y))); hulls[c] = { pts, label: labelPoint(pts) }; }
        return hulls[c];
      },
    };
  }

  let lastView = null;
  function drawMain() {
    if (!shownNow || !laid || !cam.cam.W || !readColors()) return;
    const ctx = main.getContext("2d");
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    lastView = view(ctx);
    T.drawMain(ctx, lastView);
    countDraw("patterns", "main");
    ctl?.update?.(lastView);
  }

  function drawOver() {
    if (!shownNow || !laid || !cam.cam.W || !readColors()) return;
    const ctx = over.getContext("2d");
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    T.drawOverlay(ctx, view(ctx));
    countDraw("patterns", "over");
  }

  // ---- layout ----
  async function layOut() {
    const key = layoutKey(g, theme);
    const t0 = performance.now();
    const cached = await bridge.layout(key);
    let info;
    if (cached && applyLayout(g, cached) === g.nodes.length) {
      info = { key, hit: true, ms: Math.round(performance.now() - t0) };
    } else {
      const prev = cached ?? (await bridge.layout("latest"));
      const r = computeLayout(g, theme, prev);
      applyLayout(g, r.positions);
      info = { key, hit: false, ms: r.ms, kept: r.kept, full: r.full };
      bridge.post("layout.save", { key, positions: r.positions });
    }
    stats.layout = info;
    console.info(`layout: ${info.hit ? "cache hit" : `computed in ${info.ms} ms`} ${key}`);
    return info;
  }

  let layoutRun = 0, laying = 0;
  async function setSection(next) {
    const keepSel = st.sel >= 0 ? node(st.sel)?.id : null;
    const keepCursor = rows[st.cursor]?.id ?? null;
    sec = next;
    g = buildGraph(sec);
    ptr.setGraph(g);
    laid = false;
    st.sel = keepSel ? idx(keepSel) : -1;
    st.hov = -1; st.kf = -1; st.group = null;
    const run = ++layoutRun;
    refilter();
    st.cursor = keepCursor ? (rowPos.get(idx(keepCursor)) ?? -1) : st.cursor;
    renderHeader(); renderHighlights(); renderCard(); markList();
    // The map is laid out only once the pane is shown: a page that opens on Flow pays nothing for it.
    if (shownNow) await ensureLaid(run);
  }

  async function ensureLaid(run = layoutRun) {
    if (laid || !sec || laying === run) return;
    laying = run;
    await layOut();
    laying = 0;
    if (run !== layoutRun) return;
    laid = true;
    fitStale = true;
    ready.resolve?.();
    if (cam.cam.W) placeCamera(); else resize();
    drawMain(); drawOver();
  }

  const ready = {};
  const whenLaid = new Promise((res) => { ready.resolve = res; });

  const paneKeys = {
    pans: true,
    j: () => moveCursor(1),
    k: () => moveCursor(-1),
    Enter: () => { const r = rows[Math.max(0, st.cursor)]; if (r) select(r.i, { fly: true }); },
    Escape: () => escape(),
    "/": () => { input.focus(); input.select(); },
    f: () => { const c = sec?.categories?.[0]; if (!c) return; st.cats.has(c) ? st.cats.delete(c) : st.cats.add(c); refilter(); api.changed(); },
  };
  for (const [k, d] of Object.entries({ ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] })) {
    paneKeys[k] = (e) => { if (e.altKey) { cam.pan(d[0] * 60, d[1] * 60); api.changed(); } else if (st.sel < 0 && d[1]) moveCursor(d[1]); else walk(...d); };
  }

  return {
    el,
    setData(next) {
      if ("copy" in next) { copy = next.copy; renderHeader(); }
      if ("patterns" in next) return setSection(next.patterns);
    },
    show() {
      el.hidden = false; shownNow = true; setShown("patterns", true); keys.setPaneKeys(paneKeys);
      resize(); drawMain(); drawOver();
      ensureLaid();
    },
    hide() { el.hidden = true; shownNow = false; setShown("patterns", false); tip.hidden = true; ctl?.hide?.(); },
    capture: () => ({
      search: st.search, cats: [...st.cats], trends: [...st.trends], sel: st.sel >= 0 ? node(st.sel).id : null,
      cursor: rows[st.cursor]?.id ?? null, cam: cam.cam.W ? { x: cam.cam.x, y: cam.cam.y, k: cam.cam.k } : null, terms: hdr.isOpen(),
    }),
    restore(s) {
      if (!s) return;
      st.search = s.search ?? ""; input.value = st.search;
      st.cats = new Set(s.cats ?? []); st.trends = new Set(s.trends ?? []);
      refilter();
      st.sel = s.sel ? idx(s.sel) : -1;
      st.cursor = s.cursor ? (rowPos.get(idx(s.cursor)) ?? -1) : -1;
      if (s.terms) hdr.update({ open: true });
      pendingCam = s.cam ?? null;
      renderCard(); markList();
      if (laid && cam.cam.W) placeCamera();
      drawMain(); drawOver();
    },
    /** A dive: open the pattern, keeping filters that still show it and clearing them otherwise (`AppModel.open`). */
    applyScope(scope) {
      if (scope?.kind !== "pattern") return "patterns";
      const i = idx(scope.value);
      if (i < 0) return "patterns";
      if (!shown.has(i)) { st.search = ""; input.value = ""; st.cats.clear(); st.trends.clear(); refilter(); }
      st.cursor = rowPos.get(i) ?? -1;
      select(i, { fly: !!cam.cam.W });
      return scope.value;
    },
    selected: () => (st.sel >= 0 ? node(st.sel).id : null),
    command,
    api: {
      whenLaid: () => whenLaid,
      state: () => ({
        search: st.search, cats: [...st.cats], trends: [...st.trends], sel: st.sel >= 0 ? node(st.sel).id : null,
        cursor: st.cursor, cursorId: rows[st.cursor]?.id ?? null, rows: rows.map((n) => n.id), cam: { ...cam.cam },
        neighbours: st.sel >= 0 ? neighbours(g, st.sel).map((j) => node(j).id) : [],
        regionLabels: lastView?.regionLabels ?? [],
      }),
      setFilter(f) {
        st.search = f.search ?? ""; input.value = st.search;
        st.cats = new Set(f.cats ?? []); st.trends = new Set(f.trends ?? []);
        refilter();
      },
      chipCounts() {
        const out = { cats: {}, trends: {} };
        for (const b of tools.querySelectorAll(".fchip")) {
          const [kind, v] = b.dataset.chip.split(":");
          out[kind === "cat" ? "cats" : "trends"][v] = +b.querySelector("b").textContent;
        }
        return out;
      },
      select: selectId,
      /** Shows an association on the open card and lights its whole group on the map, as hovering it does. */
      revealAssoc(id) {
        if (st.sel < 0) return false;
        const k = g.assocOf[st.sel].findIndex((a) => a.id === id);
        if (k < 0) return false;
        if (k >= XREF_SHOWN && !st.xrefAll) { st.xrefAll = true; renderCard(); }
        const x = cardEl.querySelector(`.xref[data-assoc="${CSS.escape(id)}"]`);
        x?.scrollIntoView({ block: "nearest" });
        x?.dispatchEvent(new MouseEvent("mouseenter"));
        return !!x;
      },
      clear: () => { clearFilters(); select(-1); },
      setCursor: (k) => { st.cursor = k; markList(); drawOver(); },
      nodeAt: (id) => { const i = idx(id); if (i < 0) return null; const [x, y] = cam.toS(node(i).x, node(i).y); const r = over.getBoundingClientRect(), z = r.width / over.offsetWidth || 1; return [r.left + x * z, r.top + y * z]; },
      hovered: () => (st.hov >= 0 ? node(st.hov).id : null),
      camera: (x, y, k) => cam.set(x, y, k, false),
      /** Ends a camera move at its final frame. */
      settle: () => cam.stop(),
      graph: () => g,
      layoutKey: (sectionLike) => layoutKey(buildGraph(sectionLike), theme),
      layoutOf: (sectionLike) => { const gg = buildGraph(sectionLike); return computeLayout(gg, theme).positions; },
      openTerms: (on) => hdr.update({ open: on }),
      hoverAt: (cx, cy) => over.dispatchEvent(new PointerEvent("pointermove", { bubbles: true, clientX: cx, clientY: cy, buttons: 0, pointerId: 1 })),
    },
    destroy() {
      ctl?.destroy?.(); unResize(); ptr.destroy(); palette?.removeEventListener("load", repaint); el.remove();
      // A canvas keeps its pixels until the garbage collector reaches it, and a look change
      // makes a new set each time: giving the backing stores up at once keeps that flat.
      for (const c of [main, over, scratch]) { c.width = 0; c.height = 0; }
    },
  };
}
