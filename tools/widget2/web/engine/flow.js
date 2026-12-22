// Flow: where the owner situates. The seven stages as headlines (today's
// numbers, Q1), the week of cycles, the cycle in words, and the first rows
// of the landing chain. The look draws the hero, the track and the chain;
// this file owns the state (range, picked cycle, cursor), the keys, and
// what every click and Return leads to.

import { h, clear, fill, icon } from "./dom.js";
import * as bridge from "./bridge.js";
import * as keys from "./keys.js";
import { placeClear } from "./clear-spot.js";
import * as header from "./pane-header.js";
import * as track from "./cycle-track.js";
import * as card from "./cycle-card.js";
import * as chain from "./chain-model.js";
import { flowMarks, flowIndex, chainRows } from "./select.js";
import { setShown, countDraw } from "./scheduler.js";
import { observeResize } from "./observe.js";

/** The findings a small window lists; a taller one lists as many as fit. */
const CHAIN_MIN = 6;

export function create(root, theme, api) {
  const st = { range: null, rangeText: null, stages: null, picked: null, cursor: -1 };
  // Set when something arrived while the pane was away: an unchanged pane comes back as it was drawn.
  let stale = true;
  let chainShown = CHAIN_MIN;
  let flow = null, meta = null, copy = null, emptyTimer = 0, waitSince = null;
  /** The width the page was last drawn for. */
  let drawnFor = 0;
  const parts = [];

  const el = h("section", { class: "pane pane-flow", data: { id: "flow" }, "aria-label": "Flow" });
  const scroll = h("div", { class: "pane-scroll" });
  const head = h("header", { class: "pane-head" });
  const empty = h("div", { class: "pane-empty", hidden: true });
  const hero = h("div", { class: "flow-hero", data: { group: "stages" }, role: "group", "aria-label": "Stages" });
  const trackEl = h("div", { class: "track", data: { id: "track" } });
  const trackFoot = h("div", { class: "track-foot" });
  const cardEl = h("div", { class: "cycle-card-host" });
  const chainEl = h("div", { class: "chain" });
  /** What the look drew in the chain while the "no findings" line stands in its place. */
  let chainKept = null;
  const chainHead = h("h2", { class: "card-title" });
  const cyclesCard = h("div", { class: "card card-cycles", data: { id: "cycles" } }, h("h2", { class: "card-title" }, "Cycles"), trackEl, trackFoot, cardEl);
  const chainCard = h("div", { class: "card card-chain", data: { id: "chain" } }, chainHead, chainEl);
  const body = h("div", { class: "flow-body" },
    hero,
    h("div", { class: "flow-lower" },
      cyclesCard,
      chainCard));
  scroll.append(head, empty, body);
  el.append(scroll);
  root.append(el);

  const hdr = header.mount(head, "flow", { changed: api.changed });
  const buttons = [];
  const heroPart = theme.flowHero.mount(hero, api);
  const tr = track.mount(trackEl, theme, { ...api, onPick: (id) => pick(id), onRange: (from, to) => setRange(from, to) });
  const cc = card.mount(cardEl, api);
  const ch = chain.mount(chainEl, theme, api);
  const flair = theme.flair?.mount(hero, api);
  parts.push(heroPart, tr, cc, ch, flair);

  const unFit = observeResize("flow", scroll, fitChain);
  const unGroup = keys.setGroup(hero, (e) => {
    const i = buttons.indexOf(document.activeElement);
    if (i < 0) return false;
    if (["ArrowRight", "ArrowDown", "ArrowLeft", "ArrowUp"].includes(e.key)) {
      const d = e.key === "ArrowRight" || e.key === "ArrowDown" ? 1 : -1;
      keys.rove(buttons, Math.max(0, Math.min(buttons.length - 1, i + d)));
      return true;
    }
    if (e.key === "Enter" || e.key === " ") { activateStage(i); return true; }
    return false;
  });

  /** The card of the stage under the pointer or the keyboard opens clear of every stage's figures. */
  const placeCard = (e) => {
    const mark = e.target.closest?.(".stage");
    if (!mark || mark.contains(e.relatedTarget)) return;
    const pop = mark.querySelector(".pop") ?? hero.querySelector(".pop:not(.stage .pop)");
    if (pop) placeClear(pop, mark, buttons, scroll);
  };
  for (const type of ["mouseover", "focusin"]) hero.addEventListener(type, placeCard);

  const stages = () => st.stages || flow?.stages || [];

  function activateStage(i) { const s = stages()[i]; if (s) api.follow({ dive: s.dive }); }

  function ensureButtons() {
    if (buttons.length || !flow) return;
    for (const [i, s] of flow.stages.entries()) {
      const b = h("button", { class: "stage", data: { stage: s.key, id: `stage:${s.key}` }, tabindex: i === 0 ? "0" : "-1",
        on: {
          click: () => activateStage(i),
          mouseenter: () => api.hover(`Open ${paneTitle(stages()[i]?.dive?.pane)}`),
          mouseleave: () => api.hover(""),
        } });
      buttons.push(b);
    }
    heroPart.attach(buttons);
  }

  function paneTitle(id) { return copy?.panes?.[id]?.title ?? id; }

  function render() {
    clearTimeout(emptyTimer);
    // Drawn on show, from the latest data; geometry measured while hidden is zero.
    if (el.hidden) { stale = true; return; }
    stale = false;
    drawnFor = hero.clientWidth;
    if (!flow) { renderEmpty(); return; }
    waitSince = null;
    empty.hidden = true;
    body.hidden = false;
    ensureButtons();
    const ss = stages();
    ss.forEach((s, i) => buttons[i]?.setAttribute("aria-label", `${s.name}: ${s.n} ${s.noun}. Opens ${paneTitle(s.dive.pane)}`));
    heroPart.update(ss, flow, { range: !!st.range });
    flair?.update?.(flow);
    countDraw("flow", "hero");
    tr.update({ flow, picked: st.picked, cursor: st.cursor, range: st.range });
    const marks = flowMarks(flow);
    const shownCycle = marks.find((c) => c.id === st.picked) ?? marks[marks.length - 1] ?? null;
    cc.update(shownCycle, !!st.picked);
    trackFoot.replaceChildren(h("span", { class: "caption" }, flow.caption),
      h("span", { class: "legend" }, Object.entries(theme.legend.flow).map(([k, v]) => h("span", { class: ["lg", `lg-${k}`] }, h("i"), v))));
    renderChain();
    const chips = [];
    if (flow.latest) chips.push({ text: flow.latest.text, title: "The latest cycle", tone: flow.latest.produced ? "ok" : null });
    // What is broken by name, each a way to its pane; one count when nothing is.
    if (meta?.broken?.length) for (const b of meta.broken) chips.push({ text: b.title, title: b.detail, tone: "bad", onClick: () => api.follow({ dive: b.dive }) });
    else if (meta?.verify) chips.push({ text: meta.verify.text, tone: meta.verify.sev === "ok" ? "ok" : "bad" });
    hdr.update({ copy, chips, status: flow.since + (st.range ? ` Showing ${st.rangeText ?? "the range"}. Esc clears the range.` : "") });
    fitChain();
  }

  function renderChain() {
    const rows = chainRows(flow).slice(0, chainShown), total = flow.chainTotal;
    fill(chainHead, "Landing", h("span", { class: "n" }, total > rows.length ? `the first ${rows.length} of ${total} findings` : `${total} ${total === 1 ? "finding" : "findings"}`),
      total > rows.length ? h("button", { class: "linkish all", data: { act: "all-landing" },
        on: { click: () => api.follow({ dive: { pane: "landing", scope: { kind: "none" } } }) } }, icon("landing", 12), `All ${flow.chainTotal} in Landing`) : null);
    // The look's own rows come back before it draws: it may not know they were taken out for the "no findings" line.
    if (rows.length && chainKept) { chainEl.replaceChildren(...chainKept); chainKept = null; }
    ch.update(rows);
    if (!rows.length) { chainKept ??= [...chainEl.childNodes]; chainEl.replaceChildren(h("div", { class: "muted" }, "no named findings yet")); }
  }

  /** List as many findings as the window has room for, so a tall one is not half empty. */
  function fitChain() {
    if (el.hidden || !flow || body.hidden) return;
    const most = chainRows(flow).length;
    if (most <= CHAIN_MIN) return;
    const set = (n) => { if (n !== chainShown) { chainShown = n; renderChain(); } };
    const spill = () => scroll.scrollHeight - scroll.clientHeight;
    const rowHeight = chainEl.offsetHeight / Math.min(chainShown, most);
    if (!rowHeight) return;
    // The card the rows push down is the chain's own, or the cycles when a look stacks them under it.
    const box = chainCard.getBoundingClientRect(), under = cyclesCard.getBoundingClientRect();
    const bottom = scroll.scrollTop + (under.top >= box.bottom ? under.bottom : box.bottom);
    const room = scroll.getBoundingClientRect().bottom - parseFloat(getComputedStyle(scroll).paddingBottom) - bottom;
    set(Math.max(CHAIN_MIN, Math.min(most, chainShown + Math.floor(room / rowHeight))));
    // The two heights are rounded apart by a pixel when the page is zoomed, so one pixel over is a fit.
    while (chainShown > CHAIN_MIN && spill() > 2) set(chainShown - 1);
  }

  function renderEmpty() {
    body.hidden = true;
    const rd = meta?.reading;
    hdr.update({ copy, chips: [], status: "" });
    clear(empty);
    if (rd?.state === "failed") {
      empty.hidden = false;
      empty.append(h("div", { class: "empty-failed", data: { st: "failed" } }, h("b", {}, rd.why),
        h("button", { class: "btn", on: { click: () => bridge.post("refresh") } }, icon("cycle", 13), "Try again")));
    } else if (rd?.state === "unavailable") {
      empty.hidden = false;
      empty.append(h("div", { class: "empty-absent", data: { st: "unavailable" } }, h("b", {}, rd.why), h("span", {}, "Install i-dream, then reopen this window")));
    } else {
      // Nothing for the first second of waiting (the read takes about 0.15 s), counted
      // from when the wait began, so a re-render does not restart it.
      waitSince ??= performance.now();
      const skeleton = () => {
        empty.hidden = false;
        empty.replaceChildren(h("div", { class: "skeleton", data: { st: "loading" } },
          h("div", { class: "sk sk-hero" }), h("div", { class: "sk-row" }, h("div", { class: "sk sk-card" }), h("div", { class: "sk sk-card" })),
          h("div", { class: "busy" }, h("i", { class: "busy-dot" }), "Reading status")));
      };
      const left = 1000 - (performance.now() - waitSince);
      if (left <= 0) skeleton(); else { empty.hidden = true; emptyTimer = setTimeout(skeleton, left); }
    }
  }

  async function setRange(from, to) {
    st.range = { from, to };
    const r = await bridge.post("setFlowRange", { from, to });
    if (r && r.stages) { st.stages = r.stages; st.rangeText = r.rangeText; }
    render();
    api.changed();
    return r;
  }

  function clearAll() {
    st.range = null; st.rangeText = null; st.stages = null; st.picked = null; st.cursor = -1;
    render();
    api.changed();
  }

  function pick(id) {
    st.picked = id;
    st.cursor = flowIndex(flow, id);
    render();
    api.changed();
  }

  function move(d) {
    const marks = flowMarks(flow);
    if (!marks.length) return;
    st.cursor = st.cursor < 0 ? (d > 0 ? 0 : marks.length - 1) : Math.max(0, Math.min(marks.length - 1, st.cursor + d));
    st.picked = marks[st.cursor].id;
    render();
    api.changed();
  }

  function enter() {
    const c = flowMarks(flow)[st.cursor];
    if (!c) return;
    st.picked = c.id;
    render();
    api.changed();
    if (c.dive) api.follow({ dive: c.dive });
  }

  const paneKeys = {
    j: () => move(1),
    k: () => move(-1),
    Enter: () => enter(),
    Escape: () => clearAll(),
  };

  return {
    el,
    setData(next) {
      if ("flow" in next) {
        flow = next.flow;
        // A new record re-counts a picked range from Swift.
        if (flow && st.range) bridge.post("setFlowRange", st.range).then((r) => { if (r?.stages) { st.stages = r.stages; st.rangeText = r.rangeText; render(); } });
      }
      if ("meta" in next) meta = next.meta;
      if ("copy" in next) copy = next.copy;
      render();
    },
    show() { el.hidden = false; setShown("flow", true); keys.setPaneKeys(paneKeys);
      // A size or window change while another page was open left this one drawn for the old width.
      if (stale || drawnFor !== hero.clientWidth) render(); },
    hide() { el.hidden = true; if (!flow) stale = true; setShown("flow", false); clearTimeout(emptyTimer); },
    capture: () => ({ range: st.range, picked: st.picked, cursor: st.cursor, terms: hdr.isOpen() }),
    restore(s) {
      if (!s) return;
      st.picked = s.picked ?? null;
      st.cursor = s.cursor ?? -1;
      if (s.terms) hdr.update({ open: true });
      if (s.range) setRange(s.range.from, s.range.to); else { st.range = null; st.stages = null; render(); }
    },
    applyScope: () => "flow",
    selected: () => st.picked,
    api: {
      setRange, clear: clearAll, pick, move, enter,
      state: () => ({ ...st, headlines: buttons.map((b) => b.querySelector("[data-role=headline]")?.textContent ?? null) }),
      focusStages: () => keys.rove(buttons, 0),
      focusChain: () => ch.focusFirst(),
      openTerms: (on) => hdr.update({ open: on }),
    },
    destroy() { unGroup(); unFit(); clearTimeout(emptyTimer); parts.forEach((p) => p?.destroy?.()); el.remove(); },
  };
}
