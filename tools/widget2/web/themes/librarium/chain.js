// Threads and pigeonholes: each finding is a card on the left, its thread
// runs to the pigeonhole it landed in (shaped by the landing state), and on
// to what moved on its slug. A finding with no slug ends in a loose thread.
// Hovering or focusing a row pulls its thread taut and dims the rest.
//
// Each thread is drawn inside the gap it crosses, as a cell of the row's own
// grid, so it moves with the cards and never needs measuring.

import { h, s, clear, fill } from "../../engine/dom.js";

const HOLE = { answered: "answered", awaiting: "waiting on you", "page-closed": "page closed", "never-paged": "never paged" };

/** A thread across one gap: taut, or loose and trailing off when it leads nowhere. */
const thread = (loose) => s("svg", { class: ["thread", loose && "loose"], viewBox: "0 0 30 40", preserveAspectRatio: "none", "aria-hidden": "true" },
  s("path", { d: loose ? "M 0 20 C 10 20, 14 24, 22 30" : "M 0 20 C 10 20, 20 20, 30 20" }));

export const chain = {
  mount(el, api) {
    el.classList.add("threads");
    const list = h("div", { class: "chain-rows" });
    el.append(list);

    function cell(i, key, node) { node.dataset.row = String(i); node.dataset.cell = key; return node; }

    function rowEl(row, i) {
      const f = row.finding, l = row.landing, e = row.effect;
      const state = HOLE[l.state] ? l.state : "plain";
      return h("div", { class: "crow", data: { row: String(i), id: `chain:${row.id}` },
        on: { mouseenter: () => light(i), mouseleave: () => light(-1) } },
        cell(i, "finding", h("button", { class: "cfind", title: f.text },
          h("span", { class: "t" }, f.text), h("span", { class: "k" }, f.sub),
          h("span", { class: "full", role: "presentation" }, f.text))),
        thread(false),
        cell(i, "landing", h("button", { class: ["chole", `st-${state}`, `tone-${l.tone}`], title: l.sub },
          h("b", {}, l.text), h("span", {}, l.sub))),
        thread(!e.dest),
        e.dest
          ? cell(i, "effect", h("button", { class: ["ceff", `tone-${e.tone}`], title: e.sub }, h("b", {}, e.text), h("span", {}, e.sub)))
          : cell(i, "effect", h("div", { class: "ceff none" }, h("span", {}, e.text), e.sub ? h("span", { class: "sub" }, e.sub) : null)),
      );
    }

    function light(i) {
      el.classList.toggle("hov", i >= 0);
      for (const r of list.children) r.classList.toggle("hi", +r.dataset.row === i);
    }

    return {
      render(next) { fill(list, ...next.map(rowEl)); },
      update(_, focus) { light(focus?.row ?? -1); },
      destroy() { el.classList.remove("threads"); clear(el); },
    };
  },
};
