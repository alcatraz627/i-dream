import { h, fill } from "../../engine/dom.js";

const fraction = (t, from, to) => Math.min(1, Math.max(0, (t - from) / (to - from)));

export const cycleTrack = {
  mount(el) {
    el.classList.add("survey-weather");
    const scale = h("div", { class: "weather-scale", "aria-hidden": "true" });
    const field = h("div", { class: "weather-field" });
    const ranged = h("i", { class: "weather-range", hidden: true });
    const drag = h("i", { class: "weather-range drag", hidden: true });
    el.append(scale, field);
    let flow;
    let marks = [];
    let from = 0;
    let to = 1;
    const pos = (t) => fraction(t, from, to);

    function paintBand(node, span) {
      node.hidden = !span;
      if (!span) return;
      node.style.left = `${pos(span.from) * 100}%`;
      node.style.width = `${(pos(span.to) - pos(span.from)) * 100}%`;
    }

    return {
      update(view) {
        if (view.flow && flow !== view.flow) {
          flow = view.flow;
          from = flow.window.from;
          to = Math.max(from + 1, flow.window.to);
          fill(scale, flow.days.filter((d) => d.t >= from && d.t <= to)
            .map((d) => h("span", { style: { left: `${pos(d.t) * 100}%` } }, d.label.split(" ")[0])));
          const days = flow.days.map((day, i) => {
            const end = flow.days[i + 1]?.t ?? to;
            return h("div", {
              class: "slip-row", "aria-hidden": "true",
              style: { left: `${pos(day.t) * 100}%`, width: `${100 * (pos(end) - pos(day.t))}%` },
            }, h("div", { class: "line" }));
          });
          marks = flow.cycles.map((c) => ({
            id: c.id,
            // Height carries the engine's mark depth, with a separate ink for runs.
            el: h("span", {
              class: ["weather-mark", c.kind === "reader" && "reader", c.produced && "produced"],
              data: { cycle: c.id, id: `cycle:${c.id}` },
              style: { left: `${pos(c.t) * 100}%`, height: `${8 + 5 * Math.min(5, Math.max(0, Number(c.depth) || 0))}px` },
            }),
          }));
          fill(field, days, ranged, drag, marks.map((m) => m.el));
        }
        for (const { id, el: mark } of marks) {
          mark.classList.toggle("picked", id === view.picked);
          mark.classList.toggle("hov", id === view.hover);
        }
        paintBand(ranged, view.range);
        paintBand(drag, view.drag);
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
        const r = field.getBoundingClientRect();
        return flow && r.width ? Math.round(from + (to - from) * fraction(x + host.left, r.left, r.right)) : null;
      },
      destroy() { scale.remove(); field.remove(); el.classList.remove("survey-weather"); },
    };
  },
};
