// The cycle in words: the latest one, or the one the owner picked, with its
// own lines from the journal, and a way into Reader when it was a reader run.

import { h, clear, fill, icon } from "./dom.js";

export function mount(el, api) {
  const box = h("div", { class: "cycle-card" });
  el.append(box);
  return {
    update(c, picked) {
      const label = h("div", { class: "cc-label" }, picked ? "the cycle you picked" : "the latest cycle, in words");
      if (!c) { fill(box, label, h("div", { class: "cc-none" }, "no cycle in the journal's window")); return; }
      box.dataset.id = `cycle:${c.id}`;
      fill(box, label,
        h("div", { class: "cc-head" }, icon(c.kind === "reader" ? "reader" : "moon", 13), h("b", {}, c.title),
          h("span", { class: ["cc-verdict", c.produced ? "yes" : "no"] }, h("i", { class: "d" }), c.produced ? "produced" : "idle")),
        h("dl", { class: "cc-lines" }, c.lines.map(([k, v]) => [h("dt", {}, k), h("dd", {}, v)])),
        c.dive ? h("button", { class: "linkish cc-open", data: { act: "open-run" }, on: { click: () => api.follow({ dive: c.dive }) } }, icon("reader", 12), "Open this run in Reader") : null,
      );
    },
    destroy() { box.remove(); },
  };
}
