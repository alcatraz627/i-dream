// The sections Swift serves, each with the sequence number it was fetched
// at. An answer older than the one held is dropped, so a slow fetch that
// lands after a newer one can never put old data back on screen.

import { stats } from "./scheduler.js";

const held = {};
const subs = new Map();
let wrap = (draw) => draw();
/** Runs every redraw that new data causes inside fn, which keeps the reader's place. */
export function around(fn) { wrap = (draw) => fn(draw); }

export const seqOf = (name) => held[name]?.seq ?? 0;
export const get = (name) => held[name]?.data ?? null;

/** Applies a fetched section if it is newer than the one held; returns whether it did. */
export function apply(name, seq, data) {
  if (held[name] && seq <= held[name].seq) { stats.dropped++; return false; }
  held[name] = { seq, data };
  stats.applied++;
  wrap(() => { for (const fn of subs.get(name) || []) fn(data); });
  return true;
}

/** Calls fn(data) whenever the named section changes; returns the unsubscribe. */
export function on(name, fn) {
  if (!subs.has(name)) subs.set(name, new Set());
  subs.get(name).add(fn);
  return () => subs.get(name)?.delete(fn);
}

export const versions = () => Object.fromEntries(Object.entries(held).map(([k, v]) => [k, v.seq]));
