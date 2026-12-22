// Browser lane only, never shipped (build.sh leaves web/test/ out).
//
// Answers the page's bridge from a fixture that `i-dream-bar --probe <out>
// --export-fixture` wrote: the exact section bytes the app would serve, and
// Swift's own answers for a few Flow ranges. Hash parameters put the page in
// a named state: t, size, state (loading|failed|unavailable), demo=chain|retired|fix,
// verifying, verifyError, fail=1 (the first data fetch answers 500), and for
// search indexState=reading|failed (the index never comes, or its read broke), and for Settings
// settingsState=busy|failed|pending|inactive|noTool|loading|loadFailed (Swift's own section for that
// state, from demo.js) and sys=light|dark (the scheme the system is in while Appearance follows it).
// theme=<id> starts the page in that built look. ui.set is applied as Swift would apply it, and the new prefs pushed, so a switch is seen live.
// The index itself loads only for a page that searches or shows a list (search, card, a list pane, drive=search|lists).

import { THEMES } from "../engine/looks.js";

function loadScript(src) {
  return new Promise((res, rej) => {
    const s = document.createElement("script");
    s.src = src;
    s.onload = res;
    s.onerror = () => rej(new Error(`could not load ${src}`));
    document.head.append(s);
  });
}

export async function create(H) {
  const dir = H.get("fixture");
  const base = dir.startsWith("/") ? `file://${dir}` : dir;
  for (const f of ["record", "expected", "demo"]) await loadScript(`${base}/${f}.js`).catch(() => {});
  const F = window.__FIXTURE__ || {};
  const sec = structuredClone(F.record?.sections || {});
  // The index (about 6 MB) loads only for a page that searches, as its bytes would come from Swift.
  const LISTS = ["proposals", "hints", "intentions", "insights", "sessions", "evidence", "gates", "runs"];
  const wantsIndex = !!(H.get("search") || H.get("card") || ["search", "lists"].includes(H.get("drive")) || LISTS.includes(H.get("p")));
  let indexBytes = null;
  if (wantsIndex) {
    await loadScript(`${base}/index.js`).catch(() => {});
    if (F.index) { indexBytes = new TextEncoder().encode(JSON.stringify(F.index)); delete F.index; }
  }
  // indexState=reading: Swift is still reading it, and never answers; failed: the read broke.
  const indexState = H.get("indexState");
  if (indexState && sec["index.state"]) {
    sec["index.state"] = indexState === "failed"
      ? { ...sec["index.state"], state: "failed", version: null, error: "index --json did not finish", items: null, itemsText: null }
      : { ...sec["index.state"], state: "reading", version: null, loading: true };
  }

  const state = H.get("state");
  if (state && sec.meta) {
    sec.meta.reading = F.demo?.reading?.[state] ?? { state };
    sec.meta.hasRecord = false;
    sec.meta.attention = [];
    sec.flow = null;
  }
  const demo = (H.get("demo") ?? "").split(",");
  if (demo.includes("chain") && sec.flow && F.demo?.chain) sec.flow.chain = F.demo.chain;
  // Landing draws the whole chain: the demo rows go first, so each landing state has a row there too.
  if (demo.includes("chain") && sec.landing && F.demo?.chain) sec.landing.chain = [...F.demo.chain, ...sec.landing.chain];
  // A retired source, for a record that retires none: the last two sources leave the list for the collapsed line.
  if (demo.includes("retired") && sec.ledger && !sec.ledger.retired.length && sec.ledger.sources.length > 2) {
    const gone = sec.ledger.sources.splice(-2).map((s) => ({ ...s, health: "retired", dim: true }));
    sec.ledger.retired = gone;
    sec.ledger.counts.retired = gone.length;
    sec.ledger.retiredNote = `${gone.length} retired sources collapsed: ${gone.map((s) => s.id).join(", ")}`;
  }
  // A fix line, for a record whose dead and stale rows carry none: the amber line on the first such row.
  if (demo.includes("fix") && sec.ledger) {
    const bad = sec.ledger.sources.find((s) => (s.health === "dead" || s.health === "stale") && !s.fix);
    if (bad) bad.fix = "stand-in fix line: restart the drain, then check the queue empties";
  }
  const ss = H.get("settingsState");
  if (ss && F.demo?.settings?.[ss]) sec.settings = F.demo.settings[ss];
  if (H.get("verifying") && sec.meta) sec.meta.verifying = true;
  if (H.get("verifyError") && sec.meta) sec.meta.verifyError = H.get("verifyError");
  if (sec.prefs) {
    if (H.get("t")) sec.prefs.scheme = H.get("t");
    if (H.get("size")) sec.prefs.scale = H.get("size");
    if (H.get("theme")) sec.prefs.theme = H.get("theme");
  }
  // The palette picked per look, as Swift keeps ui.palette.<look>.<scheme>: a look change shows that look's own picks.
  const picks = {};
  const versions = Object.fromEntries(Object.keys(sec).map((k) => [k, 1]));
  /** Swift's answer to a section that changed: a newer seq, announced. */
  const push = (name) => { versions[name] = (versions[name] ?? 1) + 1; setTimeout(() => window.app?.changed({ [name]: versions[name] }), 0); };
  /** ui.set as WebDashboard applies it: the stored value, and the scheme Appearance resolves to. */
  function uiSet({ key, value }) {
    const p = sec.prefs;
    if (!p) return { error: "refused" };
    if (key === "ui.scale") p.scale = value;
    else if (key === "ui.theme.shuffle") p.shuffle = value === "true";
    else if (key === "ui.appearance") { p.appearance = value; p.scheme = value === "system" ? (H.get("sys") || H.get("t") || "dark") : value; }
    else if (key === "ui.theme") { if (!THEMES.some((t) => t.id === value && t.built)) return { error: "refused" }; p.theme = value; p.palettes = { ...(picks[value] || {}) }; }
    else if (key === "ui.settingsTab") p.settingsTab = value;
    else if (key === "appSwitcher") p.dock = value === "true";
    else if (key.startsWith("ui.palette.")) {
      const [, , look, sch] = key.split(".");
      picks[look] = { ...(picks[look] || {}), [sch]: value };
      if (look === (p.theme || "librarium")) p.palettes = { ...picks[look] };
    }
    else if (key !== "ui.search") return { error: "refused" };
    push("prefs");
    return { ok: true };
  }
  // fail=1: the first data fetch answers 500. fail=throw: restoring the owner's place throws while the page starts.
  let failFirst = H.get("fail") === "1";
  const restoreThrows = H.get("fail") === "throw";
  /** The browser lane's drive for a page that failed to start: Swift's loadFailed is its cue, since no ready follows. */
  async function bootDrive() {
    await loadScript("test/drive.js");
    const out = await window.__drive("bootthrow", F.expected, {});
    const pre = document.createElement("pre");
    pre.id = "drive-log";
    pre.textContent = out.join("\n");
    document.body.append(pre);
  }
  // Layouts the page saved this load, by key, newest last.
  const layouts = new Map();

  return {
    async post(action, args) {
      if (action === "manifest") {
        const snap = restoreThrows ? { v: 1, pane: "flow", panes: { flow: { get picked() { throw new Error("restore broke (test)"); } } } } : null;
        return { versions, snapshot: snap, dive: null };
      }
      if (action === "loadFailed" && restoreThrows) { setTimeout(bootDrive, 0); return { ok: true }; }
      if (action === "setFlowRange") {
        if (!args) return { stages: sec.flow?.stages ?? [], rangeText: null };
        const hit = (F.expected?.flowRanges || []).find((r) => r.range && r.range.from === args.from && r.range.to === args.to);
        return hit ? { stages: hit.stages, rangeText: hit.rangeText } : { error: "range not in fixture" };
      }
      if (action === "layout.save") { layouts.delete(args.key); layouts.set(args.key, args.positions); return { ok: true }; }
      if (action === "openURL") return { ok: true };
      if (action === "flip") return { ok: true, started: true };
      if (action === "ui.set") return uiSet(args);
      if (action.startsWith("settings.") || action === "lastLook.forget") return action === "settings.usageGuard" ? { ok: true, failed: [] } : { ok: true };
      if (action === "openInClaude") return { command: `claude "Look at ${args.kind} ${args.id}. It is in the output of i-dream index --json under that id."` };
      return { ok: true };
    },
    async layout(key) {
      if (key === "latest") return [...layouts.values()].pop() ?? null;
      return layouts.get(key) ?? null;
    },
    async fetch(name) {
      if (failFirst) { failFirst = false; return { ok: false, status: 500 }; }
      const has = name in sec;
      return { ok: has, status: has ? 200 : 404, json: async () => sec[name] };
    },
    async index(version) {
      // A drive may hold or replace an answer: window.__indexGate(version) resolves to a response, or to nothing for the fixture's own.
      const gated = window.__indexGate ? await window.__indexGate(version) : null;
      if (gated) return gated;
      const ok = !!indexBytes && version === sec["index.state"]?.version;
      return { ok, status: ok ? 200 : 404, arrayBuffer: async () => indexBytes.buffer };
    },
  };
}
