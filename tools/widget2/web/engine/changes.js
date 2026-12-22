// Changes: everything i-dream did or noticed, newest first, each with its
// cause and a click that opens where it happened. The dropdown's "since you
// last looked" strip, kept as history. Swift keeps the history and says which
// rows are still unseen; the page lists them and follows each row's dive.

import { h, clear, fill, icon } from "./dom.js";
import * as bridge from "./bridge.js";
import * as keys from "./keys.js";
import * as header from "./pane-header.js";
import { setShown, countDraw } from "./scheduler.js";

export function create(root, theme, api) {
  // Set when something arrived while the pane was away: an unchanged pane comes back as it was drawn.
  let stale = true;
  let sec = null, at = null, copy = null, meta = null, waitSince = null, waitTimer = 0;

  const el = h("section", { class: "pane pane-changes", data: { id: "changes" }, "aria-label": "Changes", hidden: true });
  const scroll = h("div", { class: "pane-scroll" });
  const head = h("header", { class: "pane-head" });
  const empty = h("div", { class: "pane-empty", hidden: true });
  const line = h("p", { class: "ch-line" });
  const list = h("div", { class: "ch-book", role: "list", "aria-label": "Changes, newest first" });
  const body = h("div", { class: "ch-body" }, line, list);
  scroll.append(head, empty, body);
  el.append(scroll);
  root.append(el);

  const hdr = header.mount(head, "changes", { changed: api.changed });

  function render() {
    // Drawn on show, from the latest data.
    if (el.hidden) { stale = true; return; }
    stale = false;
    hdr.update({ copy, chips: [], status: "" });
    if (!sec) { renderEmpty(); return; }
    clearTimeout(waitTimer);
    waitSince = null;
    empty.hidden = true;
    body.hidden = false;
    line.textContent = sec.line;
    const held = list.contains(document.activeElement);
    fill(list, sec.rows.length ? sec.rows.map(row) : h("p", { class: "empty-line ch-empty" }, sec.empty));
    // The keyboard stays on its row when new data draws the list again.
    if (held) rowOf(at)?.focus();
    countDraw("changes", "rows");
  }

  function row(c) {
    return h("button", {
      class: ["ch-row", c.unseen && "unseen"], role: "listitem", title: "Open where it happened", data: { id: `change:${c.id}`, kind: c.kind },
      on: { click: () => api.follow({ dive: c.dive }), focus: () => { at = c.id; }, mouseenter: () => api.hover("Open where it happened"), mouseleave: () => api.hover("") },
    },
    h("span", { class: ["ch-dot", c.unseen && "unseen"], role: "img", title: c.unseen ? "Not seen yet" : "Seen", "aria-label": c.unseen ? "Not seen yet" : "Seen" }),
    h("span", { class: "ch-kind" }, c.word),
    h("span", { class: "ch-what" }, h("span", { class: "ch-text" }, c.text), h("span", { class: "ch-cause" }, c.cause)),
    h("span", { class: "ch-age", title: c.ageTip }, c.age));
  }

  function renderEmpty() {
    body.hidden = true;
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

  const rowOf = (id) => (id == null ? null : list.querySelector(`[data-id="${CSS.escape(`change:${id}`)}"]`));

  /** The keyboard goes from row to row; return then presses the row it is on. */
  function move(d) {
    const rows = [...list.querySelectorAll(".ch-row")];
    const i = rows.indexOf(rowOf(at));
    rows[i < 0 ? (d > 0 ? 0 : rows.length - 1) : Math.max(0, Math.min(rows.length - 1, i + d))]?.focus();
  }
  const paneKeys = { j: () => move(1), k: () => move(-1) };

  return {
    el,
    setData(next) {
      if ("copy" in next) copy = next.copy;
      if ("meta" in next) meta = next.meta;
      if ("changes" in next) sec = next.changes;
      render();
    },
    show() { el.hidden = false; setShown("changes", true); keys.setPaneKeys(paneKeys); if (stale) render(); },
    hide() { el.hidden = true; if (!sec) stale = true; setShown("changes", false); clearTimeout(waitTimer); api.hover(""); },
    capture: () => ({ row: at, terms: hdr.isOpen(), scroll: scroll.scrollTop }),
    restore(s) {
      if (!s) return;
      if (s.terms) hdr.update({ open: true });
      render();
      if (s.scroll) scroll.scrollTop = s.scroll;
      at = s.row ?? null;
    },
    applyScope: () => { scroll.scrollTop = 0; return "changes"; },
    selected: () => null,
    api: {
      state: () => ({ rows: (sec?.rows ?? []).map((c) => c.id), unseen: (sec?.rows ?? []).filter((c) => c.unseen).map((c) => c.id) }),
      openTerms: (on) => hdr.update({ open: on }),
    },
    destroy() { clearTimeout(waitTimer); el.remove(); },
  };
}
