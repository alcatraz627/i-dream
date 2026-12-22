// A list home: one of the eight registers of items the panes only mention
// (proposals, hints and nudges, intentions, insights, sessions, evidence,
// armed gates, cycles and runs). The register is the focal thing: a search,
// the chip row of the list's commonest values, then newest-first rows capped
// at 200, each opening to everything the item says and points at. Swift's
// `ListPane`; the rows come from the index, which the page holds once
// (index-store.js), and every row list and count from select.js.

import { h, clear, fill, icon, ageText, absTime } from "./dom.js";
import * as bridge from "./bridge.js";
import * as keys from "./keys.js";
import { followPointer } from "./one-light.js";
import * as store from "./store.js";
import * as header from "./pane-header.js";
import * as index from "./index-store.js";
import { listRows, matchedIn, visibleListRows, listChips, listTotal, backlinks as backlinksOf, firstWithId, restates } from "./select.js";
import { setShown, countDraw } from "./scheduler.js";
import { filterChip } from "./components/chip.js";
import { idChip } from "./components/id-chip.js";
import { fieldLines } from "./components/field-lines.js";
import { openInClaude } from "./components/open-in-claude.js";
import { tableHead, tableCells } from "./components/table.js";
import { logBlock } from "./components/log-block.js";
import { backlinks } from "./components/backlinks.js";
import { marked, around } from "./components/marked.js";

/** Fields drawn elsewhere in an opened item, or too long for one line (`FieldLines.elsewhere`). */
const ELSEWHERE = new Set(["source", "log", "transcript", "text"]);

/** Each column's width, as today's list draws it; a narrow window lets them give way. */
const WIDTH = { cited: 84, keywords: 180, "promoted by": 110, intention: 110, confidence: 110, job: 170, corrections: 160,
  votes: 100, "shown to": 70, category: 90, domain: 120, status: 90, state: 90 };
const width = (c) => WIDTH[c] ?? 70;
/**
 * How narrow each column may get: wide enough for its longest word ("promoted", a CANDIDATE
 * stamp), less for number columns. Fixed, not min-content, so every row keeps the same columns.
 */
const MIN = { sessions: 48, shown: 48, exit: 40, fires: 56, votes: 56, week: 64 };
const minWidth = (c) => Math.min(MIN[c] ?? 76, width(c));
/**
 * A cell in words short enough for its column: "2 of 5" under Cited, and for a value that is only
 * an id, what it leads to. The whole value stays on hover, and the opened row links it.
 */
const BRIEF = {
  finding: (v, idx) => (v ? firstWithId(idx, v)?.fields?.week ?? "linked" : ""),
  intention: (v) => (v === "none made" ? "no" : v ? "yes" : ""),
  corrections: (v) => v.replace(/\b0 (?:corrected|praised)(?:, )?/g, "").replace(/, $/, "") || "none",
  job: (v) => v.replace(/^i-?dream-(?:reader-)?/, ""),
  cited: (v) => v.replace(/^cited (?:in )?(\d+ of \d+) .*$/, "$1").replace("not checked yet", "not checked"),
  "shown to": (v) => v.replace(/ sessions?$/, ""),
};
const count = (n) => n.toLocaleString("en-US");
/** A column's heading, where the field's own name says less than the cell under it. */
const HEADING = { corrections: "feedback", finding: "found in" };
/** Columns that say where an item stands. */
const STATE_COLUMNS = new Set(["state", "status", "outcome"]);

export function create(root, theme, api, paneId) {
  const st = { search: "", chip: null, cursor: 0, expanded: null };
  let lists = null, copy = null, flip = null, rows = [], shown = [], waitSince = null, waitTimer = 0, drawnAt = null;
  // Promotions this page asked for that Swift has not yet reported as running or done: a click on them does nothing.
  const pending = new Set();
  const localNote = new Map();

  const el = h("section", { class: `pane pane-list pane-${paneId}`, data: { id: paneId, list: paneId }, "aria-label": paneId, hidden: true });
  const scroll = h("div", { class: "pane-scroll" });
  const head = h("header", { class: "pane-head" });
  const wait = h("div", { class: "ls-wait", hidden: true });
  const input = h("input", { id: `ls-q-${paneId}`, class: "ls-q", type: "search", autocomplete: "off", spellcheck: "false" });
  const chipsEl = h("div", { class: "ls-chips", role: "group" });
  const tools = h("div", { class: "ls-tools" },
    h("label", { class: "ls-search" }, icon("search", 13), input, h("kbd", { title: "Focus search (/)" }, "/")), chipsEl);
  const book = h("div", { class: "ls-book", role: "table" });
  const body = h("div", { class: "ls-body" }, wait, tools, book);
  scroll.append(head, body);
  el.append(scroll);
  root.append(el);

  const hdr = header.mount(head, paneId, { changed: api.changed });

  input.addEventListener("input", () => { st.search = input.value; st.cursor = 0; render(); api.changed(); });

  const spec = () => lists?.specs?.[paneId] ?? null;
  const cap = () => lists?.cap ?? 200;
  const filter = () => ({ search: st.search, chip: st.chip });
  const busy = (id) => (flip?.busy ?? []).includes(id) || pending.has(id);

  index.on(() => render());

  // ---- render ----
  function render() {
    // Drawn on show, and only again when something changed; ages are redrawn after a minute.
    if (el.hidden) { drawnAt = null; return; }
    drawnAt = performance.now();
    const sp = spec();
    hdr.update({ copy, chips: [], status: "" });
    if (!sp) return;
    input.placeholder = `search ${sp.title.toLowerCase()}`;
    input.setAttribute("aria-label", `Search ${sp.title.toLowerCase()}`);
    el.setAttribute("aria-label", sp.title);
    book.setAttribute("aria-label", sp.title);
    const idx = index.get();
    renderWait(idx);
    rows = idx ? listRows(idx, sp, filter()) : [];
    // The cursor walks only the drawn rows (today's key map counts the first 200).
    st.cursor = Math.max(0, Math.min(st.cursor, Math.min(rows.length, cap()) - 1));
    shown = visibleListRows(rows, cap(), st.expanded);
    renderChips(idx, sp);
    renderBook(idx, sp);
    countDraw(paneId, "rows");
  }

  /** The index is not here yet: nothing for a second, then a line saying so; a failed read says why, with Try again. */
  function renderWait(idx) {
    clearTimeout(waitTimer);
    clear(wait);
    if (idx) { waitSince = null; wait.hidden = true; return; }
    const failed = index.failure();
    const s = index.swiftState();
    if (failed || s?.state === "failed") {
      wait.hidden = false;
      wait.append(h("div", { class: "ls-failed", data: { st: "index-failed" } },
        h("b", { title: String(s?.error ?? failed?.message ?? "").slice(0, 200) }, "This list did not load"),
        h("button", { class: "btn", data: { act: "index-retry" }, on: { click: () => index.retry() } }, icon("cycle", 13), "Try again")));
      return;
    }
    waitSince ??= performance.now();
    const left = 1000 - (performance.now() - waitSince);
    if (left > 0) { wait.hidden = true; waitTimer = setTimeout(() => renderWait(index.get()), left); return; }
    wait.hidden = false;
    wait.append(h("div", { class: "busy", data: { st: "index-reading" } }, h("i", { class: "busy-dot" }), "Reading the index"));
  }

  function renderChips(idx, sp) {
    const chips = idx ? listChips(idx, sp, lists?.chipsShown ?? 10) : [];
    chipsEl.setAttribute("aria-label", sp.chipColumn ?? "");
    fill(chipsEl, chips.map((c) => filterChip({
      group: "v", value: c.value, label: c.value, count: c.count, on: st.chip === c.value,
      title: st.chip === c.value ? `Show every ${sp.chipColumn}` : `Show only ${sp.chipColumn} ${c.value}`,
      onClick: () => { st.chip = st.chip === c.value ? null : c.value; st.cursor = 0; render(); api.changed(); },
    })));
  }

  function columns(sp) {
    return [
      { key: "item", label: "Item", title: null },
      ...sp.columns.map((c) => ({ key: c.key, label: HEADING[c.key] ?? c.key, title: c.title })),
      { key: "when", label: "When", title: "How long ago it happened" },
    ];
  }

  function renderBook(idx, sp) {
    const cols = columns(sp);
    // The item is what a reader came for: it keeps most of the width, and the other columns give way
    // first, each down to its longest word, so a narrow cell wraps between words and never cuts one.
    book.style.setProperty("--cols", ["minmax(var(--item-min, 300px), 1fr)", ...sp.columns.map((c) => `minmax(${minWidth(c.key)}px, ${width(c.key)}px)`), "56px"].join(" "));
    const total = listTotal(idx, sp);
    const n = rows.length;
    const more = n - cap();
    fill(book,
      h("div", { class: "ls-cap" }, idx ? h("span", { class: "n" }, n === total ? `${count(n)} ${n === 1 ? "item" : "items"}` : `${count(n)} of ${count(total)} items`) : null),
      tableHead(cols),
      h("div", { class: "ls-rows", role: "rowgroup" }, shown.map((e) => entry(e, sp, cols))),
      more > 0 ? h("div", { class: "ls-more", data: { st: "more" } }, `${count(more)} more; narrow the search to see them`) : null,
      idx && !n ? h("div", { class: "ls-empty", data: { st: "empty" } },
        st.search || st.chip ? "Nothing matches" : `No ${sp.title.toLowerCase()} yet`) : null);
    // Before the index is here the register has nothing to show; the wait line above says why.
    book.hidden = !idx;
  }

  /** A cell, with a tip only when it shows less than the whole value. */
  const cell = (whole, brief) => h("span", { class: "ls-cell", title: brief === whole ? null : whole }, brief);

  function entry(e, sp, cols) {
    const open = st.expanded === e.id;
    const at = e.at ? new Date(e.at) : null;
    const age = at && !isNaN(at) ? Math.max(0, (Date.now() - at) / 1000) : null;
    // An opened row holds a long text whole, in place of its beginning.
    const title = (open && e.fields?.text) || e.title || e.id;
    // A row that matched on something it does not show says what.
    const why = st.search.trim() ? matchedIn(e, st.search, sp.columns.map((c) => c.key)) : null;
    const cells = { item: h("span", { class: "ls-item" }, marked(title, st.search),
        why && !open ? h("span", { class: "ls-why" }, `${why[0]} `, marked(around(why[1], st.search), st.search)) : null),
      when: h("span", { class: "ls-age", title: age == null ? "No time recorded" : absTime(at) }, age == null ? "–" : ageText(age)) };
    for (const c of sp.columns) {
      const v = e.fields?.[c.key] ?? "";
      // A column that says where an item stands is inked as a stamp; the rest are plain text.
      cells[c.key] = STATE_COLUMNS.has(c.key)
        ? h("span", { class: ["ls-stamp", `v-${v.replace(/[^a-z0-9]+/gi, "-").toLowerCase()}`] }, v)
        : cell(v, BRIEF[c.key]?.(v, index.get()) ?? v);
    }
    const i = rows.indexOf(e);
    const row = h("button", {
      class: ["ls-row", i === st.cursor && "cursor", open && "open"], role: "row", "aria-expanded": String(open),
      data: { i: String(i), uid: e.uid },
      on: { click: () => { st.cursor = i; toggle(e.id); }, mouseenter: () => api.hover(open ? "Close it" : "Open it"), mouseleave: () => api.hover("") },
    }, tableCells(cols, cells));
    return h("div", { class: ["ls-entry", open && "open", i >= cap() && "pinned"], data: { id: `${paneId}/${e.id}` } },
      row, open ? detail(e, sp) : null);
  }

  function detail(e, sp) {
    const fields = e.fields ?? {};
    const hide = new Set(sp.columns.map((c) => c.key));
    const parts = String(e.detail ?? "").split(" · ").map((p) => p.trim()).filter((p) => p && !restates(p, fields));
    const grid = Object.entries(fields).filter(([k, v]) => !ELSEWHERE.has(k) && !hide.has(k) && v)
      .sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0));
    const idx = index.get();
    return h("div", { class: "ls-detail", data: { detail: e.uid } },
      e.kind === "evidence" && (fields.text ?? e.title).endsWith("…") ? h("p", { class: "ls-part" }, "The rest is no longer in its log") : null,
      parts.map((p) => h("p", { class: "ls-part" }, p)),
      grid.length ? fieldLines(grid) : null,
      fields.source ? fieldLines([["read from", fields.source, { mono: true, copy: true }]]) : null,
      fields.log ? logBlock(fields.log, lists?.logShown ?? 8) : null,
      fields.transcript ? fieldLines([["transcript", fields.transcript, { mono: true, copy: true }]]) : null,
      h("div", { class: "ls-foot" }, idChip(e.id, { label: "id" }),
        e.kind === "hint" || e.kind === "nudge" ? flipControls(e) : null,
        openInClaude(e.kind, e.id)),
      backlinks(e.related, backlinksOf(idx, e), idx, lists?.linksShown ?? 40));
  }

  /** Promote to live or demote to shadow, through Swift (`i-dream promotions`); busy while it runs, then its answer. */
  function flipControls(e) {
    const state = e.fields?.state ?? "";
    const note = flip?.note?.id === e.id ? flip.note : localNote.get(e.id);
    if (busy(e.id)) {
      return h("span", { class: "ls-flip busy", data: { st: "flip-busy" } }, h("i", { class: "busy-dot" }), "Changing the hint");
    }
    return h("span", { class: "ls-flip" },
      state !== "live" ? h("button", { class: "linkish", data: { act: "promote" }, title: "Show it to sessions from now on",
        on: { click: () => doFlip(e.id, true) } }, icon("promote", 13), "Promote to live") : null,
      state !== "shadow" ? h("button", { class: "linkish", data: { act: "demote" }, title: "Stop showing it and only count it",
        on: { click: () => doFlip(e.id, false) } }, icon("demote", 13), "Demote to shadow") : null,
      note ? h("span", { class: ["ls-note", note.failed && "failed"], data: { st: "flip-note" } }, note.text) : null);
  }

  async function doFlip(id, promote) {
    if (busy(id)) return;
    pending.add(id);
    localNote.delete(id);
    render();
    const r = await bridge.post("flip", { id, promote });
    if (!r || r.error) { pending.delete(id); localNote.set(id, { id, text: `could not flip: ${r?.error ?? "no answer"}`, failed: true }); render(); }
    else if (r.dry) { pending.delete(id); render(); }
  }

  /** Swift's answer: a running promotion shows as busy from here on; a finished one clears the page's hold. */
  function onFlip(f) {
    flip = f;
    for (const id of [...pending]) if ((f?.busy ?? []).includes(id) || f?.note?.id === id) pending.delete(id);
    render();
  }
  store.on("index.flip", onFlip);

  followPointer(book, ".ls-row", "cursor", (i) => { if (i >= 0) st.cursor = i; });

  // ---- the open row and the cursor ----
  const entryEl = (id) => book.querySelector(`.ls-entry[data-id="${CSS.escape(`${paneId}/${id}`)}"]`);
  const reveal = (id) => entryEl(id)?.scrollIntoView({ block: "nearest" });

  function toggle(id) {
    st.expanded = st.expanded === id ? null : id;
    render();
    if (st.expanded) reveal(st.expanded);
    api.changed();
  }

  function move(d) {
    const n = Math.min(rows.length, cap());
    if (!n) return;
    st.cursor = Math.max(0, Math.min(n - 1, st.cursor + d));
    // The mark moves and the rows stay, so holding an arrow down is as quick as the key repeats.
    book.querySelector(".ls-row.cursor")?.classList.remove("cursor");
    const row = book.querySelector(`.ls-row[data-i="${st.cursor}"]`);
    row?.classList.add("cursor");
    row?.scrollIntoView({ block: "nearest" });
    api.changed();
  }

  function escape() {
    // An open row closes first; then the search and chip clear. Esc never leaves the pane (E15).
    if (st.expanded) { st.expanded = null; render(); api.changed(); return; }
    st.search = ""; input.value = ""; st.chip = null; st.cursor = 0;
    render();
    api.changed();
  }

  /** A dive: `.item` opens that row, pinned at the top when it is past the first 200 (`AppModel.open`). */
  function applyScope(scope) {
    if (scope?.kind !== "item") return paneId;
    st.search = ""; input.value = ""; st.chip = null; st.expanded = scope.value;
    const idx = index.get();
    if (idx) rows = listRows(idx, spec(), filter());
    st.cursor = Math.max(0, rows.findIndex((e) => e.id === scope.value));
    render();
    reveal(scope.value);
    return `${paneId}/${scope.value}`;
  }

  const paneKeys = {
    j: () => move(1),
    k: () => move(-1),
    Enter: () => { const e = rows[st.cursor]; if (e) toggle(e.id); },
    Escape: () => escape(),
    "/": () => { input.focus(); input.select(); },
    // The first chip: the first row's value of the chip column, or off again. A list with no chips takes no f.
    f: () => {
      const col = spec()?.chipColumn;
      const first = col && rows[0] ? rows[0].fields?.[col] : null;
      if (st.chip == null && first == null) return false;
      st.chip = st.chip == null ? first : null;
      st.cursor = 0;
      render();
      api.changed();
      return true;
    },
  };

  return {
    el,
    setData(next) {
      if ("copy" in next) copy = next.copy;
      if ("lists" in next) lists = next.lists;
      render();
    },
    show() {
      el.hidden = false; setShown(paneId, true); keys.setPaneKeys(paneKeys);
      index.want(paneId);
      if (drawnAt == null || performance.now() - drawnAt > 60000) render();
    },
    hide() { el.hidden = true; if (!index.get()) drawnAt = null; setShown(paneId, false); index.want(paneId, false); clearTimeout(waitTimer); api.hover(""); },
    capture: () => ({ search: st.search, chip: st.chip, cursor: rows[st.cursor]?.id ?? null, expanded: st.expanded, terms: hdr.isOpen(), scroll: scroll.scrollTop }),
    restore(s) {
      if (!s) return;
      st.search = s.search ?? ""; input.value = st.search; st.chip = s.chip ?? null; st.expanded = s.expanded ?? null;
      if (s.terms) hdr.update({ open: true });
      const idx = index.get();
      if (idx && spec()) rows = listRows(idx, spec(), filter());
      st.cursor = Math.max(0, rows.findIndex((e) => e.id === s.cursor));
      render();
      if (s.scroll) scroll.scrollTop = s.scroll;
    },
    applyScope,
    selected: () => st.expanded,
    api: {
      state: () => ({ search: st.search, chip: st.chip, cursor: st.cursor, cursorId: rows[st.cursor]?.id ?? null, expanded: st.expanded,
        count: rows.length, drawn: shown.map((e) => e.id), loaded: !!index.get() }),
      setFilter(f) { st.search = f.search ?? ""; input.value = st.search; st.chip = f.chip ?? null; st.cursor = 0; render(); },
      /** The chips as drawn: value and count, read back from the page. */
      chips: () => [...chipsEl.querySelectorAll(".fchip")].map((b) => ({ value: b.dataset.chip.slice(2), count: +b.querySelector("b").textContent, on: b.classList.contains("on") })),
      moreText: () => book.querySelector(".ls-more")?.textContent ?? null,
      emptyText: () => book.querySelector(".ls-empty")?.textContent ?? null,
      expand: (id) => { if (st.expanded !== id) toggle(id); },
      /** The first item past the drawn 200 with no filter: what a link deep into a long list opens. */
      firstPastCap: () => listRows(index.get(), spec(), {})[cap()]?.id ?? null,
      setCursor: (k) => { st.cursor = k; render(); },
      openTerms: (on) => hdr.update({ open: on }),
      flip: doFlip,
      /** Shows a promotion's state as Swift's index.flip section would carry it (the browser lane's stand-in answers). */
      showFlip: (f) => onFlip(f),
    },
    destroy() { clearTimeout(waitTimer); el.remove(); },
  };
}
