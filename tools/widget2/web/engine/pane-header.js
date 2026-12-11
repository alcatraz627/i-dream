// Every pane's header: title, the "about this view" toggle, chips, and one
// status line; open, the longer explanation and the pane's terms. The words
// come from Swift's copy table, so the probe's one-sentence check keeps one
// source.

import { h, clear, fill, icon } from "./dom.js";

export function mount(el, paneId, api) {
  let open = false;
  let copy = null;
  let status = "";
  let chips = [];
  const head = h("div", { class: "phead" });
  const body = h("div", { class: "pterms", hidden: true });
  const line = h("div", { class: "pstatus" });
  el.append(head, line, body);

  function render() {
    const c = copy?.panes?.[paneId];
    fill(head, 
      h("h1", { class: "ptitle" }, c?.title ?? paneId),
      h("button", { class: "about linkish", "aria-expanded": String(open), data: { act: "about" },
        on: { click: () => { open = !open; render(); api.changed?.(); } } }, icon("help", 13), open ? "hide" : "about this view"),
      h("span", { class: "pchips" }, chips.map((ch) => h("span", { class: ["chip", ch.tone && `chip-${ch.tone}`], title: ch.title ?? null },
        h("i", { class: "d" }), ch.text))),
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
    destroy() { el.remove(); },
  };
}
