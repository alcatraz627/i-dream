import { h, s, fill } from "../../engine/dom.js";

function antigen() {
  return s("svg", { viewBox: "0 0 16 16", "aria-hidden": "true" },
    s("circle", { cx: 8, cy: 8, r: 3.6 }),
    s("path", { d: "M8 1.5v3m0 7v3M1.5 8h3m7 0h3M3.5 3.5l2 2m5 5 2 2m0-9-2 2m-5 5-2 2" }));
}

function antibody() {
  return s("svg", { viewBox: "0 0 16 16", "aria-hidden": "true" },
    s("path", { d: "M8 14V8L3 3m5 5 5-5" }));
}

function cell(row, index, key) {
  const item = row[key];
  const growth = Math.min(100, Math.abs(item.delta ?? 0) * 28);
  return h(item.dest ? "button" : "div", {
    class: ["immune-cell", `immune-${key}`,
      key === "landing" && `chole st-${item.state}`, key === "effect" && (item.dest ? "ceff" : "ceff none"),
      `tone-${item.tone ?? "none"}`],
    title: key === "finding" ? item.text : item.sub,
    data: { row: index, cell: key },
  },
  key === "finding" ? antigen() : key === "landing" ? antibody()
    : h("i", { class: "healing-bar", "aria-hidden": "true", style: { "--growth": `${growth}%` } }),
  h("span", {}, item.text));
}

export const chain = {
  mount(el) {
    const list = h("div", { class: "culture-immune" });
    el.append(list);
    return {
      render(rows) {
        if (!list.parentNode) el.append(list);
        fill(list, rows.map((row, i) => h("div", {
          class: "immune-row crow", data: { row: i, id: `chain:${row.id}` },
        }, ["finding", "landing", "effect"].map((key) => cell(row, i, key)))));
      },
      update(_, focus) {
        for (const row of list.children) row.classList.toggle("focused", Number(row.dataset.row) === focus.row);
      },
      destroy() { list.remove(); },
    };
  },
};
