// The one frame loop. Every animation goes through `animate`, owned by the
// pane or part that started it. The loop runs only while an animation is
// live, its owner is shown, the document is visible and reduced motion is
// off; otherwise an animation jumps straight to its final frame. Nothing
// else in the page asks for frames on its own (SPEC.md §4.3).

export const stats = { frames: 0, draws: {}, animations: {}, dropped: 0, applied: 0, fetches: 0,
  index: { fetches: 0, bytes: 0, totalBytes: 0, fetchMs: 0, parseMs: 0, prepMs: 0, firstSearchMs: null, version: null } };

const live = new Set();
const once = new Map(); // owner -> [fn]
const shown = new Map(); // owner -> bool
let raf = 0;
const motion = matchMedia("(prefers-reduced-motion: reduce)");
let reduced = motion.matches;

export const reducedMotion = () => reduced;

function isShown(owner) { return shown.get(owner) !== false && !document.hidden; }

function recount() {
  const n = {};
  for (const a of live) n[a.owner] = (n[a.owner] || 0) + 1;
  for (const k of Object.keys(stats.animations)) stats.animations[k] = n[k] || 0;
  Object.assign(stats.animations, n);
}

function finish(a) {
  if (!live.delete(a)) return;
  a.fn(1);
  recount();
}

function loop() {
  if (raf || (!live.size && !once.size)) return;
  raf = requestAnimationFrame(tick);
}

function tick(t) {
  raf = 0;
  stats.frames++;
  // A hidden owner's one-shot callbacks wait for it to be shown again.
  for (const [owner, fns] of [...once.entries()]) {
    if (!isShown(owner)) continue;
    once.delete(owner);
    fns.forEach((f) => f());
  }
  for (const a of [...live]) {
    if (!isShown(a.owner) || reduced) { finish(a); continue; }
    const p = Math.min(1, (t - a.t0) / a.ms);
    a.fn(p);
    if (p >= 1) { live.delete(a); recount(); }
  }
  if (live.size || [...once.keys()].some(isShown)) loop();
}

/** Plays fn(p) for p from 0 to 1 over ms; returns a handle that cancels to the final frame. */
export function animate(owner, fn, ms) {
  if (reduced || !isShown(owner)) { fn(1); return { cancel() {} }; }
  const a = { owner, fn, ms, t0: performance.now() };
  live.add(a);
  recount();
  loop();
  return { cancel: () => finish(a) };
}

/** Runs fn once on the next frame, only if its owner is still shown then. A hidden window gets no frames, so there it runs at once. */
export function nextFrame(owner, fn) {
  if (document.hidden && shown.get(owner) !== false) { fn(); return; }
  if (!once.has(owner)) once.set(owner, []);
  once.get(owner).push(fn);
  loop();
}

/** Marks an owner shown or hidden; hiding it ends its animations at their final frame. */
export function setShown(owner, on) {
  shown.set(owner, on);
  if (!on) cancelOwner(owner);
  else loop();
}

/** Ends an owner's animations at their final frame. Waiting redraws stay queued. */
export function cancelOwner(owner) {
  for (const a of [...live]) if (a.owner === owner) finish(a);
}

export function countDraw(pane, layer) {
  stats.draws[pane] = stats.draws[pane] || {};
  stats.draws[pane][layer] = (stats.draws[pane][layer] || 0) + 1;
}

/** Browser lane only: behaves as if the system asked for reduced motion. */
export function forceReduced(on) {
  reduced = on;
  document.documentElement.classList.toggle("still", on);
  if (on) for (const a of [...live]) finish(a);
}

motion.addEventListener("change", () => {
  reduced = motion.matches;
  document.documentElement.classList.toggle("still", reduced);
  if (reduced) for (const a of [...live]) finish(a);
});
document.addEventListener("visibilitychange", () => {
  if (document.hidden) for (const a of [...live]) finish(a);
  // Redraws asked for just before the window went away.
  else loop();
});
