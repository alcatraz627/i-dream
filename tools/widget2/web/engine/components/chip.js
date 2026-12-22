// A filter chip and a highlight chip, as every work pane uses them. A filter
// chip shows whether it is on and how many rows it would keep; the count is
// handed in from select.js, never worked out here.

import { h, icon } from "../dom.js";

/** A toggling filter: label, count, on or off. `group` and `value` name it for tests and styling. */
export function filterChip({ group, value, label, count, on, title, mark, onClick }) {
  return h("button", {
    class: ["fchip", `f-${group}`, `f-${group}-${value}`, on && "on"], "aria-pressed": String(!!on),
    data: { chip: `${group}:${value}` }, title: title ?? `${on ? "Remove" : "Add"} ${label}`, on: { click: onClick },
  }, mark ?? null, label, h("b", {}, String(count)));
}

/** A highlight: a fact worth a glance that opens or filters something. */
export function highlightChip({ act, text, count, on, title, onClick, tone }) {
  return h("button", {
    class: ["chip", "chip-btn", on && "on", tone && `chip-${tone}`], "aria-pressed": on == null ? null : String(on),
    data: { act }, title, on: { click: onClick },
  }, act === "awaiting-page" ? icon("external", 12) : null, text, count == null ? null : h("b", {}, String(count)));
}
