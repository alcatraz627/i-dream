// The library stamp on the ledger: how many full cycles ran in the last
// seven days, the same count the caption under the cycle track gives. It lands once as the pane opens and again when the owner reaches
// for the ledger, then rests (Q3: motion plays, then stops).

import { s, clear, fill } from "../../engine/dom.js";

export const flair = {
  mount(el, api) {
    const stamp = s("svg", { class: "stamp thump", viewBox: "0 0 100 100", role: "img" });
    el.append(stamp);
    let lastPlay = performance.now();
    const replay = () => {
      if (api.reducedMotion() || performance.now() - lastPlay < 3000) return;
      lastPlay = performance.now();
      stamp.classList.remove("thump");
      void stamp.getBoundingClientRect();
      stamp.classList.add("thump");
    };
    el.addEventListener("mouseenter", replay);
    el.addEventListener("focusin", replay);
    return {
      update(flow) {
        const st = flow?.stamp;
        if (!st) return;
        stamp.setAttribute("aria-label", `${st.n} full cycles in ${st.days} days`);
        fill(stamp, 
          s("circle", { cx: 50, cy: 50, r: 46, fill: "none", stroke: "currentColor", "stroke-width": 3 }),
          s("circle", { cx: 50, cy: 50, r: 38, fill: "none", stroke: "currentColor", "stroke-width": 1.2 }),
          s("path", { id: "st-arc", d: "M 18 50 A 32 32 0 0 1 82 50", fill: "none" }),
          s("path", { id: "st-arc2", d: "M 16 54 A 34 34 0 0 0 84 54", fill: "none" }),
          s("text", { class: "st-arc" }, s("textPath", { href: "#st-arc", startOffset: "50%", "text-anchor": "middle" }, "CYCLES")),
          s("text", { class: "st-arc" }, s("textPath", { href: "#st-arc2", startOffset: "50%", "text-anchor": "middle" }, `IN ${st.days} DAYS`)),
          s("text", { class: "st-n", x: 50, y: 61, "text-anchor": "middle" }, String(st.n)),
        );
      },
      destroy() { el.removeEventListener("mouseenter", replay); el.removeEventListener("focusin", replay); stamp.remove(); },
    };
  },
};
