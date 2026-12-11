import { h, s, fill } from "../../engine/dom.js";

const WIDTH = 1000;
const BASE = 62;
const fraction = (t, from, to) => Math.min(1, Math.max(0, (t - from) / (to - from)));

export const cycleTrack = {
  mount(el) {
    el.classList.add("culture-breath");
    const plot = h("div", { class: "breath-plot" });
    const scale = h("div", { class: "breath-scale", "aria-hidden": "true" });
    const trace = s("svg", { viewBox: "0 0 1000 70", preserveAspectRatio: "none", "aria-hidden": "true" });
    const range = h("i", { class: "breath-range", hidden: true });
    const drag = h("i", { class: "breath-range drag", hidden: true });
    el.append(plot, scale);
    let flow;
    let from = 0;
    let to = 1;
    let marks = [];
    const pos = (t) => fraction(t, from, to);

    function paint(node, r) {
      node.hidden = !r;
      if (!r) return;
      node.style.left = `${pos(r.from) * 100}%`;
      node.style.width = `${(pos(r.to) - pos(r.from)) * 100}%`;
    }

    function rebuild(next) {
      flow = next;
      from = flow.window.from;
      to = Math.max(from + 1, flow.window.to);
      const days = flow.days.map((day, i) => {
        const end = flow.days[i + 1]?.t ?? to;
        return { label: day.label.split(" ")[0], left: pos(day.t) * 100, width: (pos(end) - pos(day.t)) * 100 };
      });
      fill(scale, days.map((d) => h("span", { style: { left: `${d.left}%`, width: `${d.width}%` } }, d.label)));
      const pulses = [...flow.cycles].sort((a, b) => a.t - b.t).map((c) => ({ c, x: 8 + 984 * pos(c.t) }));
      let curve = `M0 ${BASE}`;
      marks = pulses.map(({ c, x }, i) => {
        const prev = pulses[i - 1]?.x ?? 0, nextX = pulses[i + 1]?.x ?? WIDTH;
        const left = x - Math.min(36, (x - prev) / 2);
        const right = x + Math.min(36, (nextX - x) / 2);
        const y = c.kind === "reader" ? 28 : c.produced ? 14 : 45;
        curve += ` H${left} C${(left + x) / 2} ${BASE} ${(left + x) / 2} ${y} ${x} ${y}`
          + ` C${(right + x) / 2} ${y} ${(right + x) / 2} ${BASE} ${right} ${BASE}`;
        return { id: c.id, el: h("i", {
          class: ["breath-mark", c.kind === "reader" && "reader", c.produced && "produced"],
          data: { cycle: c.id, id: `cycle:${c.id}` },
          style: { left: `${x / 10}%`, top: `${y / .7}%` },
        }) };
      });
      curve += ` H${WIDTH}`;
      fill(trace, s("path", { d: curve + ` V70 H0 Z`, class: "breath-area" }), s("path", { d: curve, class: "breath-trace" }));
      fill(plot,
        days.map((d) => h("div", { class: "slip-row", "aria-hidden": "true", style: { left: `${d.left}%`, width: `${d.width}%` } },
          h("div", { class: "line" }))),
        range, drag, trace, marks.map((m) => m.el));
    }

    return {
      update(view) {
        if (view.flow && flow !== view.flow) rebuild(view.flow);
        for (const { id, el: mark } of marks) {
          mark.classList.toggle("picked", id === view.picked);
          mark.classList.toggle("hov", id === view.hover);
        }
        paint(range, view.range);
        paint(drag, view.drag);
      },
      rects() {
        const host = el.getBoundingClientRect();
        return marks.map(({ id, el: mark }) => {
          const r = mark.getBoundingClientRect();
          return { id, x: r.left - host.left, y: r.top - host.top, w: r.width, h: r.height };
        });
      },
      timeAt(x) {
        const host = el.getBoundingClientRect();
        const r = plot.getBoundingClientRect();
        return flow && r.width ? Math.round(from + (to - from) * fraction(x + host.left, r.left, r.right)) : null;
      },
      destroy() { plot.remove(); scale.remove(); el.classList.remove("culture-breath"); },
    };
  },
};
