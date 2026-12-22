// Where the page is: the pane it shows and the Back stack. Every pane of the
// window is drawn here. A dive from Swift replies with where it landed and
// whether its target is in view.

import * as bridge from "./bridge.js";
import * as store from "./store.js";
import { spot, putBack } from "./place.js";

const panes = {};
let current = null;
let back = [];
/** The places Back stepped out of, for Forward. A new jump forgets them. */
let ahead = [];
const BACK_KEPT = 50;
/** The state each pane was left in, by id, so a reopened window finds every pane as it was. */
const left = {};
/** States handed back by a reopen that their panes have not taken yet: each does when first shown. */
const waiting = {};
let onChange = () => {};

/** A page's filters and selection, with the row being read. */
const grab = (id) => ({ ...panes[id].capture(), spot: spot(panes[id]) });
function put(id, s) { panes[id].restore(s); putBack(panes[id], s?.spot); }

export const register = (id, pane) => { panes[id] = pane; };
export const pane = () => current;
export const ported = (id) => (store.get("meta")?.ported ?? Object.keys(panes)).includes(id) && !!panes[id];
export const backStack = () => back.slice();
export const canGoBack = () => back.length > 0;
export const canGoForward = () => ahead.length > 0;
export function setBackStack(b) { back = Array.isArray(b) ? b.slice(-BACK_KEPT) : []; }
function remember() {
  ahead = [];
  back.push({ pane: current, state: grab(current) });
  if (back.length > BACK_KEPT) back.shift();
}

/** Every visited pane's filters, selection and scroll: the one on screen as it is now, the rest as they were left. */
export function places() {
  return { ...left, ...(current ? { [current]: grab(current) } : {}) };
}
export function setPlaces(states) {
  for (const [id, s] of Object.entries(states || {})) if (panes[id] && s) left[id] = waiting[id] = s;
}
export function onNavigate(fn) { onChange = fn; }

function leave(next) {
  if (!current || current === next) return;
  left[current] = grab(current);
  // A control on the pane being left would keep the keyboard, and return would press it unseen.
  if (panes[current].el?.contains(document.activeElement)) document.activeElement.blur();
  panes[current].hide();
}

function arrive(id) {
  panes[id].show();
  const s = waiting[id];
  delete waiting[id];
  if (s) put(id, s);
}

function show(id) {
  leave(id);
  current = id;
  arrive(id);
  bridge.post("nav.pane", { pane: id });
  onChange(id);
}

/** Opens a pane by id; an id the page has no pane for does nothing. */
export function go(id) {
  if (!ported(id)) return;
  if (current && current !== id) remember();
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
    lastDive = { pane: d.pane, scope: d.scope?.kind ?? "none", landed: false, visible: false, selected: null };
    return lastDive;
  }
  if (current && (current !== d.pane || (d.scope && d.scope.kind !== "none"))) {
    remember();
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

/** ⌘[: the page's own Back first, then Swift's. */
export function goBack() {
  const prev = back.pop();
  if (!prev || prev.native) { bridge.post("nav.backOut"); return; }
  ahead.push({ pane: current, state: grab(current) });
  land(prev);
}

/** ⌘]: the place the last Back left. Does nothing at the newest place. */
export function goForward() {
  const next = ahead.pop();
  if (!next) return;
  back.push({ pane: current, state: grab(current) });
  land(next);
}

function land(p) {
  // Swift hears where the step landed, as with any other, so the View menu's zoom follows the pane.
  if (current !== p.pane) { leave(p.pane); current = p.pane; arrive(p.pane); bridge.post("nav.pane", { pane: p.pane }); }
  put(p.pane, p.state);
  onChange(p.pane);
}

export const paneApi = (id) => panes[id];
