import { h, s } from "../../engine/dom.js";

export const SUMMIT = .7;
/** A map stage shorter than this (the minimum window) gets a small compass with no caption. */
export const COMPACT = 330;

export function controls(stage, api) {
  let target = null;
  let graph;
  const dial = s("svg", { viewBox: "0 0 52 52", "aria-hidden": "true" },
    s("circle", { cx: 26, cy: 26, r: 24 }),
    s("path", { class: "survey-ticks", d: "M26 5v5m0 32v5M5 26h5m32 0h5" }));
  const needle = s("g", {},
    s("path", { class: "survey-needle-tail", d: "M26 26l-4 3 4 14 4-14Z" }),
    s("path", { class: "survey-needle-tip", d: "M26 9l-4 17 4 3 4-3Z" }));
  dial.append(needle);
  const button = h("button", {
    type: "button", class: "survey-compass", title: "Open the newest summit",
    "aria-label": "Open the newest summit", hidden: true,
    on: { click: () => { if (target) api.select(target.id); } },
  }, dial, h("span", {}, "Newest summit"));
  stage.append(button);
  return {
    update(v) {
      if (graph !== v.g) {
        graph = v.g;
        target = null;
        for (const n of graph.nodes) {
          if (n.strength < SUMMIT) continue;
          const seen = n.firstSeen ?? "";
          const current = target?.firstSeen ?? "";
          if (!target || seen > current || (seen === current && n.strength > target.strength)) target = n;
        }
        button.hidden = !target;
      }
      if (!target) return;
      const [x, y] = v.toS(target.x, target.y);
      const degrees = Math.atan2(x - v.W / 2, v.H / 2 - y) * 180 / Math.PI;
      needle.setAttribute("transform", `rotate(${degrees} 26 26)`);
    },
    destroy() { button.remove(); target = null; graph = null; },
  };
}
