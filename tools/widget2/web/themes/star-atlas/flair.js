// A comet makes one circuit when Flow opens, then leaves the chart still.

import { s } from "../../engine/dom.js";

export const flair = {
  mount(el, api) {
    const sky = s("svg", { class: "atlas-flair", viewBox: "0 0 600 600", "aria-hidden": "true" });
    const comet = s("g", { opacity: 0 }, s("path", { d: "M 256 122 Q 278 117 300 117" }),
      s("circle", { cx: 300, cy: 117, r: 3 }));
    const meteor = s("path", { class: "atlas-meteor", d: "M 90 110 l -28 16", opacity: 0 });
    sky.append(comet, meteor);
    el.append(sky);
    let played = false;
    let animation;

    return {
      update() {
        if (played || !el.getClientRects().length || api.reducedMotion() || el.closest(".still")) return;
        played = true;
        animation = api.animate((p) => {
          comet.setAttribute("transform", `rotate(${360 * p} 300 300)`);
          comet.setAttribute("opacity", String(Math.min(1, p * 12, (1 - p) * 8)));
          const streak = Math.max(0, Math.min(1, (p - .54) * 6));
          meteor.setAttribute("transform", `translate(${-36 * streak} ${20 * streak})`);
          meteor.setAttribute("opacity", String(.75 * Math.sin(streak * Math.PI)));
        }, 2800);
      },
      destroy() { animation?.cancel(); sky.remove(); },
    };
  },
};
