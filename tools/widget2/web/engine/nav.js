// Where the page is: the pane it shows and the Back stack. A pane the page
// draws opens here; any other goes to the native view, scoped. A dive from
// Swift replies with where it landed and whether its target is in view.

import * as bridge from "./bridge.js";
import * as store from "./store.js";
import { nextFrame } from "./scheduler.js";

const panes = {};
let current = null;
let back = [];
let onChange = () => {};

export const register = (id, pane) => { panes[id] = pane; };
export const pane = () => current;
export const ported = (id) => (store.get("meta")?.ported ?? Object.keys(panes)).includes(id) && !!panes[id];
export const backStack = () => back.slice();
export function setBackStack(b) { back = Array.isArray(b) ? b.slice(-50) : []; }
export function onNavigate(fn) { onChange = fn; }

function show(id) {
  if (current && current !== id) panes[current]?.hide();
  current = id;
  panes[id].show();
  bridge.post("nav.pane", { pane: id });
  onChange(id);
}

/** Opens a pane by id: here if the page draws it, else the native view. */
export function go(id) {
  if (!ported(id)) { bridge.post("nav.native", { pane: id, scope: { kind: "none" } }); return; }
  if (current && current !== id) back.push({ pane: current, state: panes[current].capture() });
  show(id);
}

/** Follows a destination a cell or card carries: a dive, or an outside page. */
export function follow(dest) {
  if (!dest) return;
  if (dest.url) { bridge.post("openURL", { url: dest.url }); return; }
  const d = dest.dive || dest;
  if (!ported(d.pane)) { bridge.post("nav.native", d); return; }
  dive(d);
}

/** Applies a dive and says where it landed: {pane, scope, landed, visible, selected}. */
export async function dive(d) {
  if (!ported(d.pane)) {
    await bridge.post("nav.native", d);
    return { pane: d.pane, scope: d.scope?.kind ?? "none", landed: false, native: true };
  }
  if (current && (current !== d.pane || (d.scope && d.scope.kind !== "none"))) {
    back.push({ pane: current, state: panes[current].capture() });
  }
  show(d.pane);
  const target = panes[d.pane].applyScope?.(d.scope) ?? d.pane;
  await new Promise((res) => nextFrame(d.pane, res));
  const el = document.querySelector(`[data-id="${CSS.escape(target)}"]`);
  const r = el?.getBoundingClientRect();
  const visible = !!r && r.width > 0 && r.height > 0 && r.bottom > 0 && r.right > 0 && r.top < innerHeight && r.left < innerWidth;
  return { pane: d.pane, scope: d.scope?.kind ?? "none", landed: current === d.pane, visible, selected: panes[d.pane].selected?.() ?? null };
}

/** ⌘[: the page's own Back first, then Swift's. */
export function goBack() {
  const prev = back.pop();
  if (!prev) { bridge.post("nav.backOut"); return; }
  if (current !== prev.pane) { panes[current]?.hide(); current = prev.pane; panes[prev.pane].show(); onChange(prev.pane); }
  panes[prev.pane].restore(prev.state);
}

export const paneApi = (id) => panes[id];
