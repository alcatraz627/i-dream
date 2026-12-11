import { h } from "../../engine/dom.js";

const DURATION = 2900;
const OBJECTIVES = [[4, 1], [10, 2.5], [40, 8]];
const pulses = new WeakMap();

export const pulseFor = (graph) => pulses.get(graph);

export const flair = {
  mount(el, api) {
    let played = false;
    let last = -Infinity;
    let animation;

    function play() {
      if (!el.getClientRects().length || api.reducedMotion() || el.closest(".still")) return;
      const now = performance.now();
      if (now - last < DURATION) return;
      played = true;
      last = now;
      animation?.cancel();
      animation = api.animate((p) => {
        el.style.setProperty("--culture-breath-scale", String(1 + .042 * Math.sin(Math.PI * p)));
        el.style.setProperty("--culture-current-shift", String(-64 * p));
      }, DURATION);
    }

    el.addEventListener("mouseenter", play);
    el.addEventListener("focusin", play);
    return {
      update() { if (!played) play(); },
      destroy() {
        animation?.cancel();
        el.removeEventListener("mouseenter", play);
        el.removeEventListener("focusin", play);
        el.style.removeProperty("--culture-breath-scale");
        el.style.removeProperty("--culture-current-shift");
      },
    };
  },
};

export function controls(stage, api) {
  let view;
  let last = -Infinity;
  let animation;
  let entered = false;
  const turret = h("div", { class: "culture-turret", role: "group", "aria-label": "Microscope objectives" },
    OBJECTIVES.map(([label, multiplier]) => h("button", {
      type: "button", title: `Switch to the ${label}× objective`,
      "aria-label": `${label}× objective`, "aria-pressed": "false",
      on: { click: () => api.objective(multiplier) },
    }, `${label}×`)));
  stage.append(turret);

  function play() {
    if (!view || !api.redrawOverlay || api.reducedMotion() || stage.closest(".still")) return;
    if (!view.g.nodes.some((n) => n.trend === "new" && view.shown(n.i))) return;
    const now = performance.now();
    if (now - last < DURATION) return;
    entered = true;
    last = now;
    animation?.cancel();
    const graph = view.g;
    animation = api.animate((p) => {
      if (p >= 1) pulses.delete(graph);
      else pulses.set(graph, p);
      api.redrawOverlay();
    }, DURATION);
  }

  stage.addEventListener("mouseenter", play);
  stage.addEventListener("focusin", play);
  return {
    update(next) {
      if (view && next.g !== view.g) animation?.cancel();
      view = next;
      if (next.fitK > 0) {
        const ratio = next.k / next.fitK;
        for (const [i, [, power]] of OBJECTIVES.entries()) {
          const active = Math.abs(ratio - power) / power < .12;
          turret.children[i].setAttribute("aria-pressed", String(active));
        }
      }
      if (!entered) play();
    },
    hide() {
      animation?.cancel();
      entered = false;
    },
    destroy() {
      animation?.cancel();
      stage.removeEventListener("mouseenter", play);
      stage.removeEventListener("focusin", play);
      turret.remove();
      view = null;
    },
  };
}
