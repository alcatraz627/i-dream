// Reader: what the weekly reader named, one card per finding. The cards are
// the focal thing; the run chips above pick the week, the stats say what the
// run did, and a card opens to its evidence, its proposed change and where it
// leads. The engine owns the state (run, search, kind and domain filters, the
// cursor, the open card), the keys and the counts; the look shapes it.

import { h, clear, fill, icon } from "./dom.js";
import * as bridge from "./bridge.js";
import * as keys from "./keys.js";
import { followPointer } from "./one-light.js";
import * as header from "./pane-header.js";
import { readerCards, readerChipCounts, readerChipValues, readerWeek, unnamedClusters } from "./select.js";
import { setShown, countDraw } from "./scheduler.js";
import { filterChip, highlightChip } from "./components/chip.js";
import { idChip } from "./components/id-chip.js";
import { openInClaude } from "./components/open-in-claude.js";

/** A finding's kind as a card and its filter say it: Swift's words, by the kind the reader wrote. */
let kindWords = {};
const kindText = (k) => kindWords[k] ?? k.replace(/-/g, " ");
const cardId = (cluster) => `cluster:${cluster}`;

export function create(root, theme, api) {
  const st = { run: null, search: "", kinds: new Set(), domains: new Set(), cursor: 0, expanded: null };
  // Set when something arrived while the pane was away: an unchanged pane comes back as it was drawn.
  let stale = true;
  let sec = null, copy = null, meta = null, cards = [], waitSince = null, waitTimer = 0;

  const el = h("section", { class: "pane pane-reader", data: { id: "reader" }, "aria-label": "Reader", hidden: true });
  const scroll = h("div", { class: "pane-scroll" });
  const head = h("header", { class: "pane-head" });
  const empty = h("div", { class: "pane-empty", hidden: true });
  const runsEl = h("div", { class: "rd-runs", role: "group", "aria-label": "Weekly runs" });
  const high = h("div", { class: "rd-high" });
  const input = h("input", { id: "rd-q", type: "search", placeholder: "title, reason, join key", autocomplete: "off",
    spellcheck: "false", "aria-label": "Search findings" });
  const chipsEl = h("div", { class: "rd-chips" });
  const tools = h("div", { class: "rd-tools" },
    h("label", { class: "rd-search" }, icon("search", 13), input, h("kbd", { title: "Focus search (/)" }, "/")), chipsEl);
  const grid = h("div", { class: "rd-grid", role: "list", "aria-label": "Findings" });
  const after = h("div", { class: "rd-after" });
  const body = h("div", { class: "rd-body" }, runsEl, high, tools, grid, after);
  scroll.append(head, empty, body);
  el.append(scroll);
  root.append(el);

  const hdr = header.mount(head, "reader", { changed: api.changed });
  input.addEventListener("input", () => { st.search = input.value; st.cursor = 0; render(); api.changed(); });

  const filter = () => ({ run: st.run, search: st.search, kinds: st.kinds, domains: st.domains });
  const run = () => sec?.runs.find((r) => r.week === readerWeek(sec, filter())) ?? null;

  function toggleSet(set, v) { set.has(v) ? set.delete(v) : set.add(v); st.cursor = 0; render(); api.changed(); }

  function clearFilters() {
    st.search = ""; input.value = ""; st.kinds = new Set(); st.domains = new Set(); st.cursor = 0;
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
    cards = readerCards(sec, filter());
    st.cursor = Math.max(0, Math.min(st.cursor, cards.length - 1));
    hdr.update({ copy, chips: [], status: "" });
    renderRuns();
    renderHighlights();
    renderTools();
    renderCards();
    renderAfter();
    countDraw("reader", "cards");
  }

  function renderRuns() {
    const week = readerWeek(sec, filter());
    fill(runsEl,
      h("span", { class: "rd-runs-label", title: "Weekly runs", "aria-label": "Weekly runs" }, icon("cycle", 12)),
      sec.runs.map((r) => h("button", {
        class: ["rd-run", r.week === week && "on"], "aria-pressed": String(r.week === week), data: { id: `run:${r.week}`, run: r.week },
        // The run's date rides in the tooltip, so every week fits on one line.
        title: `Show the ${r.week} run (${r.when})`, "aria-label": r.chip, on: { click: () => setRun(r.week) },
      }, r.short)),
      sec.recon ? h("span", { class: "rd-recon" }, sec.recon) : null);
  }

  function setRun(week) {
    st.run = week === sec.latest ? null : week; st.cursor = 0; st.expanded = null;
    render();
    api.changed();
  }

  function stat(n, noun, title) { return h("span", { class: "stat", title: title ?? null }, h("b", {}, String(n)), noun); }

  function renderHighlights() {
    const r = run();
    if (!r) { clear(high); return; }
    fill(high,
      stat(r.forwarded, "clusters read"),
      stat(r.named, r.named === 1 ? "finding" : "findings"),
      r.awaiting > 0 && r.pageURL
        ? highlightChip({ act: "awaiting-page", text: "waiting on you, open the page", count: r.awaiting, tone: "warn", title: "Open the decision page",
          onClick: () => bridge.post("openURL", { url: r.pageURL }) })
        : stat(r.awaiting, "waiting on you"),
      stat(r.noise.length, "set aside as noise"));
  }

  function renderTools() {
    const v = readerChipValues(sec, filter());
    const n = readerChipCounts(sec, filter());
    const any = st.kinds.size || st.domains.size || st.search;
    // Only the chips re-render; the field stays, so typing keeps its focus and caret.
    fill(chipsEl,
      h("span", { class: "fgroup", role: "group", "aria-label": "Kind" }, v.kinds.map((k) => filterChip({
        group: "kind", value: k, label: kindText(k), count: n.kinds[k], on: st.kinds.has(k), mark: h("i", { class: ["rd-mark", `k-${k}`] }),
        onClick: () => toggleSet(st.kinds, k),
      }))),
      h("span", { class: "fgroup", role: "group", "aria-label": "Domain" }, v.domains.map((d) => filterChip({
        group: "domain", value: d, label: d, count: n.domains[d], on: st.domains.has(d), onClick: () => toggleSet(st.domains, d),
      })), any ? h("button", { class: "linkish clear", data: { act: "clear" }, on: { click: clearFilters } }, icon("close", 11), "clear") : null));
  }

  function renderCards() {
    const r = run();
    fill(grid,
      cards.length ? cards.map(card)
        : h("div", { class: "empty-line rd-empty" }, r ? `No finding in ${r.week} matches these filters.` : "No weekly run yet."));
  }

  function stampFor(c) {
    if (!c.landing) return null;
    return h("span", { class: ["rd-stamp", `tone-${c.landing.tone}`], title: c.awaiting ? "Waiting on your answer" : "Where your answer took it" }, c.landing.word);
  }

  function card(c, i) {
    const open = st.expanded === c.cluster;
    const face = h("button", {
      class: "rd-face", "aria-expanded": String(open), data: { i: String(i) },
      on: {
        click: () => { st.cursor = i; toggle(c.cluster); },
        mouseenter: () => api.hover(open ? "Close it" : "Open its evidence"),
        mouseleave: () => api.hover(""),
      },
    },
    h("span", { class: "rd-top" }, h("i", { class: ["rd-mark", `k-${c.kind}`] }), h("span", { class: "rd-kind" }, kindText(c.kind)), stampFor(c)),
    h("span", { class: "rd-title" }, c.title),
    h("span", { class: "rd-why" }, c.why),
    h("span", { class: "rd-evn" }, `${c.evidence.length} evidence ${c.evidence.length === 1 ? "row" : "rows"}${c.key ? ` · about ${c.keyText ?? c.key}` : ""}`));
    return h("article", { class: ["rd-card", i === st.cursor && "cursor", open && "open", `k-${c.kind}`], role: "listitem", data: { id: cardId(c.cluster) } },
      face, open ? detail(c) : null,
      h("div", { class: "rd-foot" },
        c.awaiting && c.pageURL ? h("button", { class: "linkish rd-rule", data: { act: "rule-on-it" }, title: "Open the decision page",
          on: { click: () => bridge.post("openURL", { url: c.pageURL }) } }, icon("external", 12), "Rule on it") : null,
        c.effect ? h("button", { class: "linkish", data: { act: "its-effect" }, title: "How often it has come up since, in Landing",
          on: { click: () => api.follow({ dive: { pane: "landing", scope: { kind: "slug", value: c.key } } }) } }, icon("landing", 12), "Its effect") : null,
        open ? idChip(c.cluster, { label: "id" }) : null));
  }

  function detail(c) {
    return h("div", { class: "rd-detail", data: { detail: c.cluster } },
      h("h3", { class: "rd-h" }, "evidence"),
      h("ul", { class: "rd-ev" }, c.evidence.map((e) => h("li", { class: ["rd-ev-row", !e.text && "missing"] },
        h("span", { class: "rd-ev-domain" }, e.domain),
        h("span", { class: "rd-ev-text" }, e.text ?? "(not in the evidence rows this read carries)"),
        h("span", { class: "rd-ev-meta" }, idChip(e.id), h("span", {}, e.meta))))),
      c.joinLine ? h("p", { class: "rd-join" }, c.joinLine) : null,
      c.change ? [h("h3", { class: "rd-h" }, "proposed change"), h("p", { class: "rd-change" }, c.change)] : null,
      openInClaude("finding", c.cluster));
  }

  function renderAfter() {
    const r = run();
    const rest = unnamedClusters(sec, filter());
    fill(after,
      r?.note ? h("div", { class: "card rd-note" }, h("h3", { class: "rd-h" }, "how the review went"), h("p", {}, r.note)) : null,
      r?.noise.length ? h("details", { class: "rd-fold", data: { fold: "noise" } },
        h("summary", {}, `${r.noise.length} ${r.noise.length === 1 ? "cluster" : "clusters"} set aside as noise`),
        r.noise.map((n) => h("div", { class: "rd-fold-row" }, h("b", {}, n.title), h("span", {}, n.why)))) : null,
      rest.length ? h("details", { class: "rd-fold", data: { fold: "unnamed" } },
        h("summary", {}, `${rest.length} more ${rest.length === 1 ? "cluster" : "clusters"} from the daily recon`),
        rest.map((c) => h("div", { class: "rd-fold-row" }, h("b", {}, c.summary), h("span", {}, c.meta)))) : null);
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
      // Nothing for the first second of waiting, then a line that says what is happening.
      waitSince ??= performance.now();
      const show = () => { empty.hidden = false; empty.replaceChildren(h("div", { class: "busy", data: { st: "loading" } }, h("i", { class: "busy-dot" }), "Reading status")); };
      const left = 1000 - (performance.now() - waitSince);
      clearTimeout(waitTimer);
      if (left <= 0) show(); else { empty.hidden = true; waitTimer = setTimeout(show, left); }
    }
  }

  followPointer(grid, ".rd-face", "cursor", (i) => { st.cursor = i; }, ".rd-card");

  // ---- the open card and the cursor ----
  const cardEl = (cluster) => grid.querySelector(`[data-id="${CSS.escape(cardId(cluster))}"]`);
  const reveal = (cluster) => cardEl(cluster)?.scrollIntoView({ block: "nearest" });

  function toggle(cluster) {
    st.expanded = st.expanded === cluster ? null : cluster;
    render();
    if (st.expanded) reveal(st.expanded);
    api.changed();
  }

  function move(d) {
    if (!cards.length) return;
    st.cursor = Math.max(0, Math.min(cards.length - 1, st.cursor + d));
    render();
    grid.querySelector(".rd-card.cursor")?.scrollIntoView({ block: "nearest" });
    api.changed();
  }

  function escape() {
    // An open card closes first; then every filter clears and the latest run shows. Esc never leaves the pane.
    if (st.expanded) { st.expanded = null; render(); api.changed(); return; }
    st.run = null;
    clearFilters();
  }

  /** A dive: `.run` shows that week, unfiltered; `.cluster` shows its finding's week with the card open (`AppModel.open`). */
  function applyScope(scope) {
    if (!sec) return "reader";
    if (scope?.kind === "run" || scope?.kind === "cluster") {
      st.search = ""; input.value = ""; st.kinds = new Set(); st.domains = new Set(); st.expanded = null; st.cursor = 0;
      st.run = scope.kind === "run" ? (scope.value || null) : null;
      if (scope.kind === "cluster") {
        const f = sec.findings.find((x) => x.cluster === scope.value);
        st.run = f ? f.week : null;
        st.expanded = scope.value;
      }
      if (st.run === sec.latest) st.run = null;
      cards = readerCards(sec, filter());
      if (scope.kind === "cluster") st.cursor = Math.max(0, cards.findIndex((c) => c.cluster === scope.value));
      render();
      if (scope.kind === "cluster") { reveal(scope.value); return cardId(scope.value); }
      scroll.scrollTop = 0;
      return `run:${readerWeek(sec, filter())}`;
    }
    return "reader";
  }

  const paneKeys = {
    j: () => move(1),
    k: () => move(-1),
    Enter: () => { const c = cards[st.cursor]; if (c) toggle(c.cluster); },
    Escape: () => escape(),
    "/": () => { input.focus(); input.select(); },
    f: () => toggleSet(st.kinds, "structural-need"),
  };

  return {
    el,
    setData(next) {
      if ("copy" in next) copy = next.copy;
      if ("meta" in next) meta = next.meta;
      if ("reader" in next) { sec = next.reader; kindWords = sec?.kindWords ?? {}; }
      render();
    },
    show() { el.hidden = false; setShown("reader", true); keys.setPaneKeys(paneKeys); if (stale) render(); },
    hide() { el.hidden = true; if (!sec) stale = true; setShown("reader", false); clearTimeout(waitTimer); api.hover(""); },
    capture: () => ({
      run: st.run, search: st.search, kinds: [...st.kinds], domains: [...st.domains], cursor: cards[st.cursor]?.cluster ?? null,
      expanded: st.expanded, terms: hdr.isOpen(), scroll: scroll.scrollTop,
    }),
    restore(s) {
      if (!s) return;
      st.run = s.run ?? null;
      st.search = s.search ?? ""; input.value = st.search;
      st.kinds = new Set(s.kinds ?? []); st.domains = new Set(s.domains ?? []);
      st.expanded = s.expanded ?? null;
      if (s.terms) hdr.update({ open: true });
      if (sec) cards = readerCards(sec, filter());
      st.cursor = Math.max(0, cards.findIndex((c) => c.cluster === s.cursor));
      render();
      if (s.scroll) scroll.scrollTop = s.scroll;
    },
    applyScope,
    selected: () => st.expanded,
    api: {
      state: () => ({
        run: readerWeek(sec, filter()), search: st.search, kinds: [...st.kinds].sort(), domains: [...st.domains].sort(), cursor: st.cursor,
        cursorId: cards[st.cursor]?.cluster ?? null, expanded: st.expanded, rows: cards.map((c) => c.id),
      }),
      setFilter(f) {
        st.run = f.run ?? null;
        st.search = f.search ?? ""; input.value = st.search;
        st.kinds = new Set(f.kinds ?? []); st.domains = new Set(f.domains ?? []);
        render();
      },
      /** The counts the chips show, read back from the page. */
      chipCounts() {
        const out = { kinds: {}, domains: {} };
        for (const b of chipsEl.querySelectorAll(".fchip")) {
          const [g, ...v] = b.dataset.chip.split(":");
          out[g === "kind" ? "kinds" : "domains"][v.join(":")] = +b.querySelector("b").textContent;
        }
        return out;
      },
      clear: () => { st.expanded = null; st.run = null; clearFilters(); },
      expand: (cluster) => { if (st.expanded !== cluster) toggle(cluster); },
      setCursor: (k) => { st.cursor = k; render(); },
      openTerms: (on) => hdr.update({ open: on }),
      openFolds: () => after.querySelectorAll("details").forEach((d) => { d.open = true; }),
    },
    destroy() { clearTimeout(waitTimer); el.remove(); },
  };
}
