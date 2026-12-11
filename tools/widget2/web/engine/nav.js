// Where the page is: the pane it shows and the Back stack. A pane the page
// draws opens here; any other goes to the native view, scoped. A dive from
// Swift replies with where it landed and whether its target is in view.

import * as bridge from "./bridge.js";
import * as store from "./store.js";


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

/** Follows a destination a cell or card carries: a dive, or an outside page. Resolves to where it landed. */
export async function follow(dest) {
  if (!dest) return null;
  if (dest.url) { bridge.post("openURL", { url: dest.url }); return null; }
  const d = dest.dive || dest;
  return dive(d);
}

let idReply = null;
/** Who shows what Swift sends back for an id with no pane: a card, or a search for an unknown id. */
export function onOpenIdReply(fn) { idReply = fn; }

/**
 * Opens whatever an id names. Swift resolves it with its own index and routes
 * a home itself; a card or a search comes back for the page to show.
 */
export async function openId(id) {
  const r = await bridge.post("openId", { id });
  if (r && !r.dry && !r.error && (r.card || r.search)) idReply?.(r, id);
  return r;
}

/** The last dive's reply, for the drives. */
export let lastDive = null;

/** Applies a dive and says where it landed: {pane, scope, landed, visible, selected}. */
export async function dive(d) {
  if (!ported(d.pane)) {
    await bridge.post("nav.native", d);
    lastDive = { pane: d.pane, scope: d.scope?.kind ?? "none", landed: false, native: true };
    return lastDive;
  }
  if (d.fromNative) {
    // The owner was on a native pane: Back steps out to it, through Swift's history.
    back.push({ native: true });
  } else if (current && (current !== d.pane || (d.scope && d.scope.kind !== "none"))) {
    back.push({ pane: current, state: panes[current].capture() });
  }
  show(d.pane);
  const target = panes[d.pane].applyScope?.(d.scope) ?? d.pane;
  // Layout is read synchronously; no frame wait, which a hidden web view would never deliver.
  const el = document.querySelector(`[data-id="${CSS.escape(target)}"]`);
  const r = el?.getBoundingClientRect();
  const visible = !!r && r.width > 0 && r.height > 0 && r.bottom > 0 && r.right > 0 && r.top < innerHeight && r.left < innerWidth;
  lastDive = { pane: d.pane, scope: d.scope?.kind ?? "none", landed: current === d.pane, visible, selected: panes[d.pane].selected?.() ?? null };
  return lastDive;
}

/** ⌘[: the page's own Back first, then Swift's. A step that came from a native pane goes back out to it. */
export function goBack() {
  const prev = back.pop();
  if (!prev || prev.native) { bridge.post("nav.backOut"); return; }
  // Swift hears where Back landed, as with any other step, so the View menu's zoom follows the pane.
  if (current !== prev.pane) { panes[current]?.hide(); current = prev.pane; panes[prev.pane].show(); bridge.post("nav.pane", { pane: prev.pane }); onChange(prev.pane); }
  panes[prev.pane].restore(prev.state);
}

export const paneApi = (id) => panes[id];
