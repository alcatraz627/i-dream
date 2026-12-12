// The index on the page: every item i-dream knows about, about 6 MB, held
// once for search and the lists alike. It is fetched only while one of them
// needs it, and once per content version, so a new read of the same entries
// fetches nothing. Swift says which version it holds in `index.state`.

import * as bridge from "./bridge.js";
import * as store from "./store.js";
import { stats } from "./scheduler.js";
import { prepareIndex } from "./select.js";

let idx = null, version = null, loading = null, failed = null, stale = false;
const subs = new Set();
// Who needs the index now (an open search, a shown list); a new version is fetched only while someone does.
const wanting = new Set();

const notify = () => { for (const fn of subs) fn(); };

/** Calls fn() whenever the index, its loading state or its failure changes. */
export function on(fn) { subs.add(fn); return () => subs.delete(fn); }

export const get = () => idx;
export const versionHeld = () => version;
export const isStale = () => stale;
export const isLoading = () => !!loading;
export const failure = () => failed;
export const swiftState = () => store.get("index.state");

/** `who` needs the index while `on` is true: asks Swift for it and fetches the version Swift names. */
export function want(who, on = true) {
  if (!on) { wanting.delete(who); return Promise.resolve(idx); }
  wanting.add(who);
  bridge.post("index.want");
  return fetchCurrent();
}

export function fetchCurrent() {
  const s = store.get("index.state");
  if (idx && s?.version === version) return Promise.resolve(idx);
  if (s?.state === "ready" && s.version) return load(s.version);
  return loading?.p ?? Promise.resolve(idx);
}

// Each request takes a number; an answer is used only while its number is the newest, so a slow older read never replaces a newer one.
let latest = 0;

function load(v) {
  if (loading?.version === v) return loading.p;
  const mine = ++latest;
  const p = (async () => {
    try {
      const doc = await bridge.loadIndex(v);
      if (mine !== latest) return idx;
      const t = performance.now();
      idx = prepareIndex(doc);
      stats.index.prepMs = Math.round(performance.now() - t);
      stats.index.entries = idx.entries.length;
      version = v;
      failed = null; stale = false;
    } catch (e) {
      if (mine !== latest) return idx;
      failed = e;
      // The version moved on while this one was asked for: ask again.
      if (e.status === 404) bridge.post("index.want");
    } finally {
      if (loading?.p === p) loading = null;
      notify();
    }
    return idx;
  })();
  loading = { version: v, p };
  notify();
  return p;
}

/** Try again after a failed read: forget the failure and ask Swift to read it once more. */
export function retry() {
  failed = null;
  bridge.post("indexReload");
  notify();
}

/** Resolves once the index is here, or it failed, or `ms` passed. */
export async function ready(who, ms = 15000) {
  await want(who);
  const end = performance.now() + ms;
  while (!idx && !failed && performance.now() < end) { await new Promise((r) => setTimeout(r, 50)); await fetchCurrent(); }
  return idx;
}

store.on("index.state", (s) => {
  if (s?.state === "ready" && s.version && s.version !== version) {
    // A new version waits until someone needs the index again; one needed now is fetched now.
    if (wanting.size) load(s.version); else stale = true;
  }
  notify();
});
