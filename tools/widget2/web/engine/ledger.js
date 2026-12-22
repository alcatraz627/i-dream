// Ledger: every input stream, when it last wrote and when it was last read.
// The register of sources is the focal thing; the highlights above it say
// what is wrong at a glance, and a row opens to its detail. The engine owns
// the state (search, health and kind filters, the cursor, the open row), the
// keys and the counts; the look shapes it through its skin.

import { h, clear, fill, icon } from "./dom.js";
import * as bridge from "./bridge.js";
import * as keys from "./keys.js";
import { followPointer } from "./one-light.js";
import * as header from "./pane-header.js";
import { ledgerRows, ledgerChipCounts } from "./select.js";
import { setShown, countDraw } from "./scheduler.js";
import { filterChip, highlightChip } from "./components/chip.js";
import { idChip } from "./components/id-chip.js";
import { fieldLines } from "./components/field-lines.js";
import { openInClaude } from "./components/open-in-claude.js";
import { tableHead, tableCells } from "./components/table.js";

/** The register's columns; each header's tooltip says what the column holds, as today's do. */
const COLUMNS = [
  { key: "source", label: "Source", title: "The stream: a lane the daemon measures, or a domain the reader reads" },
  { key: "state", label: "State", title: "Fresh, stale, dead, idle or retired" },
  { key: "written", label: "Written", title: "When the source last wrote" },
  { key: "read", label: "Read", title: "When its consumer last read it" },
  { key: "events", label: "Events", title: "Events in the 28-day window" },
  { key: "consumer", label: "Consumer", title: "What reads the source" },
];
const NONE = "–";

export function create(root, theme, api) {
  const st = { search: "", states: new Set(), kinds: new Set(), cursor: 0, expanded: null };
  // Set when something arrived while the pane was away: an unchanged pane comes back as it was drawn.
  let stale = true;
  let sec = null, copy = null, meta = null, rows = [], waitSince = null, waitTimer = 0;

  const el = h("section", { class: "pane pane-ledger", data: { id: "ledger" }, "aria-label": "Ledger", hidden: true });
  const scroll = h("div", { class: "pane-scroll" });
  const head = h("header", { class: "pane-head" });
  const empty = h("div", { class: "pane-empty", hidden: true });
  const high = h("div", { class: "ldg-high" });
  const input = h("input", { id: "ldg-q", type: "search", placeholder: "search sources", autocomplete: "off",
    spellcheck: "false", "aria-label": "Search sources" });
  const chipsEl = h("div", { class: "ldg-chips" });
  const tools = h("div", { class: "ldg-tools" },
    h("label", { class: "ldg-search" }, icon("search", 13), input, h("kbd", { title: "Focus search (/)" }, "/")), chipsEl);
  const book = h("div", { class: "ldg-book", role: "table", "aria-label": "Sources" });
  const body = h("div", { class: "ldg-body" }, high, tools, book);
  scroll.append(head, empty, body);
  el.append(scroll);
  root.append(el);

  const hdr = header.mount(head, "ledger", { changed: api.changed });

  input.addEventListener("input", () => { st.search = input.value; render(); api.changed(); });

  const filter = () => ({ search: st.search, states: st.states, kinds: st.kinds });

  function toggleSet(set, v) {
    set.has(v) ? set.delete(v) : set.add(v);
    render();
    api.changed();
  }

  function clearFilters() {
    st.search = ""; input.value = ""; st.states = new Set(); st.kinds = new Set(); st.cursor = 0;
    render();
    api.changed();
  }

  // ---- render ----
  function render() {
    // Drawn on show, from the latest data.
    if (el.hidden) { stale = true; return; }
    stale = false;
    if (!sec) { renderEmpty(); return; }
    clearTimeout(waitTimer);
    waitSince = null;
    empty.hidden = true;
    body.hidden = false;
    rows = ledgerRows(sec, filter());
    st.cursor = Math.max(0, Math.min(st.cursor, rows.length - 1));
    hdr.update({ copy, chips: [], status: "" });
    renderHighlights();
    renderTools();
    renderBook();
    countDraw("ledger", "table");
  }

  function renderHighlights() {
    const only = (w) => st.states.size === 1 && st.states.has(w);
    const tone = { dead: "bad", stale: "warn" };
    fill(high,
      // A state no source is in is said once, by its filter below.
      ["dead", "stale", "idle"].filter((w) => sec.counts[w] || only(w)).map((w) => highlightChip({
        act: `only-${w}`, text: w, count: sec.counts[w], on: only(w), tone: sec.counts[w] ? tone[w] : null,
        title: only(w) ? "Show every source" : `Show only ${w} sources`,
        onClick: () => { st.states = only(w) ? new Set() : new Set([w]); st.cursor = 0; render(); api.changed(); },
      })),
      sec.busiest ? highlightChip({ act: "busiest", text: sec.busiest.text, title: "Open the busiest source", onClick: () => openSource(sec.busiest.id) }) : null,
      sec.oldest ? highlightChip({ act: "oldest", text: sec.oldest.text, title: "Open the source written longest ago", onClick: () => openSource(sec.oldest.id) }) : null);
  }

  function renderTools() {
    const n = ledgerChipCounts(sec, filter(), sec.healths);
    const any = st.states.size || st.kinds.size || st.search;
    // Only the chips re-render; the field stays, so typing keeps its focus and caret.
    fill(chipsEl,
      h("span", { class: "fgroup", role: "group", "aria-label": "State" }, sec.healths.map((w) => filterChip({
        group: "state", value: w, label: w, count: n.states[w], on: st.states.has(w), mark: h("i", { class: ["ldg-mark", `h-${w}`] }),
        onClick: () => toggleSet(st.states, w),
      }))),
      h("span", { class: "fgroup", role: "group", "aria-label": "Kind" }, ["lane", "domain"].map((k) => filterChip({
        group: "kind", value: k, label: k, count: n.kinds[k], on: st.kinds.has(k),
        title: k === "lane" ? "Streams the daemon measures" : "Streams the reader reads", onClick: () => toggleSet(st.kinds, k),
      })), any ? h("button", { class: "linkish clear", data: { act: "clear" }, on: { click: clearFilters } }, icon("close", 11), "clear") : null));
  }

  function emptyLine() {
    const words = [...st.states].sort().join(" or ");
    return `No source is ${words || "listed"}${st.search ? ` and matches "${st.search}"` : ""}.`;
  }

  function renderBook() {
    const total = sec.sources.length + (st.states.has("retired") ? sec.retired.length : 0);
    fill(book,
      h("div", { class: "ldg-cap" },
        h("span", { class: "n" }, rows.length === total ? `${total} sources` : `${rows.length} of ${total} sources`)),
      tableHead(COLUMNS),
      h("div", { class: "ldg-rows", role: "rowgroup" }, rows.map(entry)),
      rows.length ? null : h("div", { class: "empty-line ldg-empty" }, emptyLine()),
      sec.retiredNote && !st.states.has("retired")
        ? h("button", { class: "ldg-retired", data: { act: "show-retired" }, title: "Show the retired sources",
          on: { click: () => { st.states.add("retired"); render(); api.changed(); } } }, sec.retiredNote, " · ", h("span", { class: "linkish" }, "show"))
        : null);
  }

  function entry(s, i) {
    const open = st.expanded === s.id;
    const row = h("button", {
      class: ["ldg-row", `h-${s.health}`, i === st.cursor && "cursor", open && "open", s.dim && "dim"], role: "row",
      "aria-expanded": String(open), data: { i: String(i) },
      on: {
        click: () => { st.cursor = i; toggle(s.id); },
        mouseenter: () => api.hover(`${s.id}: ${s.reason}`),
        mouseleave: () => api.hover(""),
      },
    }, tableCells(COLUMNS, {
      source: [h("span", { class: "ldg-name" }, s.id), h("span", { class: "ldg-kind" }, s.kind)],
      state: h("span", { class: ["ldg-stamp", `h-${s.health}`], title: `${s.health}: ${s.reason}` }, s.health),
      written: [h("span", { class: "ldg-bar", title: "Age of the last write, log scale", style: { "--f": Math.max(1 / 30, s.bar).toFixed(3) } }),
        h("span", { class: ["ldg-age", s.writtenAmber && "amber"], title: s.writtenTip }, s.written ?? NONE)],
      read: h("span", { class: "ldg-age", title: s.readTip }, s.read ?? NONE),
      events: h("span", { class: "ldg-events", title: s.events == null ? "No events counted: a lane, not a reader domain" : `${s.eventsText} events in the 28-day window` }, s.eventsText ?? NONE),
      consumer: h("span", { class: "ldg-consumer" }, s.consumer),
    }));
    return h("div", { class: ["ldg-entry", open && "open"], data: { id: s.id } }, row, open ? detail(s) : null);
  }

  function detail(s) {
    return h("div", { class: "ldg-detail", data: { detail: s.id } },
      fieldLines([
        ["reason", s.reason],
        ["consumer", s.consumer],
        ["cadence", s.cadence],
        ["written", s.writtenLine],
        ["fix", s.fix, { tone: "warn" }],
        ["stream", s.path, { mono: true, copy: true }],
      ]),
      h("div", { class: "ldg-foot" }, idChip(s.id, { label: "id" }), openInClaude("source", s.id)));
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

  followPointer(book, ".ldg-row", "cursor", (i) => { st.cursor = i; });

  // ---- the open row and the cursor ----
  function entryEl(id) { return book.querySelector(`.ldg-entry[data-id="${CSS.escape(id)}"]`); }
  function reveal(id) { entryEl(id)?.scrollIntoView({ block: "nearest" }); }

  function toggle(id) {
    st.expanded = st.expanded === id ? null : id;
    render();
    if (st.expanded) reveal(st.expanded);
    api.changed();
  }

  function move(d) {
    if (!rows.length) return;
    st.cursor = Math.max(0, Math.min(rows.length - 1, st.cursor + d));
    render();
    book.querySelector(".ldg-row.cursor")?.scrollIntoView({ block: "nearest" });
    api.changed();
  }

  function openSource(id) {
    applyScope({ kind: "source", value: id });
    api.changed();
  }

  function escape() {
    // An open row closes first; then every filter clears. Esc never leaves the pane (E15).
    if (st.expanded) { st.expanded = null; render(); api.changed(); return; }
    clearFilters();
  }

  /** A dive: `.source` clears the filters and opens the row; `.sourceState` shows one health (`AppModel.open`). */
  function applyScope(scope) {
    if (!sec) return "ledger";
    if (scope?.kind === "source") {
      // A retired source is listed only under the retired chip, so a dive to one turns it on.
      const retired = !sec.sources.some((s) => s.id === scope.value) && sec.retired.some((s) => s.id === scope.value);
      st.search = ""; input.value = ""; st.states = new Set(retired ? ["retired"] : []); st.kinds = new Set();
      st.expanded = scope.value;
      rows = ledgerRows(sec, filter());
      st.cursor = Math.max(0, rows.findIndex((s) => s.id === scope.value));
      render();
      reveal(scope.value);
      return scope.value;
    }
    if (scope?.kind === "sourceState") {
      st.search = ""; input.value = ""; st.states = new Set([scope.value]); st.kinds = new Set(); st.expanded = null; st.cursor = 0;
      render();
      scroll.scrollTop = 0;
      return rows[0]?.id ?? "ledger";
    }
    return "ledger";
  }

  const paneKeys = {
    j: () => move(1),
    k: () => move(-1),
    Enter: () => { const s = rows[st.cursor]; if (s) toggle(s.id); },
    Escape: () => escape(),
    "/": () => { input.focus(); input.select(); },
    f: () => toggleSet(st.states, "stale"),
  };

  return {
    el,
    setData(next) {
      if ("copy" in next) copy = next.copy;
      if ("meta" in next) meta = next.meta;
      if ("ledger" in next) sec = next.ledger;
      render();
    },
    show() { el.hidden = false; setShown("ledger", true); keys.setPaneKeys(paneKeys); if (stale) render(); },
    hide() { el.hidden = true; if (!sec) stale = true; setShown("ledger", false); clearTimeout(waitTimer); api.hover(""); },
    capture: () => ({
      search: st.search, states: [...st.states], kinds: [...st.kinds], cursor: rows[st.cursor]?.id ?? null,
      expanded: st.expanded, terms: hdr.isOpen(), scroll: scroll.scrollTop,
    }),
    restore(s) {
      if (!s) return;
      st.search = s.search ?? ""; input.value = st.search;
      st.states = new Set(s.states ?? []); st.kinds = new Set(s.kinds ?? []);
      st.expanded = s.expanded ?? null;
      if (s.terms) hdr.update({ open: true });
      if (sec) rows = ledgerRows(sec, filter());
      st.cursor = Math.max(0, rows.findIndex((r) => r.id === s.cursor));
      render();
      if (s.scroll) scroll.scrollTop = s.scroll;
    },
    applyScope,
    selected: () => st.expanded,
    api: {
      state: () => ({
        search: st.search, states: [...st.states].sort(), kinds: [...st.kinds].sort(), cursor: st.cursor,
        cursorId: rows[st.cursor]?.id ?? null, expanded: st.expanded, rows: rows.map((s) => s.id),
      }),
      setFilter(f) {
        st.search = f.search ?? ""; input.value = st.search;
        st.states = new Set(f.states ?? []); st.kinds = new Set(f.kinds ?? []);
        render();
      },
      /** The counts the chips show, read back from the page. */
      chipCounts() {
        const out = { states: {}, kinds: {} };
        for (const b of chipsEl.querySelectorAll(".fchip")) {
          const [g, v] = b.dataset.chip.split(":");
          out[g === "state" ? "states" : "kinds"][v] = +b.querySelector("b").textContent;
        }
        return out;
      },
      clear: () => { st.expanded = null; clearFilters(); },
      expand: (id) => { if (st.expanded !== id) toggle(id); },
      setCursor: (k) => { st.cursor = k; render(); },
      openTerms: (on) => hdr.update({ open: on }),
    },
    destroy() { clearTimeout(waitTimer); el.remove(); },
  };
}
