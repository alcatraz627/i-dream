// The landing chain's behaviour: which cells can be focused, where each one
// leads, and how the keys move between them. A look draws the rows (its
// `chain.mount`) and marks each cell with data-row and data-cell; a cell
// with nowhere to go (no slug to measure) is drawn but never focusable.

import * as keys from "./keys.js";

const CELLS = ["finding", "landing", "effect"];

export function mount(el, theme, api) {
  let rows = [];
  let focus = { row: -1, cell: "finding" };
  const part = theme.chain.mount(el, api);
  el.dataset.group = "chain";

  const cells = () => [...el.querySelectorAll("[data-row][data-cell]")].filter((c) => rows[+c.dataset.row]?.[c.dataset.cell]?.dest);
  const at = (r, cell) => cells().find((c) => +c.dataset.row === r && c.dataset.cell === cell);

  function setFocus(r, cell, move = true) {
    const all = cells();
    const target = at(r, cell) || all.find((c) => +c.dataset.row === r);
    if (!target) return;
    focus = { row: +target.dataset.row, cell: target.dataset.cell };
    if (move) keys.rove(all, all.indexOf(target));
    part.update(rows, focus);
  }

  function activate(c) {
    const row = rows[+c.dataset.row], dest = row?.[c.dataset.cell]?.dest;
    if (dest) api.follow(dest);
  }

  const onClick = (e) => { const c = e.target.closest("[data-row][data-cell]"); if (c && cells().includes(c)) activate(c); };
  const onFocusIn = (e) => {
    const c = e.target.closest("[data-row][data-cell]");
    if (c) { focus = { row: +c.dataset.row, cell: c.dataset.cell }; part.update(rows, focus); }
  };
  const onFocusOut = () => { requestIdle(); };
  let idle = 0;
  function requestIdle() {
    clearTimeout(idle);
    idle = setTimeout(() => { if (!el.contains(document.activeElement)) { part.update(rows, { row: -1 }); } }, 0);
  }
  el.addEventListener("click", onClick);
  el.addEventListener("focusin", onFocusIn);
  el.addEventListener("focusout", onFocusOut);
  const unGroup = keys.setGroup(el, (e) => {
    const cur = document.activeElement?.closest?.("[data-row][data-cell]");
    if (!cur) return false;
    const r = +cur.dataset.row, ci = CELLS.indexOf(cur.dataset.cell);
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      const d = e.key === "ArrowDown" ? 1 : -1;
      for (let n = r + d; n >= 0 && n < rows.length; n += d) if (cells().some((c) => +c.dataset.row === n)) { setFocus(n, cur.dataset.cell); return true; }
      return true;
    }
    if (e.key === "ArrowRight" || e.key === "ArrowLeft") {
      const d = e.key === "ArrowRight" ? 1 : -1;
      for (let n = ci + d; n >= 0 && n < CELLS.length; n += d) if (at(r, CELLS[n])) { setFocus(r, CELLS[n]); return true; }
      return true;
    }
    if (e.key === "Enter" || e.key === " ") { activate(cur); return true; }
    return false;
  });

  return {
    update(next) {
      rows = next;
      part.render(rows);
      const all = cells();
      all.forEach((c, i) => c.setAttribute("tabindex", i === 0 ? "0" : "-1"));
      el.querySelectorAll("[data-row][data-cell]").forEach((c) => { if (!all.includes(c)) { c.removeAttribute("tabindex"); c.setAttribute("aria-disabled", "true"); } });
      if (focus.row >= 0) setFocus(focus.row, focus.cell, false);
    },
    focusFirst() { const all = cells(); if (all.length) { keys.rove(all, 0); } },
    focused: () => focus,
    destroy() {
      el.removeEventListener("click", onClick);
      el.removeEventListener("focusin", onFocusIn);
      el.removeEventListener("focusout", onFocusOut);
      clearTimeout(idle);
      unGroup();
      part.destroy();
    },
  };
}
