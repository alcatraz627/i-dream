// A register table: one header row whose cells say what each column is, and
// rows laid on the same grid. A look sets the grid through --cols and shapes
// the rest in its skin.

import { h } from "../dom.js";

/** columns: [{key, label, title}]; the header cell's tooltip says what the column holds. */
export function tableHead(columns) {
  return h("div", { class: "tbl-head", role: "row" }, columns.map((c) =>
    h("span", { class: ["tbl-h", `col-${c.key}`], role: "columnheader", title: c.title ?? null, data: { col: c.key } }, c.label)));
}

/** One row's cells, keyed like the columns. */
export function tableCells(columns, cells) {
  return columns.map((c) => h("span", { class: ["tbl-c", `col-${c.key}`], role: "cell" }, cells[c.key] ?? null));
}
