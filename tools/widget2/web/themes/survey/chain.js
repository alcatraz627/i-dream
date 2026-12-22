import { h, fill } from "../../engine/dom.js";

function waypoint(row, i, key) {
  const c = row[key];
  const shape = key === "landing" && c.state === "answered" && /^noted\b/i.test(c.text) ? "flag" : c.state;
  return h(c.dest ? "button" : "div", {
    class: ["trail-point",
      key === "landing" && ["chole", `st-${c.state}`].join(" "),
      key === "effect" && (c.dest ? "ceff" : "ceff none"), `trail-${key}`, `tone-${c.tone ?? "none"}`, shape && `mark-${shape}`,
      key === "effect" && c.delta != null && (c.delta > 0 ? "up" : c.delta < 0 ? "down" : "flat")],
    data: { row: i, cell: key },
    title: key === "finding" ? c.text : c.sub,
  }, h("i", { "aria-hidden": "true" }), h("span", {},
    h("b", {}, c.text), c.sub ? h("small", {}, c.sub) : null));
}

export const chain = {
  mount(el) {
    const list = h("div", { class: "survey-trails" });
    el.append(list);
    return {
      render(rows) {
        if (!list.parentNode) el.append(list);
        fill(list, rows.map((row, i) => h("div", {
          class: "trail-row crow", data: { row: i, id: `chain:${row.id}` },
        },
        waypoint(row, i, "finding"),
        h("span", { class: "trail-segment", "aria-hidden": "true" }),
        waypoint(row, i, "landing"),
        h("span", { class: ["trail-segment", !row.effect.dest && "loose"], "aria-hidden": "true" }),
        waypoint(row, i, "effect"))));
      },
      update(_, focus) {
        list.classList.toggle("has-focus", focus.row >= 0);
        for (const row of list.children) row.classList.toggle("focused", Number(row.dataset.row) === focus.row);
      },
      destroy() { list.remove(); },
    };
  },
};
