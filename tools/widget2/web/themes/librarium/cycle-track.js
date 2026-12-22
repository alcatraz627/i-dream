// The week as a date-due slip: one ruled line per day, a stamp per cycle at
// its time of day. A cycle that produced is inked, an idle one is faint, a
// reader run is double-ruled in the second ink. A picked range shades the
// lines it covers. The engine hit-tests the stamps through rects() and maps
// a drag to times through timeAt().

import { h, clear, fill } from "../../engine/dom.js";

const DAY = 86400000;

function lanes(cycles, gap) {
  // Stamps closer than their own width on one line step down a lane so none hides another.
  const out = new Map();
  const last = [];
  for (const c of cycles) {
    const f = ((c.t - c._day) / DAY);
    let lane = 0;
    while (last[lane] != null && f - last[lane] < gap) lane++;
    last[lane] = f;
    out.set(c.id, lane);
  }
  return out;
}

export const cycleTrack = {
  mount(el, api) {
    el.classList.add("slip");
    const head = h("div", { class: "slip-head" }, h("span", { class: "due" }, "date due"),
      h("span", { class: "hours" }, ["00", "06", "12", "18", ""].map((t, i) => h("i", { style: { left: `${i * 25}%` } }, t))));
    const rowsEl = h("div", { class: "slip-rows" });
    el.append(head, rowsEl);
    let flow = null;
    let rows = [];
    const stamps = new Map();

    function rebuild(f) {
      flow = f;
      stamps.clear();
      rows = f.days.map((d) => ({ day: d, line: null, band: null, drag: null, el: null }));
      clear(rowsEl);
      // A stamp is about 44 px and a line is what the day names leave; 0.2 stands in before layout.
      const wide = rowsEl.clientWidth - 64;
      const gap = wide > 60 ? Math.min(0.5, 46 / wide) : 0.2;
      for (const r of rows) {
        const mine = f.cycles.filter((c) => c.t >= r.day.t && c.t < r.day.t + DAY).map((c) => ({ ...c, _day: r.day.t }));
        const lane = lanes(mine, gap);
        const depth = Math.max(0, ...lane.values());
        r.band = h("i", { class: "band", hidden: true });
        r.drag = h("i", { class: "band drag", hidden: true });
        r.line = h("div", { class: "line", style: { height: `${24 + depth * 15}px` } }, r.band, r.drag,
          [0.25, 0.5, 0.75].map((x) => h("i", { class: "tick", style: { left: `${x * 100}%` } })),
          mine.map((c, i) => {
            const st = h("span", {
              class: ["ds", `k-${c.kind}`, c.produced ? "produced" : "idle"], data: { cycle: c.id, id: `cycle:${c.id}` },
              style: { left: `${((c.t - r.day.t) / DAY) * 100}%`, top: `${4 + lane.get(c.id) * 15}px`, "--r": `${((c.t / 6e4) % 7) - 3.5}deg`, animationDelay: `${0.3 + i * 0.06}s` },
            }, c.stamp);
            stamps.set(c.id, st);
            return st;
          }));
        r.el = h("div", { class: ["slip-row", r.day.today && "today"] }, h("span", { class: "dlabel" }, r.day.today ? `${r.day.label} · today` : r.day.label), r.line);
        rowsEl.append(r.el);
      }
    }

    function band(node, span) {
      if (!span) { node.hidden = true; return; }
      node.hidden = false;
      node.style.left = `${span[0] * 100}%`;
      node.style.width = `${(span[1] - span[0]) * 100}%`;
    }
    const cover = (rg, t) => {
      if (!rg) return null;
      const a = Math.max(rg.from, t), b = Math.min(rg.to, t + DAY);
      return b > a ? [(a - t) / DAY, (b - t) / DAY] : null;
    };

    return {
      update(v) {
        if (v.flow && v.flow !== flow) rebuild(v.flow);
        for (const [id, st] of stamps) {
          st.classList.toggle("picked", id === v.picked);
          st.classList.toggle("hov", id === v.hover);
        }
        for (const r of rows) { band(r.band, cover(v.range, r.day.t)); band(r.drag, cover(v.drag, r.day.t)); }
        el.classList.toggle("has-range", !!v.range);
      },
      rects() {
        const b = el.getBoundingClientRect();
        return [...stamps].map(([id, st]) => { const r = st.getBoundingClientRect(); return { id, x: r.left - b.left, y: r.top - b.top, w: r.width, h: r.height }; });
      },
      timeAt(x, y) {
        if (!rows.length) return null;
        const b = el.getBoundingClientRect();
        let row = rows[rows.length - 1];
        for (const r of rows) { const rr = r.el.getBoundingClientRect(); if (y < rr.bottom - b.top) { row = r; break; } }
        const lr = row.line.getBoundingClientRect();
        const f = Math.max(0, Math.min(1, (x - (lr.left - b.left)) / lr.width));
        return Math.round(row.day.t + f * (DAY - 1000));
      },
      destroy() { el.classList.remove("slip"); clear(el); },
    };
  },
};
