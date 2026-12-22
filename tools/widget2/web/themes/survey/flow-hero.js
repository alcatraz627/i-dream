import { h, s, fill } from "../../engine/dom.js";

const WIDTH = 700;
const HEIGHT = 320;
const GROUND = 267;
const xAt = (i) => 65 + i * 95;

function ridge(points) {
  return points.slice(1).reduce((d, [x, y], i) => {
    const [prevX, prevY] = points[i];
    const mid = (x + prevX) / 2;
    return d + ` C ${mid} ${prevY} ${mid} ${y} ${x} ${y}`;
  }, `M ${points[0].join(" ")}`);
}

export const flowHero = {
  mount(el) {
    el.classList.add("survey-profile");
    const heading = h("div", { class: "survey-section" }, "From signals to effect");
    const profile = s("svg", { viewBox: `0 0 ${WIDTH} ${HEIGHT}`, preserveAspectRatio: "none", "aria-hidden": "true" });
    const stakes = h("div", { class: "survey-stakes" });
    el.append(profile, heading, stakes);
    let buttons = [];

    return {
      attach(next) { buttons = next; stakes.replaceChildren(...buttons); },
      update(stages, flow, view) {
        const peak = Math.max(1, ...stages.map((st) => st.n));
        const pts = stages.map((st, i) => [xAt(i), GROUND - 168 * Math.sqrt(st.n / peak)]);
        const d = ridge([[12, GROUND], ...pts, [WIDTH - 12, GROUND]]);
        const area = d + ` L ${WIDTH - 12} ${GROUND} H 12 Z`;
        fill(profile,
          s("defs", {},
            s("linearGradient", { id: "survey-elevation", x1: 0, x2: 0, y1: 1, y2: 0 },
              s("stop", { offset: 0, "stop-opacity": .04 }),
              s("stop", { offset: 1, "stop-opacity": .30 }))),
          [67, 107, 147, 187, 227, GROUND].map((y, i) => s("path", {
            class: ["survey-grid", i % 3 === 2 && "index"], d: `M 12 ${y} H ${WIDTH - 12}`,
          })),
          s("path", { d: area, fill: "url(#survey-elevation)" }),
          s("path", { d, class: "survey-ridge" }),
          pts.map(([x, y], i) => {
            const dry = stages[i].n === 0;
            const effect = stages[i].key === "effect";
            return s("g", { class: ["survey-stake", dry && "dry", effect && "effect"] },
              s("path", { d: `M ${x} ${GROUND} V ${y}` }),
              dry ? s("circle", { cx: x, cy: y, r: 6 })
                : s("polygon", { points: `${x},${y - 5} ${x - 5},${y + 4} ${x + 5},${y + 4}` }));
          }));

        buttons.forEach((b, i) => {
          const st = stages[i];
          if (!st) return;
          const [x, y] = pts[i];
          b.style.setProperty("--stake-x", `${x / WIDTH * 100}%`);
          b.style.setProperty("--stake-y", String(y / HEIGHT));
          b.classList.toggle("unranged", !!view.range && !st.ranged);
          b.classList.toggle("edge-l", i < 2);
          b.classList.toggle("edge-r", i >= stages.length - 2);
          b.classList.toggle("dry", st.key === "landed" && st.n === 0);
          // The mock's chips under a stage name: nothing armed yet, and whether the fixes beat no fix.
          const state = st.key === "landed" && st.n === 0 ? "none yet" : st.key === "effect" ? (st.state ?? "") : "";
          fill(b,
            h("span", { class: "survey-reading" },
              h("span", { class: "lab" }, st.noun),
              h("span", { class: "num", data: { role: "headline" } }, st.n)),
            h("span", { class: "cap" }, st.key === "associations" ? "Links" : st.name),
            state ? h("span", { class: ["stake-state", st.key === "effect" ? "unmeasured" : "dry"] }, state) : null,
            h("span", { class: "pop", role: "presentation" },
              h("b", {}, `${st.name} · ${st.n} ${st.noun}`),
              st.lines.map((line) => h("span", { class: "pop-line" }, line)),
              st.ageTip ? h("span", { class: "pop-line" }, st.ageTip) : null,
              h("span", { class: "pop-go" }, "Click or press Return to open")));
        });
      },
      destroy() { profile.remove(); heading.remove(); stakes.remove(); el.classList.remove("survey-profile"); },
    };
  },
};
