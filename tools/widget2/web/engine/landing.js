// Landing: where every named finding went, and what moved on its slug since.
// The chain is the focal thing (the look draws it: threads and pigeonholes);
// the effects register below it counts atone events per slug, and a row opens
// to what the reader named about it. The engine owns the state (search, group
// filters, the cursor, the open row), the keys and the counts.

import { h, clear, fill, icon, mistakeName } from "./dom.js";
import * as bridge from "./bridge.js";
import * as keys from "./keys.js";
import { followPointer } from "./one-light.js";
import * as header from "./pane-header.js";
import * as chain from "./chain-model.js";
import { landingEffects, landingChipCounts, effectScale } from "./select.js";
import { setShown, countDraw } from "./scheduler.js";
import { filterChip, highlightChip } from "./components/chip.js";
import { effectMeter } from "./components/effect-meter.js";
import { idChip } from "./components/id-chip.js";
import { openInClaude } from "./components/open-in-claude.js";
import { tableHead, tableCells } from "./components/table.js";

/** The register's columns; each header's tooltip is today's. */
const COLUMNS = [
  { key: "slug", label: "Mistake", title: "One kind of mistake" },
  { key: "weeks", label: "Week before · this week", title: "Times recorded, the week before and this week" },
  { key: "move", label: "Move", title: "Change from the week before to this week" },
  { key: "total", label: "Total", title: "Times recorded in all" },
  { key: "last", label: "Last", title: "Time since the last one" },
  { key: "credit", label: "Credited to", title: "The fix that explains the move" },
];
const NONE = "–";
/** A group's chip where the group's own name is shorthand; the rest read as they are. */
const GROUP_TEXT = { credited: "after a fix", unattributed: "no fix behind it", "gate candidate": "needs a hook" };
const rowId = (slug) => `slug:${slug}`;

export function create(root, theme, api) {
  const st = { search: "", groups: new Set(), cursor: 0, focus: null };
  // Set when something arrived while the pane was away: an unchanged pane comes back as it was drawn.
  let stale = true;
  let sec = null, copy = null, meta = null, rows = [], waitSince = null, waitTimer = 0, mini = null;

  const el = h("section", { class: "pane pane-landing", data: { id: "landing" }, "aria-label": "Landing", hidden: true });
  const scroll = h("div", { class: "pane-scroll" });
  const head = h("header", { class: "pane-head" });
  const empty = h("div", { class: "pane-empty", hidden: true });
  const fx = h("div", { class: "ln-fx" });
  const line = h("p", { class: "ln-line" });
  const high = h("div", { class: "ln-high" });
  const filedEl = h("p", { class: "ln-filed" });
  const input = h("input", { id: "ln-q", type: "search", placeholder: "search mistakes", autocomplete: "off", spellcheck: "false", "aria-label": "Search mistakes" });
  const chipsEl = h("div", { class: "ln-chips" });
  const tools = h("div", { class: "ln-tools" },
    h("label", { class: "ln-search" }, icon("search", 13), input, h("kbd", { title: "Focus search (/)" }, "/")), chipsEl);
  const chainHead = h("h2", { class: "card-title" });
  const chainEl = h("div", { class: "chain" });
  const chainCard = h("div", { class: "card card-chain ln-chain", data: { id: "landing-chain" } }, chainHead, chainEl);
  const book = h("div", { class: "ln-book", role: "table", "aria-label": "Effects" });
  const body = h("div", { class: "ln-body" }, fx, line, high, filedEl, chainCard, tools, book);
  scroll.append(head, empty, body);
  el.append(scroll);
  root.append(el);

  const hdr = header.mount(head, "landing", { changed: api.changed });
  const ch = chain.mount(chainEl, theme, api);
  input.addEventListener("input", () => { st.search = input.value; st.cursor = 0; render(); api.changed(); });

  const filter = () => ({ search: st.search, groups: st.groups });

  function toggleSet(set, v) { set.has(v) ? set.delete(v) : set.add(v); st.cursor = 0; render(); api.changed(); }

  function clearFilters() {
    st.search = ""; input.value = ""; st.groups = new Set(); st.cursor = 0; st.focus = null;
    render();
    api.changed();
  }

  function render() {
    // Drawn on show, from the latest data.
    if (el.hidden) { stale = true; return; }
    stale = false;
    if (!sec) { renderEmpty(); return; }
    clearTimeout(waitTimer);
    waitSince = null;
    empty.hidden = true;
    body.hidden = false;
    rows = landingEffects(sec, filter());
    st.cursor = Math.max(0, Math.min(st.cursor, rows.length - 1));
    hdr.update({ copy, chips: [], status: "" });
    fill(fx, sec.effect ? effectMeter(sec.effect, sec.weeks) : null);
    line.textContent = sec.interventions;
    renderHighlights();
    filedEl.textContent = sec.filedLine ?? "";
    filedEl.hidden = !sec.filedLine;
    fill(chainHead, "Where every finding went", h("span", { class: "n" }, `${sec.chain.length} ${sec.chain.length === 1 ? "finding" : "findings"}`));
    ch.update(sec.chain);
    if (!sec.chain.length) chainEl.replaceChildren(h("div", { class: "muted" }, "no named findings yet"));
    renderTools();
    renderBook();
    countDraw("landing", "table");
  }

  function stat(n, noun) { return h("span", { class: "stat" }, h("b", {}, String(n)), noun); }

  function renderHighlights() {
    const gateOnly = st.groups.size === 1 && st.groups.has("gate candidate");
    fill(high,
      stat(sec.armed, "hooks on from your answers"),
      stat(sec.filed, "proposals filed from your answers"),
      sec.awaitingURL
        ? highlightChip({ act: "awaiting-page", text: "waiting on you, open the page", count: sec.awaiting, tone: "warn", title: "Open the decision page",
          onClick: () => bridge.post("openURL", { url: sec.awaitingURL }) })
        : stat(sec.awaiting, sec.awaiting === 1 ? "finding waiting on you" : "findings waiting on you"),
      highlightChip({ act: "gate-candidates", text: "need a hook", count: sec.gates, on: gateOnly, tone: sec.gates ? "warn" : null,
        title: "Only mistakes that need a hook",
        onClick: () => { st.groups = gateOnly ? new Set() : new Set(["gate candidate"]); st.cursor = 0; render(); api.changed(); } }));
  }

  function renderTools() {
    const n = landingChipCounts(sec, filter());
    const any = st.groups.size || st.search;
    fill(chipsEl,
      h("span", { class: "fgroup", role: "group", "aria-label": "Group" }, sec.groups.map((g) => filterChip({
        group: "group", value: g.replace(/ /g, "-"), label: GROUP_TEXT[g] ?? g, count: n[g], on: st.groups.has(g), onClick: () => toggleSet(st.groups, g),
      })), any ? h("button", { class: "linkish clear", data: { act: "clear" }, on: { click: clearFilters } }, icon("close", 11), "clear") : null));
  }

  function renderBook() {
    mini?.destroy();
    mini = null;
    const scale = effectScale(rows);
    fill(book,
      h("div", { class: "ln-cap" }, h("span", { class: "ln-title" }, "Every mistake"),
        h("span", { class: "n" }, rows.length === sec.effects.length ? `${rows.length} kinds` : `${rows.length} of ${sec.effects.length} kinds`)),
      tableHead(COLUMNS),
      h("div", { class: "ln-rows", role: "rowgroup" }, rows.map((e, i) => entry(e, i, scale))),
      rows.length ? null : h("div", { class: "empty-line ln-empty" }, "No mistake matches these filters"));
  }

  function bar(n, scale, cls) {
    return h("span", { class: ["ln-bar", cls], style: { "--f": Math.max(1 / 30, n / scale).toFixed(3) } });
  }

  function entry(e, i, scale) {
    const open = st.focus === e.slug;
    const tone = e.delta > 0 ? "up" : e.delta < 0 ? (e.credited ? "down" : "down-unc") : "flat";
    const row = h("button", {
      class: ["ln-row", `mv-${tone}`, i === st.cursor && "cursor", open && "open"], role: "row", "aria-expanded": String(open), data: { i: String(i) },
      on: {
        click: () => { st.cursor = i; st.focus = open ? null : e.slug; render(); if (st.focus) reveal(e.slug); api.changed(); },
        mouseenter: () => api.hover(open ? "Close it" : "Open what the reader said about it"),
        mouseleave: () => api.hover(""),
      },
    }, tableCells(COLUMNS, {
      slug: [e.gate ? h("span", { class: "ln-gate", title: "Needs a hook", "aria-label": "Needs a hook" }, icon("gates", 12)) : null,
        h("span", { class: "ln-slug" }, mistakeName(e.slug))],
      weeks: [bar(e.prior7, scale, "prior"), h("span", { class: "ln-n prior" }, String(e.prior7)), bar(e.last7, scale, "last"), h("span", { class: "ln-n" }, String(e.last7))],
      move: h("span", { class: "ln-move" }, e.move),
      total: h("span", { class: "ln-n" }, String(e.total)),
      last: h("span", { class: "ln-age", title: e.lastTip ?? null }, e.last ?? NONE),
      credit: h("span", { class: ["ln-credit", !e.credited && "unc"] }, e.credit),
    }));
    return h("div", { class: ["ln-entry", open && "open"], data: { id: rowId(e.slug) } }, row, open ? detail(e) : null);
  }

  function detail(e) {
    const chainHost = h("div", { class: "chain ln-mini" });
    if (e.chain) {
      mini = chain.mount(chainHost, theme, api);
      mini.update([e.chain]);
    }
    return h("div", { class: "ln-detail", data: { detail: e.slug } },
      h("p", { class: "ln-sum" }, e.summary),
      e.gate ? h("p", { class: "ln-gate-line" }, "Past 20 times, a mistake needs a hook, not more text") : null,
      e.named ? [h("p", { class: "ln-named" }, e.named), chainHost]
        : h("p", { class: "ln-unnamed" }, "The reader has not named it, so no fix can be credited"),
      h("div", { class: "ln-foot" }, idChip(e.slug, { label: "id" })),
      openInClaude("slug", e.slug));
  }

  function renderEmpty() {
    body.hidden = true;
    hdr.update({ copy, chips: [], status: "" });
    const rd = meta?.reading;
    clear(empty);
    if (rd?.state === "failed") {
      empty.hidden = false;
      empty.append(h("div", { class: "empty-failed", data: { st: "failed" } }, h("b", {}, rd.why),
        h("button", { class: "btn", on: { click: () => bridge.post("refresh") } }, icon("cycle", 13), "Try again")));
    } else if (rd?.state === "unavailable") {
      empty.hidden = false;
      empty.append(h("div", { class: "empty-absent", data: { st: "unavailable" } }, h("b", {}, rd.why), h("span", {}, "Install i-dream, then reopen this window")));
    } else {
      waitSince ??= performance.now();
      const show = () => { empty.hidden = false; empty.replaceChildren(h("div", { class: "busy", data: { st: "loading" } }, h("i", { class: "busy-dot" }), "Reading status")); };
      const left = 1000 - (performance.now() - waitSince);
      clearTimeout(waitTimer);
      if (left <= 0) show(); else { empty.hidden = true; waitTimer = setTimeout(show, left); }
    }
  }

  const reveal = (slug) => book.querySelector(`[data-id="${CSS.escape(rowId(slug))}"]`)?.scrollIntoView({ block: "nearest" });

  followPointer(book, ".ln-row", "cursor", (i) => { st.cursor = i; });

  function move(d) {
    if (!rows.length) return;
    st.cursor = Math.max(0, Math.min(rows.length - 1, st.cursor + d));
    book.querySelector(".ln-row.cursor")?.classList.remove("cursor");
    const row = book.querySelector(`.ln-row[data-i="${st.cursor}"]`);
    row?.classList.add("cursor");
    row?.scrollIntoView({ block: "nearest" });
    api.changed();
  }

  function enter() {
    // Return opens the cursor row (today's key map sets it, it does not toggle).
    const e = rows[st.cursor];
    if (!e) return;
    st.focus = e.slug;
    render();
    reveal(e.slug);
    api.changed();
  }

  function escape() {
    if (st.focus) { st.focus = null; render(); api.changed(); return; }
    clearFilters();
  }

  /** A dive: `.slug` clears the filters and opens that slug's row; `.landingGroup` shows one group (`AppModel.open`). */
  function applyScope(scope) {
    if (!sec) return "landing";
    if (scope?.kind === "slug") {
      st.search = ""; input.value = ""; st.groups = new Set(); st.focus = scope.value;
      rows = landingEffects(sec, filter());
      st.cursor = Math.max(0, rows.findIndex((e) => e.slug === scope.value));
      render();
      reveal(scope.value);
      return rowId(scope.value);
    }
    if (scope?.kind === "landingGroup") {
      st.search = ""; input.value = ""; st.groups = new Set([scope.value]); st.focus = null; st.cursor = 0;
      render();
      // The register is what the group filters: bring it into view.
      book.scrollIntoView({ block: "start" });
      return rows[0] ? rowId(rows[0].slug) : "landing";
    }
    return "landing";
  }

  const paneKeys = {
    j: () => move(1),
    k: () => move(-1),
    Enter: () => enter(),
    Escape: () => escape(),
    "/": () => { input.focus(); input.select(); },
    f: () => toggleSet(st.groups, "worsening"),
  };

  return {
    el,
    setData(next) {
      if ("copy" in next) copy = next.copy;
      if ("meta" in next) meta = next.meta;
      if ("landing" in next) sec = next.landing;
      render();
    },
    show() { el.hidden = false; setShown("landing", true); keys.setPaneKeys(paneKeys); if (stale) render(); },
    hide() { el.hidden = true; if (!sec) stale = true; setShown("landing", false); clearTimeout(waitTimer); api.hover(""); },
    capture: () => ({
      search: st.search, groups: [...st.groups], cursor: rows[st.cursor]?.slug ?? null, focus: st.focus, terms: hdr.isOpen(), scroll: scroll.scrollTop,
    }),
    restore(s) {
      if (!s) return;
      st.search = s.search ?? ""; input.value = st.search;
      st.groups = new Set(s.groups ?? []);
      st.focus = s.focus ?? null;
      if (s.terms) hdr.update({ open: true });
      if (sec) rows = landingEffects(sec, filter());
      st.cursor = Math.max(0, rows.findIndex((e) => e.slug === s.cursor));
      render();
      if (s.scroll) scroll.scrollTop = s.scroll;
    },
    applyScope,
    selected: () => st.focus,
    api: {
      state: () => ({
        search: st.search, groups: [...st.groups].sort(), cursor: st.cursor, cursorId: rows[st.cursor]?.slug ?? null,
        focus: st.focus, rows: rows.map((e) => e.slug),
      }),
      setFilter(f) { st.search = f.search ?? ""; input.value = st.search; st.groups = new Set(f.groups ?? []); render(); },
      /** The counts the group chips show, read back from the page. */
      chipCounts() {
        const out = {};
        for (const b of chipsEl.querySelectorAll(".fchip")) out[b.dataset.chip.split(":")[1].replace(/-/g, " ")] = +b.querySelector("b").textContent;
        return out;
      },
      clear: () => { st.focus = null; clearFilters(); },
      focus: (slug) => { st.focus = slug; render(); reveal(slug); },
      setCursor: (k) => { st.cursor = k; render(); },
      openTerms: (on) => hdr.update({ open: on }),
      focusChain: () => ch.focusFirst(),
      scrollTo: (where) => { if (where === "book") book.scrollIntoView({ block: "start" }); },
    },
    destroy() { clearTimeout(waitTimer); mini?.destroy(); ch.destroy(); el.remove(); },
  };
}
