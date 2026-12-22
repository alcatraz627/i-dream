// Every pane's header: title, the "about this view" toggle, chips, and one
// status line; open, the longer explanation, the pane's terms and its keys.
// The words come from Swift's copy table, so the probe's one-sentence check
// keeps one source; the keys come from the table the key handler sits beside.

import { h, clear, fill, icon } from "./dom.js";
import { keysFor } from "./keys.js";

/** What is broken, by the pane that explains it; every header shows its own pane's. */
let broken = [];
const mounted = new Set();
export function setBroken(rows) {
  if (JSON.stringify(rows ?? []) === JSON.stringify(broken)) return;
  broken = rows ?? [];
  for (const m of mounted) m();
}

export function mount(el, paneId, api) {
  let open = false;
  let copy = null;
  let status = "";
  let chips = [];
  const head = h("div", { class: "phead" });
  const body = h("div", { class: "pterms", hidden: true });
  const line = h("div", { class: "pstatus" });
  const wrong = h("div", { class: "pbroken", role: "status", hidden: true });
  el.append(head, line, wrong, body);
  function renderBroken() {
    const mine = paneId === "flow" ? [] : broken.filter((b) => b.dive?.pane === paneId);
    wrong.hidden = !mine.length;
    fill(wrong, mine.map((b) => h("p", {}, h("i", { class: "dot sev-bad" }), h("b", {}, b.title), h("span", {}, b.detail))));
  }
  mounted.add(renderBroken);
  renderBroken();

  function render() {
    const c = copy?.panes?.[paneId];
    fill(head, 
      h("h1", { class: "ptitle" }, c?.title ?? paneId),
      h("button", { class: "about linkish", "aria-expanded": String(open), title: open ? "Hide the explanation" : "What this view shows, its terms and its keys", data: { act: "about" },
        on: { click: () => { open = !open; render(); api.changed?.(); } } }, icon("help", 13), open ? "hide" : "about this view"),
      h("span", { class: "pchips" }, chips.map((ch) => h(ch.onClick ? "button" : "span", {
        class: ["chip", ch.onClick && "chip-btn", ch.tone && `chip-${ch.tone}`], title: ch.title ?? null, on: ch.onClick ? { click: ch.onClick } : {},
      }, h("i", { class: "d" }), ch.text))),
    );
    const text = status || c?.line || "";
    line.textContent = text;
    line.title = text;
    line.hidden = !text;
    body.hidden = !open;
    clear(body);
    if (open && c) {
      if (c.more) body.append(h("p", { class: "pmore" }, c.more));
      body.append(h("dl", { class: "pglossary" }, (c.terms || []).map(([t, m]) => [h("dt", {}, t), h("dd", {}, m)])));
      body.append(h("div", { class: "pkeys", role: "list", "aria-label": "Keys" },
        keysFor(paneId).map(([k, what]) => h("span", { class: "pkey", role: "listitem" }, h("kbd", {}, k), what))));
    }
  }
  return {
    update(next) {
      if ("copy" in next) copy = next.copy;
      if ("status" in next) status = next.status;
      if ("chips" in next) chips = next.chips;
      if ("open" in next) open = next.open;
      render();
    },
    isOpen: () => open,
    destroy() { mounted.delete(renderBroken); el.remove(); },
  };
}
