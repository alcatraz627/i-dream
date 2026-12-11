// The orrery puts the week's stages on one orbit, with a gap at an empty Landed stage.

import { h, s, clear, fill } from "../../engine/dom.js";

const CENTER = 300;
const ORBIT = 183;
const TURN = Math.PI * 2;
const STEP = TURN / 7;
const TOP = -Math.PI / 2;

function point(radius, angle) {
  return [CENTER + radius * Math.cos(angle), CENTER + radius * Math.sin(angle)];
}

function arc(radius, start, end) {
  return `M ${point(radius, start).join(" ")} A ${radius} ${radius} 0 0 1 ${point(radius, end).join(" ")}`;
}

function ring(r, className) {
  return s("circle", { cx: CENTER, cy: CENTER, r, class: className });
}

export const flowHero = {
  mount(el) {
    el.classList.add("atlas-hero");
    const chart = s("svg", { class: "atlas-dial", viewBox: "0 0 600 600", "aria-hidden": "true" });
    const stations = h("div", { class: "atlas-stations" });
    const summary = h("div", { class: "atlas-summary" });
    const detail = h("div", { class: "atlas-tip pop", role: "presentation", hidden: true });
    el.append(chart, stations, summary, detail);
    const scale = [
      ring(256, "atlas-paper-ring"),
      ring(252, "atlas-paper-ring"),
      ring(238, "atlas-scale"),
    ];
    for (let i = 0; i < 120; i++) {
      const a = i * TURN / 120;
      const [x1, y1] = point(238, a);
      const [x2, y2] = point(i % 10 === 0 ? 231 : 235, a);
      scale.push(s("line", { class: "atlas-tick", x1, y1, x2, y2 }));
    }
    const dreamArc = "atlas-dream-arc";
    const healArc = "atlas-heal-arc";
    const legends = [
      s("path", { id: dreamArc, d: arc(207, -.81, .71), fill: "none" }),
      s("path", { id: healArc, d: `M ${point(207, 2.45).join(" ")} A 207 207 0 0 1 ${point(207, 3.90).join(" ")}`, fill: "none" }),
      s("text", { class: "atlas-arc-name" }, s("textPath", { href: `#${dreamArc}`, startOffset: "50%" }, "self-dream")),
      s("text", { class: "atlas-arc-name" }, s("textPath", { href: `#${healArc}`, startOffset: "50%" }, "self-heal")),
    ];
    chart.append(...scale, ...legends);
    const paths = s("g");
    chart.append(paths);
    let buttons = [];
    let current = [];
    let pointed = null;
    let focused = null;
    let lastDays;
    let lastGap;

    function showDetail() {
      const button = pointed ?? focused;
      const stage = button && current[buttons.indexOf(button)];
      detail.hidden = !stage;
      if (!stage) return;
      const i = buttons.indexOf(button);
      detail.classList.toggle("tip-above", i >= 2 && i <= 5);
      detail.style.left = `${Math.max(27, Math.min(73, parseFloat(button.style.left)))}%`;
      detail.style.top = button.style.top;
      fill(detail, h("b", {}, `${stage.name} · ${stage.n} ${stage.noun}`),
        stage.lines.map((line) => h("span", { class: "pop-line" }, line)),
        stage.ageTip ? h("span", { class: "pop-line" }, stage.ageTip) : null,
        h("span", { class: "atlas-tip-go" }, "Click or press Return to open"));
    }

    function track(event) {
      const b = event.target.closest(".stage");
      if (!b || b.contains(event.relatedTarget)) return;
      if (event.type === "mouseover") pointed = b;
      if (event.type === "mouseout") pointed = null;
      if (event.type === "focusin") focused = b;
      if (event.type === "focusout") focused = null;
      showDetail();
    }

    const events = ["mouseover", "mouseout", "focusin", "focusout"];
    for (const type of events) stations.addEventListener(type, track);

    return {
      attach(next) { buttons = next; fill(stations, ...buttons); },
      update(stages, flow, view) {
        current = stages;
        const gap = stages.some((stage) => stage.key === "landed" && stage.n === 0);
        if (flow.days !== lastDays || gap !== lastGap) {
          lastDays = flow.days;
          lastGap = gap;
          const marks = [];
          flow.days.forEach((day, i) => {
            const a = TOP + i * STEP;
            // A day label sits outside the rim and reads away from it: left of the dial it ends at
            // the rim, right of it it starts there, and only near the top and bottom is it centred.
            const mid = a + STEP / 2, side = Math.cos(mid);
            const [x, y] = point(side > .5 || side < -.5 ? 262 : 270, mid);
            const anchor = side > .5 ? "start" : side < -.5 ? "end" : "middle";
            marks.push(s("path", { class: ["atlas-night", day.today && "today"], d: arc(244, a + .045, a + STEP - .045) }));
            marks.push(s("text", { class: ["atlas-day", `at-${anchor}`, day.today && "today"], x, y }, day.label));
          });
          stages.forEach((_, i) => {
            const a = TOP + i * STEP;
            const isGap = gap && stages[(i + 1) % stages.length].key === "landed";
            const [mx, my] = point(ORBIT, a + STEP / 2);
            marks.push(s("path", { class: ["atlas-orbit", isGap && "gap"], d: arc(ORBIT, a + .13, a + STEP - .13) }));
            if (!isGap) marks.push(s("path", {
              class: "atlas-orbit", d: "M -3 3 L 0 -3 L 3 3",
              transform: `translate(${mx} ${my}) rotate(${(a + STEP / 2) * 180 / Math.PI + 180})`,
            }));
          });
          fill(paths, ...marks);
        }

        stages.forEach((stage, i) => {
          const a = TOP + i * STEP;
          const b = buttons[i];
          const [x, y] = point(ORBIT, a);
          const [lx, ly] = point(104, a);
          b.style.left = `${x / 6}%`;
          b.style.top = `${y / 6}%`;
          b.style.setProperty("--read-x", `${(lx - x) / 6}cqw`);
          b.style.setProperty("--read-y", `${(ly - y) / 6}cqw`);
          b.style.setProperty("--planet-size", `${2.2 + Math.log10(1 + stage.n) * 1.05}cqw`);
          b.classList.toggle("gap", stage.key === "landed" && gap);
          b.classList.toggle("unranged", !!view.range && !stage.ranged);
          fill(b, h("span", { class: "atlas-planet", "aria-hidden": "true" }),
            h("span", { class: "atlas-reading" },
              h("span", { class: "cap" }, stage.name),
              h("span", { class: "num", data: { role: "headline" } }, String(stage.n)),
              h("span", { class: "lab" }, stage.noun)));
        });

        fill(summary, h("strong", {}, String(flow.stamp.n)),
          h("span", {}, `full ${flow.stamp.n === 1 ? "cycle" : "cycles"} in ${flow.stamp.days} days`),
          gap ? h("span", { class: "atlas-gap" }, "No gates armed") : null);
        showDetail();
      },
      destroy() {
        for (const type of events) stations.removeEventListener(type, track);
        el.classList.remove("atlas-hero");
        clear(el);
      },
    };
  },
};
