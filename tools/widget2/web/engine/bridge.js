// The page's only link to Swift: actions go out through the reply-capable
// message handler, and sections come back from idream://app/data/. In a
// plain browser with #fixture=<dir>, a test bridge answers from a fixture
// instead (it is not shipped in the app). Every action is recorded in
// window.__ACTIONS__ so a drive can check what the page asked for.

import * as store from "./store.js";
import { stats } from "./scheduler.js";

let backend = null;
let dry = false;
export const actions = [];
window.__ACTIONS__ = actions;

const native = {
  post: (action, args) => window.webkit.messageHandlers.idream.postMessage({ action, args: args ?? null }),
  fetch: (name, seq) => fetch(`data/${name}.json?seq=${seq}`),
  layout: async (key) => { const r = await fetch(`data/layout/${key}.json`); return r.ok ? r.json() : null; },
};

export async function init() {
  if (window.webkit?.messageHandlers?.idream) { backend = native; return "native"; }
  const H = new URLSearchParams(location.hash.slice(1));
  if (H.get("fixture")) {
    const m = await import("../test/fixture-bridge.js");
    backend = await m.create(H);
    return "fixture";
  }
  backend = { post: async () => ({ error: "no bridge" }), fetch: async () => ({ ok: false, status: 0 }), layout: async () => null };
  return "none";
}

/** In a dry drive, navigation actions (and an id chip's openId, which navigates) are recorded and not sent, so the native view stays put. */
export function setDry(on) { dry = on; }

export function post(action, args) {
  actions.push({ action, args: args ?? null });
  if (dry && action.startsWith("nav.") && action !== "nav.state" && action !== "nav.pane") return Promise.resolve({ ok: true, dry: true });
  if (dry && (action === "openURL" || action === "openId")) return Promise.resolve({ ok: true, dry: true });
  return backend.post(action, args);
}

const inflight = {};

/** Fetches a section at seq and applies it unless a newer one landed first. Throws the HTTP status. */
export async function load(name, seq) {
  if (seq <= store.seqOf(name)) return false;
  inflight[name] = Math.max(inflight[name] || 0, seq);
  stats.fetches++;
  const r = await backend.fetch(name, seq);
  if (!r.ok) throw Object.assign(new Error(`${name} ${r.status}`), { status: r.status });
  return store.apply(name, seq, await r.json());
}

/** A stored map layout by key ("latest" for the newest), or null. */
export async function layout(key) {
  try { return (await backend.layout?.(key)) ?? null; } catch { return null; }
}
