// The owner's place: pane, each pane's filters and selection, and Back.
// Posted to Swift 300 ms after the last change, and handed over once more
// as the window closes, so a reopen puts the owner back where they were.

import * as bridge from "./bridge.js";
import * as nav from "./nav.js";

let timer = 0;

export function capture() {
  const id = nav.pane();
  return { v: 1, pane: id, panes: { [id]: nav.paneApi(id)?.capture() ?? null }, back: nav.backStack() };
}

/** Called after any change to the owner's place. */
export function changed() {
  clearTimeout(timer);
  timer = setTimeout(() => bridge.post("nav.state", capture()), 300);
}

export function restore(s) {
  if (!s || s.v !== 1) return false;
  nav.setBackStack(s.back);
  for (const [id, st] of Object.entries(s.panes || {})) if (nav.paneApi(id) && st) nav.paneApi(id).restore(st);
  if (s.pane && nav.ported(s.pane)) nav.go(s.pane);
  return true;
}
