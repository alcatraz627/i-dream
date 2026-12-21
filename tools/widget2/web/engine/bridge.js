// The page's only link to Swift: actions go out through the reply-capable
// message handler, and sections come back from idream://app/data/. In a
// plain browser with #fixture=<dir>, a test bridge answers from a fixture
// instead (it is not shipped in the app). A check reads what the page asked
// for in window.__ACTIONS__; the owner's window keeps no such list.

import * as store from "./store.js";
import { stats } from "./scheduler.js";

let backend = null;
let dry = false;
let recording = true;
export const actions = [];
window.__ACTIONS__ = actions;

const native = {
  post: (action, args) => window.webkit.messageHandlers.idream.postMessage({ action, args: args ?? null }),
  fetch: (name, seq) => fetch(`data/${name}.json?seq=${seq}`),
  layout: async (key) => { const r = await fetch(`data/layout/${key}.json`); return r.ok ? r.json() : null; },
  index: (version) => fetch(`data/index.json?v=${encodeURIComponent(version)}`),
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

/** In a dry drive, navigation actions (and an id chip's openId, which navigates), links, promotions and settings commands are recorded and not sent, so no state is written; ui.set still goes, to the probe's own defaults. */
export function setDry(on) { dry = on; }

/** Off in the owner's window, where the list would only grow. */
export function setRecording(on) { recording = on; if (!on) actions.length = 0; }

export function post(action, args) {
  if (recording) actions.push({ action, args: args ?? null });
  if (dry && action.startsWith("nav.") && action !== "nav.state" && action !== "nav.pane") return Promise.resolve({ ok: true, dry: true });
  // A promotion or a setting writes real state: a dry drive records the click and sends nothing.
  if (dry && (action === "openURL" || action === "openId" || action === "flip" || action.startsWith("settings.") || action === "lastLook.forget")) {
    return Promise.resolve({ ok: true, dry: true });
  }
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

/**
 * The whole index at a content version, parsed: about 6 MB, so it is fetched
 * only when search needs it, and once per version. Each read is timed into
 * `stats.index`: bytes moved, fetch and parse time, and how many reads ran.
 */
export async function loadIndex(version) {
  const t0 = performance.now();
  const r = await backend.index(version);
  if (!r.ok) throw Object.assign(new Error(`index ${r.status}`), { status: r.status });
  const buf = await r.arrayBuffer();
  const t1 = performance.now();
  const doc = JSON.parse(new TextDecoder().decode(buf));
  const t2 = performance.now();
  const s = stats.index;
  s.fetches++;
  s.bytes = buf.byteLength;
  s.totalBytes += buf.byteLength;
  s.fetchMs = Math.round(t1 - t0);
  s.parseMs = Math.round(t2 - t1);
  s.version = version;
  return doc;
}

/** A stored map layout by key ("latest" for the newest), or null. */
export async function layout(key) {
  try { return (await backend.layout?.(key)) ?? null; } catch { return null; }
}
