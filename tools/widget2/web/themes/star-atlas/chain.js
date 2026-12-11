// Each entry in the night log traces a finding through its destination to its measured effect.

import { h, clear, fill } from "../../engine/dom.js";

export const chain = {
  mount(el) {
    el.classList.add("atlas-log");
    const list = h("div", { class: "atlas-log-rows" });
    el.append(list);
    let hover = -1;
    let focus = -1;

    function highlight() {
      const active = hover >= 0 ? hover : focus;
      list.classList.toggle("has-active", active >= 0);
      for (const r of list.children) r.classList.toggle("is-active", +r.dataset.row === active);
    }

    function row(entry, i) {
      const { finding, landing, effect } = entry;
      return h("div", { class: "atlas-log-row crow", data: { row: String(i), id: `chain:${entry.id}` },
        on: { mouseenter: () => { hover = i; highlight(); }, mouseleave: () => { hover = -1; highlight(); } } },
        h(finding.dest ? "button" : "span", { class: "atlas-finding", data: { row: i, cell: "finding" }, title: finding.text },
          h("span", { class: "atlas-finding-text" }, finding.text), h("small", {}, finding.sub)),
        h("span", { class: "atlas-track-star", "aria-hidden": "true" }, "✦"),
        h("span", { class: "atlas-log-rule", "aria-hidden": "true" }),
        h(landing.dest ? "button" : "span", { class: ["chole", `st-${landing.state}`, `tone-${landing.tone}`], data: { row: i, cell: "landing" }, title: landing.sub },
          h("b", {}, landing.text), h("small", {}, landing.sub)),
        h("span", { class: ["atlas-log-rule", !effect.dest && "unmeasured"], "aria-hidden": "true" }),
        h(effect.dest ? "button" : "span", { class: ["ceff", `tone-${effect.tone}`, !effect.dest && "none"], data: { row: i, cell: "effect" }, title: effect.sub },
          h("b", {}, effect.text), h("small", {}, effect.sub)));
    }

    return {
      render(rows) { hover = -1; fill(list, ...rows.map(row)); highlight(); },
      update(_, cursor) { focus = cursor?.row ?? -1; highlight(); },
      destroy() { el.classList.remove("atlas-log"); clear(el); },
    };
  },
};
