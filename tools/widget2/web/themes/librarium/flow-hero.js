// The librarian's day ledger: seven ruled columns, one per stage, each with
// today's headline number and noun, and a red thread through them whose
// beads swell with the number. The thread goes dashed into Effect, which is
// moved, not measured. Hovering or focusing a column opens its card.

import { h, s, clear, fill } from "../../engine/dom.js";

const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
const DAYS = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MIX = { done: "var(--ok)", open: "var(--accent)" };

export const flowHero = {
  mount(el, api) {
    el.classList.add("ledger");
    const lhead = h("div", { class: "lhead" });
    const cols = h("div", { class: "cols" });
    const thread = s("svg", { class: "thread-svg", "aria-hidden": "true" });
    el.append(lhead, cols, thread);
    let buttons = [], stages = [], flow = null, view = {}, first = true;

    /** Keeps the line under Filed on the page: moved left when it would run off, on two lines when it is wider than that leaves. */
    function fitLabel(label, W) {
      if (!label) return;
      // Read from the page, since a zoomed page and its drawing measure text in different pixels.
      const k = thread.getBoundingClientRect().width / W || 1;
      const x = +label.getAttribute("x"), long = (t) => t.getBoundingClientRect().width / k / 2 + 8;
      if (x + long(label) <= W) return;
      const parts = label.textContent.split(" · "), half = Math.ceil(parts.length / 2);
      fill(label, ...[parts.slice(0, half), parts.slice(half)].map((p, i) => s("tspan", { x, dy: i ? "1.35em" : 0 }, p.join(" · "))));
      const wide = Math.max(...[...label.children].map(long)), at = Math.max(wide, Math.min(x, W - wide));
      for (const t of label.children) t.setAttribute("x", at);
    }

    function drawThread() {
      const W = cols.clientWidth;
      // Not laid out yet (the pane is hidden): the entrance waits for a real draw.
      if (!W || !stages.length) return;
      const cw = W / stages.length, y = 166;
      const xs = stages.map((_, i) => cw * i + cw / 2);
      const r = stages.map((st) => 4 + Math.log10(st.n + 1) * 3.2);
      const yy = (i) => y + (i % 2 ? 5 : -5);
      const kids = [s("path", { class: ["thread-path", first && "draw"], d: `M -14 ${yy(0)} L ${xs[0]} ${yy(0)}`, "stroke-width": 3 })];
      for (let i = 0; i < stages.length - 1; i++) {
        const last = i === stages.length - 2;
        const w = i < 4 ? 3 : i === 4 ? 2.2 : 1.6;
        kids.push(s("path", {
          class: ["thread-path", !last && first && "draw", last && "unmeasured"], style: first ? `animation-delay:${0.1 + i * 0.12}s` : null,
          d: `M ${xs[i]} ${yy(i)} C ${xs[i] + cw * 0.5} ${yy(i)}, ${xs[i + 1] - cw * 0.5} ${yy(i + 1)}, ${xs[i + 1]} ${yy(i + 1)}`, "stroke-width": w,
        }));
      }
      stages.forEach((st, i) => kids.push(s("circle", {
        class: ["bead", first && "pop", !st.ranged && view.range && "unranged", i === stages.length - 1 && "unmeasured"],
        cx: xs[i], cy: yy(i), r: r[i].toFixed(1), style: first ? `animation-delay:${0.2 + i * 0.12}s` : null,
      })));
      // The proposals filed from your answers, by where each stands, under Filed.
      const fi = stages.findIndex((st) => st.key === "filed");
      const mix = flow?.filedMix ?? [];
      const tot = flow?.filedTotal ?? 0;
      if (fi >= 0 && tot > 0) {
        const bw = Math.min(80, cw - 24);
        let x = xs[fi] - bw / 2;
        for (const m of mix) {
          const w = (bw * m.count) / tot;
          kids.push(s("rect", { x, y: y + 30, width: Math.max(0, w - 1.5), height: 5, rx: 1.5, fill: MIX[m.status] ?? "var(--text-3)" },
            s("title", {}, `${m.count} ${m.status}`)));
          x += w;
        }
        kids.push(s("text", { class: "mix-label", x: xs[fi], y: y + 50, "text-anchor": "middle" }, flow.filedLine));
      }
      fill(thread, ...kids);
      fitLabel(thread.querySelector(".mix-label"), W);
      first = false;
    }

    function paint(b, st, i) {
      const ranged = !st.ranged && view.range;
      b.classList.toggle("unranged", !!ranged);
      fill(b, 
        h("span", { class: "cap" }, st.name),
        h("span", { class: "num", data: { role: "headline" } }, String(st.n)),
        h("span", { class: "lab" }, st.noun),
        st.age ? h("span", { class: "age", title: st.ageTip }, `${st.age} ago`) : h("span", { class: "age none" }, ranged ? "not ranged" : st.state ?? ""),
        h("span", { class: "pop", role: "presentation" },
          h("b", {}, `${st.name}: ${st.n} ${st.noun}`),
          st.lines.map((l) => h("span", { class: "pop-line" }, l)),
          st.ageTip ? h("span", { class: "pop-line pop-age" }, st.ageTip) : null,
          h("span", { class: "pop-go" }, "Click or press Return to open it")),
      );
    }

    const stop = api.observeResize(cols, () => drawThread());
    return {
      attach(btns) { buttons = btns; cols.replaceChildren(...btns); },
      update(next, f, v = {}) {
        stages = next; flow = f; view = v;
        const d = new Date(f.now);
        fill(lhead, h("b", {}, "day ledger"), h("span", { class: "day" }, String(d.getDate())), `${MONTHS[d.getMonth()]}, ${DAYS[d.getDay()]}`);
        buttons.forEach((b, i) => stages[i] && paint(b, stages[i], i));
        drawThread();
      },
      destroy() { stop(); el.classList.remove("ledger"); },
    };
  },
};
