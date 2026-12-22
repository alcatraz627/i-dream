// Search everything: ⌘K opens it over the window on the last query and closes it, ⌘G and ⇧⌘G step through the last search's results without it.
// Results come from the whole index, grouped by kind, six to a kind; return
// opens a result where it lives, or in the detail card when no pane carries
// it. The card's links follow on through the index, and esc steps back along
// them. Swift's `SearchPanel`, `GlobalSearch` and `stepResult`, on the page.
//
// The index is about 6 MB, held once for search and the lists (index-store.js),
// fetched only while one of them needs it and once per content version.

import { h, fill, clear, icon } from "./dom.js";
import * as bridge from "./bridge.js";
import * as store from "./store.js";
import * as keys from "./keys.js";
import { stats } from "./scheduler.js";
import * as index from "./index-store.js";
import { searchResults, searchFlat, homeOf, resolveId, firstWithId } from "./select.js";
import { detailCard } from "./detail-card.js";

const clamp = (v, n) => Math.max(0, Math.min(v, Math.max(0, n - 1)));
const PLACEHOLDER = "search everything: a pattern, mistake, proposal, session, any word";
/** A group's heading where the kind's own name is shorthand or takes no plain s. */
const KIND_WORDS = { slug: "mistakes", evidence: "evidence" };
const HELP = "Type any part of anything. ↑ ↓ move, return opens, esc clears then closes, ⌘G and ⇧⌘G step through results later.";

export function create(root, api) {
  const st = { open: false, query: "", selected: 0, detail: null, trail: [] };
  let groups = [], flat = [], computedFor = null;
  let waitSince = null, waitTimer = 0, saveTimer = 0, openedAt = 0, pendingCard = null, cameFrom = null;

  const input = h("input", { id: "so-q", type: "search", placeholder: PLACEHOLDER, autocomplete: "off", spellcheck: "false", "aria-label": "Search everything" });
  const clearBtn = h("button", { class: "so-clear", title: "Clear the search", "aria-label": "Clear the search", data: { act: "clear-search" } }, icon("close", 13));
  const note = h("span", { class: "so-note" });
  const head = h("div", { class: "so-head" }, icon("search", 15), input, clearBtn, note);
  const body = h("div", { class: "so-body" });
  const panel = h("div", { class: "so-panel", role: "dialog", "aria-modal": "true", "aria-label": "Search everything" }, head, body);
  const scrim = h("div", { class: "so-scrim", data: { act: "scrim" }, title: "Close the search" });
  const el = h("div", { class: "search-overlay", hidden: true }, scrim, panel);
  root.append(el);

  scrim.addEventListener("click", () => close());
  clearBtn.addEventListener("click", () => { setQuery("", true); input.focus(); });
  input.addEventListener("input", () => setQuery(input.value, true));

  const sections = () => ({ patterns: store.get("patterns"), reader: store.get("reader"), landing: store.get("landing"), ledger: store.get("ledger") });
  const indexState = () => store.get("index.state");
  const idx0 = () => index.get();

  /** Typing starts a fresh search: the selection goes to the top and an open card closes. The query is kept until cleared. */
  function setQuery(q, save) {
    if (q === st.query) return;
    st.query = q; st.selected = 0; st.detail = null; st.trail = [];
    if (input.value !== q) input.value = q;
    if (save) {
      clearTimeout(saveTimer);
      saveTimer = setTimeout(() => bridge.post("ui.set", { key: "ui.search", value: st.query }), 300);
    }
    render();
  }

  function compute() {
    const idx = idx0();
    if (!idx) { groups = []; flat = []; computedFor = null; return; }
    const key = `${index.versionHeld()}\u0000${st.query}`;
    if (key === computedFor) return;
    const t0 = performance.now();
    groups = searchResults(idx, st.query);
    flat = searchFlat(groups);
    if (stats.index.firstSearchMs === null && st.query.trim()) {
      stats.index.firstSearchMs = Math.round((performance.now() - t0) * 10) / 10;
      if (openedAt) stats.index.openToResultsMs = Math.round(performance.now() - openedAt);
    }
    computedFor = key;
  }

  // ---- the index ----

  /** Asks for the index while search is open. */
  const want = () => index.want("search");

  index.on(() => {
    if (pendingCard && idx0()) { const c = pendingCard; pendingCard = null; showCard(c.kind, c.id); return; }
    if (st.open) render();
  });

  // ---- opening things ----

  function openResult(e) {
    const home = homeOf(e, sections());
    if (home) { close(); api.follow({ dive: home }); return; }
    if (st.detail) st.trail.push(st.detail);
    st.detail = e;
    render();
    body.scrollTop = 0;
  }

  /** A link in the card: the item it names, in any kind; an id the index does not know becomes a search for it. */
  function followId(id) {
    const e = resolveId(idx0(), id);
    if (!e) { st.query = id; input.value = id; st.detail = null; st.selected = 0; render(); return; }
    openResult(e);
  }

  /** An id chip whose item has no pane: the card, on its own (no search behind it). */
  function showCard(kind, id) {
    open({ keepQuery: false });
    st.query = ""; input.value = ""; st.trail = []; st.selected = 0;
    const e = idx0()?.entries.find((x) => x.kind === kind && x.id === id) ?? null;
    if (!e) { pendingCard = { kind, id }; st.detail = null; } else st.detail = e;
    render();
  }

  function open({ keepQuery = true } = {}) {
    if (keepQuery && !st.query) { st.query = store.get("meta")?.lastSearch ?? ""; }
    input.value = st.query;
    if (!st.open) cameFrom = el.contains(document.activeElement) ? null : document.activeElement;
    st.open = true; st.detail = null; st.trail = [];
    openedAt = performance.now();
    el.hidden = false;
    keys.setOverlay(onKey);
    want();
    render();
    input.focus();
    input.select();
  }

  function close() {
    if (!st.open) return;
    st.open = false;
    el.hidden = true;
    index.want("search", false);
    keys.setOverlay(null);
    clearTimeout(waitTimer);
    waitSince = null;
    if (el.contains(document.activeElement)) document.activeElement.blur();
    // The keyboard goes back to where it was, a half-filled field included. An opened result takes it from there.
    if (cameFrom?.isConnected && cameFrom !== document.body && cameFrom.offsetParent) cameFrom.focus();
    cameFrom = null;
  }

  /** ⌘G and ⇧⌘G: the next or previous result of the last search, opened, without the panel unless it has no pane. */
  async function step(delta) {
    if (!st.query) st.query = store.get("meta")?.lastSearch ?? "";
    await want();
    compute();
    if (!flat.length) { open(); return; }
    st.selected = (st.selected + delta + flat.length) % flat.length;
    const e = flat[st.selected];
    if (!homeOf(e, sections())) { if (!st.open) open(); st.detail = null; st.trail = []; }
    openResult(e);
  }

  /** ⌘[ while search is open: out of the card's trail, then out of the card, then closed. True when it took the step. */
  function back() {
    if (!st.open) return false;
    if (st.detail && st.trail.length) st.detail = st.trail.pop();
    else if (st.detail && st.query) st.detail = null;
    else { st.query = ""; st.detail = null; st.trail = []; close(); return true; }
    render();
    return true;
  }

  function onKey(e) {
    if (e.altKey) return false;
    switch (e.key) {
      case "ArrowDown": st.selected = clamp(st.selected + 1, flat.length); render(); reveal(); return "took";
      case "ArrowUp": st.selected = clamp(st.selected - 1, flat.length); render(); reveal(); return "took";
      case "Enter":
        // A focused link or button in the card answers its own return.
        if (e.target !== input && e.target?.closest?.(".so-panel button")) return "pass";
        if (!st.detail && flat[st.selected]) openResult(flat[st.selected]);
        return "took";
      case "Escape":
        if (st.detail) { st.detail = st.trail.pop() ?? null; render(); }
        // The first esc clears what is typed, the second leaves.
        else if (st.query) { setQuery("", true); input.focus(); } else close();
        return "took";
      default:
        // Letters go to the search field wherever the focus is inside the panel.
        if (e.key.length === 1 && e.target !== input && !(e.key === " " && e.target?.closest?.("button"))) input.focus();
        return "pass";
    }
  }

  const reveal = () => body.querySelector(".so-row.sel")?.scrollIntoView({ block: "nearest" });

  // ---- drawing ----

  function render() {
    if (!st.open) return;
    compute();
    clearBtn.hidden = !st.query;
    renderNote();
    if (st.detail) { fill(body, detailCard(st.detail, idx0(), followId)); return; }
    if (!idx0()) { fill(body, waitLine()); return; }
    fill(body,
      groups.map((g) => h("section", { class: "so-group", data: { kind: g.kind, total: String(g.total) } },
        h("h3", { class: "so-glabel" }, `${KIND_WORDS[g.kind] ?? `${g.kind}s`} · ${g.total}${g.total > g.shown.length ? `, first ${g.shown.length} shown` : ""}`),
        g.shown.map((e) => row(e, flat.indexOf(e))))),
      groups.length ? null : h("p", { class: "so-empty" }, st.query.trim() ? "nothing matches every word" : HELP));
  }

  function row(e, i) {
    return h("button", { class: ["so-row", i === st.selected && "sel"], title: e.title, data: { uid: e.uid, i: String(i) },
      on: { click: () => { st.selected = i; openResult(e); } } },
      h("span", { class: "so-title" }, marked(e.title)),
      h("span", { class: "so-detail" }, marked(e.detail)));
  }

  /** The text with every typed word marked where it matched. */
  function marked(text) {
    const words = st.query.trim().split(/\s+/).filter(Boolean).map((w) => w.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"));
    if (!words.length || !text) return text;
    // A longer word goes first, so "reviewer" is not cut short by "review".
    words.sort((a, b) => b.length - a.length);
    return text.split(new RegExp(`(${words.join("|")})`, "gi")).map((part, i) => (i % 2 ? h("mark", {}, part) : part));
  }

  function renderNote() {
    const s = indexState();
    const items = s?.itemsText ?? "";
    clear(note);
    note.className = "so-note";
    const failed = index.failure();
    if (idx0()) {
      const n = flat.length, at = Math.min(st.selected, n - 1) + 1;
      note.textContent = n > 0 ? `${at} of ${n} · ${items} items` : `${items} items`;
      note.title = n > 0 ? `Result ${at} of ${n}, ${items} items indexed` : `${items} items indexed`;
    } else if (failed || s?.state === "failed") {
      note.classList.add("warn");
      note.title = s?.error ?? String(failed?.message ?? "");
      note.append(        h("button", { class: "linkish", data: { act: "index-retry" }, on: { click: () => index.retry() } }, icon("cycle", 12), "Try again"));
    } else {
      note.title = "";
    }
  }

  /** Before the index is here: nothing for a second, then a line that says so; a failed read says why, with Try again. */
  function waitLine() {
    const s = indexState();
    const failed = index.failure();
    if (failed || s?.state === "failed") {
      return h("p", { class: "so-empty warn", data: { st: "index-failed" }, title: String(s?.error ?? failed?.message ?? "").slice(0, 200) },
        "Search did not load");
    }
    waitSince ??= performance.now();
    const left = 1000 - (performance.now() - waitSince);
    clearTimeout(waitTimer);
    if (left > 0) { waitTimer = setTimeout(render, left); return h("p", { class: "so-wait", data: { st: "index-early" } }); }
    return h("p", { class: "so-wait busy", data: { st: "index-reading" } }, h("i", { class: "busy-dot" }), "Reading the index");
  }

  return {
    open, close, back, step, showCard,
    toggle: () => (st.open ? close() : open()),
    isOpen: () => st.open,
    /** What Swift sent back for an id with no pane, or an id it did not know. */
    idReply(r) {
      if (r.card) showCard(r.card.kind, r.card.id);
      else if (r.search) { open({ keepQuery: false }); st.query = r.search; input.value = r.search; st.selected = 0; render(); }
    },
    api: {
      state: () => ({ open: st.open, query: st.query, selected: st.selected, detail: st.detail?.uid ?? null, trail: st.trail.map((e) => e.uid),
        loaded: !!idx0(), version: index.versionHeld(), stale: index.isStale(), groups: groups.map((g) => ({ kind: g.kind, total: g.total, uids: g.shown.map((e) => e.uid) })) }),
      setQuery: (q) => setQuery(q, false),
      /** Resolves once the index this page wants is here, or it failed, or `ms` passed. */
      ready: (ms = 15000) => index.ready("search", ms),
      index: () => idx0(),
      home: (uid) => { const e = idx0()?.entries.find((x) => x.uid === uid); return e ? homeOf(e, sections()) : null; },
      homeOf: (e) => homeOf(e, sections()),
      select: (i) => { st.selected = clamp(i, flat.length); render(); },
      followId,
      resolve: (id) => resolveId(idx0(), id)?.uid ?? null,
      first: (id) => firstWithId(idx0(), id)?.uid ?? null,
    },
  };
}
