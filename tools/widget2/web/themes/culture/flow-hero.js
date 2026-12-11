import { h, s, fill } from "../../engine/dom.js";

const CENTRE = 300;
const ORBIT = 159;
const STAIN = {
  signals: "--c-architecture", patterns: "--c-approach", associations: "--c-user-preference",
  findings: "--c-domain", filed: "--c-tool-use", landed: "--ok", effect: "--warn",
};
const FILED_INK = { done: "--ok", open: "--warn", rejected: "--err" };

function circle(r, cls) {
  return s("circle", { cx: CENTRE, cy: CENTRE, r, class: cls });
}

function drawHealing(el, flow, effect) {
  fill(el, h("h2", { class: "card-title" }, "Healing"),
    h("div", { class: "culture-filed-legend" }, flow.filedMix.map((m) =>
      h("span", { style: { "--ink": `var(${FILED_INK[m.status] ?? "--text-3"})` } }, h("i"), `${m.count} ${m.status}`))),
    flow.filedTotal > 0 ? h("div", { class: "culture-filed-bar", "aria-hidden": "true" }, flow.filedMix.map((m) =>
      h("i", { style: { flex: String(m.count), background: `var(${FILED_INK[m.status] ?? "--text-3"})` } }))) : null,
    effect ? h("p", { class: "culture-effect" }, h("b", {}, effect.n), " ", effect.noun) : null);
}

export const flowHero = {
  mount(el) {
    el.classList.add("culture-hero");
    const plate = h("div", { class: "culture-organism" });
    const dish = s("svg", { viewBox: "0 0 600 600", class: "culture-dish", "aria-hidden": "true" },
      s("defs", {},
        s("radialGradient", { id: "culture-field" },
          s("stop", { offset: 0, class: "field-core" }),
          s("stop", { offset: 1, class: "field-rim" })),
        s("radialGradient", { id: "culture-cytoplasm" },
          s("stop", { offset: 0, "stop-opacity": .10 }),
          s("stop", { offset: .65, "stop-opacity": .03 }),
          s("stop", { offset: 1, "stop-opacity": .22 }))),
      circle(278, "culture-aperture"),
      circle(267, "culture-grain"),
      s("g", { class: "culture-membrane" },
        circle(181, "culture-wall"),
        circle(186, "culture-wall-outer")),
      circle(ORBIT, "culture-current"),
      circle(86, "culture-nucleus"),
      circle(69, "culture-nucleus-ring"));
    const centre = h("div", { class: "culture-cycle-stamp" });
    const stages = h("div", { class: "culture-organelles" });
    const healing = h("section", { class: "card culture-healing" });
    plate.append(dish, centre, stages);
    el.append(plate, healing);
    let buttons = [];

    return {
      attach(next) { buttons = next; stages.replaceChildren(...next); },
      update(stages, flow, view) {
        const max = Math.max(1, ...stages.map((st) => st.n));
        for (const [i, st] of stages.entries()) {
          const b = buttons[i];
          if (!b) continue;
          const a = i * Math.PI * 2 / stages.length - Math.PI / 2;
          const x = Math.cos(a), y = Math.sin(a);
          const gap = st.key === "effect" || (st.key === "landed" && st.n === 0);
          b.style.setProperty("--cell-x", `${50 + ORBIT / 6 * x}%`);
          b.style.setProperty("--cell-y", `${50 + ORBIT / 6 * y}%`);
          b.style.setProperty("--cell-size", `${8.6 + Math.sqrt(st.n / max) * 5.1}cqw`);
          b.style.setProperty("--stain", `var(${gap ? "--warn" : STAIN[st.key] ?? "--accent"})`);
          b.classList.toggle("cell-west", x < -.25);
          b.classList.toggle("cell-east", x > .25);
          b.classList.toggle("cell-low", y > .25);
          b.classList.toggle("unranged", !!view.range && !st.ranged);
          fill(b,
            h("span", { class: "culture-organelle-body" }, h("i", { "aria-hidden": "true" }),
              h("span", { class: "num", data: { role: "headline" } }, st.n)),
            h("span", { class: "culture-organelle-label" },
              h("b", {}, st.key === "associations" ? "Links" : st.name), h("span", {}, st.noun)),
            h("span", { class: "pop", role: "presentation" },
              h("b", {}, `${st.name} · ${st.n} ${st.noun}`),
              st.lines.map((line) => h("span", { class: "pop-line" }, line)),
              st.ageTip ? h("span", { class: "pop-line" }, st.ageTip) : null,
              h("span", { class: "pop-go" }, "Click or press Return to open")));
        }
        fill(centre, flow.stamp ? [h("b", {}, flow.stamp.n), h("span", {}, `Full cycles in ${flow.stamp.days} days`)] : null);
        drawHealing(healing, flow, stages.find((st) => st.key === "effect"));
      },
      destroy() { plate.remove(); healing.remove(); el.classList.remove("culture-hero"); },
    };
  },
};
