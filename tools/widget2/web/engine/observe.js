// The page's only ResizeObserver. A size change is redrawn on the next
// scheduled frame, once, and only if its owner is shown; every watch is
// disposed with the part that asked for it.

import { nextFrame } from "./scheduler.js";

const watches = new Map(); // element -> Set of {owner, fn}
const ro = new ResizeObserver((entries) => {
  for (const e of entries) {
    for (const w of watches.get(e.target) || []) {
      if (w.queued) continue;
      w.queued = true;
      nextFrame(w.owner, () => { w.queued = false; if (!w.dead) w.fn(e.contentRect); });
    }
  }
});

/** Calls fn(rect) after el changes size; returns the function that stops watching. */
export function observeResize(owner, el, fn) {
  const w = { owner, fn, queued: false };
  if (!watches.has(el)) { watches.set(el, new Set()); ro.observe(el); }
  watches.get(el).add(w);
  return () => {
    // A redraw already queued for a part that is gone must not run.
    w.dead = true;
    const set = watches.get(el);
    if (!set) return;
    set.delete(w);
    if (!set.size) { watches.delete(el); ro.unobserve(el); }
  };
}

/** Tells every part its size again. A hidden window reports no size changes, so a new text size says so itself. */
export function remeasure() {
  for (const [el, set] of [...watches]) for (const w of [...set]) nextFrame(w.owner, () => { if (!w.dead) w.fn(el.getBoundingClientRect()); });
}

export const watchCount = () => [...watches.values()].reduce((n, s) => n + s.size, 0);
