// Every row list and every interactive count the page shows comes from here,
// the same function that picks the rows, so a count and its rows cannot
// disagree. Fact counts come from the record; no theme computes a count.

/** The cycles the Flow cursor walks: the track's marks, oldest first. */
export const flowMarks = (flow) => flow?.cycles ?? [];

/** Where a cycle sits in that walk, or -1. */
export const flowIndex = (flow, id) => flowMarks(flow).findIndex((c) => c.id === id);

/** The chain rows the Flow pane draws: the record's first findings, as exported. */
export const chainRows = (flow) => flow?.chain ?? [];

/**
 * The patterns a filter keeps, strongest first, as `AppModel.patternRows`
 * picks them: any of the chosen categories, any of the chosen trends, and the
 * search in the text (any case) or the id.
 */
export function patternRows(nodes, f) {
  const q = (f?.search ?? "").toLowerCase();
  const cats = f?.cats ?? new Set(), trends = f?.trends ?? new Set();
  return (nodes ?? []).filter((p) =>
    (!cats.size || cats.has(p.category)) && (!trends.size || trends.has(p.trend))
      && (!q || p.text.toLowerCase().includes(q) || p.id.includes(q)));
}

const HEALTH_RANK = { dead: 0, stale: 1, idle: 2, fresh: 3, retired: 4 };

/**
 * The sources a Ledger filter keeps, as `AppModel.ledgerRows` picks them:
 * retired ones only once the retired chip is on; any chosen health; lane or
 * domain; the search in the name, reason, consumer or path (any case). Dead
 * first, then stale, idle, fresh, retired; within each, the longest since a
 * write first, with no write at all before any.
 */
export function ledgerRows(sec, f) {
  const states = f?.states ?? new Set(), kinds = f?.kinds ?? new Set();
  const q = (f?.search ?? "").toLowerCase();
  const all = [...(sec?.sources ?? []), ...(states.has("retired") ? sec?.retired ?? [] : [])];
  const age = (s) => (s.age == null ? Infinity : s.age);
  return all
    .filter((s) => (!states.size || states.has(s.health))
      && (!kinds.size || (kinds.has("lane") && s.isLane) || (kinds.has("domain") && s.isDomain))
      && (!q || [s.id, s.reason, s.consumer, s.path ?? ""].some((t) => t.toLowerCase().includes(q))))
    .map((s, i) => ({ s, i }))
    .sort((a, b) => (HEALTH_RANK[a.s.health] - HEALTH_RANK[b.s.health]) || (age(b.s) - age(a.s)) || (a.i - b.i))
    .map((x) => x.s);
}

/** Each Ledger chip's count: the rows the filters would keep with that chip added (the same union rule). */
export function ledgerChipCounts(sec, f, healths) {
  const add = (set, v) => new Set([...set, v]);
  return {
    states: Object.fromEntries(healths.map((h) => [h, ledgerRows(sec, { ...f, states: add(f.states, h) }).length])),
    kinds: Object.fromEntries(["lane", "domain"].map((k) => [k, ledgerRows(sec, { ...f, kinds: add(f.kinds, k) }).length])),
  };
}

/** The run a Reader filter shows: the chosen week, else the latest. */
export const readerWeek = (sec, f) => f?.run ?? sec?.latest ?? null;

/**
 * The finding cards a Reader filter keeps, as `AppModel.readerCards` picks
 * them: the run's findings, any chosen kind, any chosen domain the finding was
 * joined across, and the search in the title, reason or join key (any case).
 */
export function readerCards(sec, f) {
  const week = readerWeek(sec, f);
  const kinds = f?.kinds ?? new Set(), domains = f?.domains ?? new Set();
  const q = (f?.search ?? "").toLowerCase();
  return (sec?.findings ?? []).filter((c) => c.week === week
    && (!kinds.size || kinds.has(c.kind))
    && (!domains.size || c.domains.some((d) => domains.has(d)))
    && (!q || [c.title, c.why, c.key ?? ""].some((t) => t.toLowerCase().includes(q))));
}

/** The kinds and domains the filter's run holds, sorted: the Reader's chips. */
export function readerChipValues(sec, f) {
  const inRun = (sec?.findings ?? []).filter((c) => c.week === readerWeek(sec, f));
  return { kinds: [...new Set(inRun.map((c) => c.kind))].sort(), domains: [...new Set(inRun.flatMap((c) => c.domains))].sort() };
}

/** Each Reader chip's count: the cards the filters would keep with that chip added. */
export function readerChipCounts(sec, f) {
  const add = (set, v) => new Set([...set, v]);
  const v = readerChipValues(sec, f);
  return {
    kinds: Object.fromEntries(v.kinds.map((k) => [k, readerCards(sec, { ...f, kinds: add(f.kinds, k) }).length])),
    domains: Object.fromEntries(v.domains.map((d) => [d, readerCards(sec, { ...f, domains: add(f.domains, d) }).length])),
  };
}

/** The recon clusters a run did not name: what the "found but not named" line lists. */
export function unnamedClusters(sec, f) {
  const run = (sec?.runs ?? []).find((r) => r.week === readerWeek(sec, f));
  const named = new Set(run?.clusters ?? []);
  return (sec?.clusters ?? []).filter((c) => !named.has(c.id));
}

/**
 * The effects a Landing filter keeps, as `AppModel.landingEffects` picks and
 * orders them: any chosen group (worsening, easing, flat, credited,
 * unattributed, gate candidate), the search in the slug; the biggest move
 * first, then the most events.
 */
export function landingEffects(sec, f) {
  const groups = f?.groups ?? new Set();
  const q = (f?.search ?? "").toLowerCase();
  return (sec?.effects ?? [])
    .filter((e) => (!groups.size || e.groups.some((g) => groups.has(g))) && (!q || e.slug.includes(q) || e.name.toLowerCase().includes(q)))
    .map((e, i) => ({ e, i }))
    .sort((a, b) => (Math.abs(b.e.delta) - Math.abs(a.e.delta)) || (b.e.total - a.e.total) || (a.i - b.i))
    .map((x) => x.e);
}

/** Each Landing group chip's count: the effects the filters would keep with that group added. */
export function landingChipCounts(sec, f) {
  const add = (set, v) => new Set([...set, v]);
  return Object.fromEntries((sec?.groups ?? []).map((g) => [g, landingEffects(sec, { ...f, groups: add(f.groups, g) }).length]));
}

/** The longest bar the effects table draws: the largest weekly count among the rows shown. */
export const effectScale = (rows) => Math.max(1, ...rows.map((e) => Math.max(e.last7, e.prior7)));

/** A chip's count: the rows the current filters would keep with that chip added, as today's chips count. */
export function patternChipCounts(nodes, f, categories, trends) {
  const add = (set, v) => new Set([...set, v]);
  return {
    cats: Object.fromEntries(categories.map((c) => [c, patternRows(nodes, { ...f, cats: add(f.cats, c) }).length])),
    trends: Object.fromEntries(trends.map((t) => [t, patternRows(nodes, { ...f, trends: add(f.trends, t) }).length])),
  };
}

// ---- Search everything, over the index (`SearchIndex`, `AppModel.home`, `AppModel.resolve`) ----

/** The order result groups appear in, most-asked first. */
export const SEARCH_KINDS = ["pattern", "finding", "slug", "proposal", "hint", "nudge", "evidence", "association",
  "intention", "source", "job", "session"];
export const PER_KIND = 6;

/**
 * The index as search reads it, made once per fetch: one row per item (a
 * finding named in several runs, or evidence read on several days, keeps its
 * newest copy), each with its text lowercased once, and rows by id.
 */
/** Where an item was read from. Every item of a kind shares most of it, so a search leaves it out (`IndexEntry.unsearched`). */
const UNSEARCHED = new Set(["source", "transcript", "log"]);

/**
 * Why an item matched when its title and the columns beside it do not show it: the first
 * field or link that holds a typed word, as [name, value]. Null when the row shows every word.
 */
export function matchedIn(e, query, seen = []) {
  const words = String(query ?? "").toLowerCase().split(/\s+/).filter(Boolean);
  const shown = [e.title, ...seen.map((k) => e.fields?.[k] ?? "")].join(" ").toLowerCase();
  const word = words.find((w) => !shown.includes(w));
  if (!word) return null;
  const has = (v) => String(v).toLowerCase().includes(word);
  if (has(e.id)) return ["id", e.id];
  const f = Object.entries(e.fields ?? {}).find(([k, v]) => !UNSEARCHED.has(k) && has(v));
  if (f) return f;
  const r = (e.related ?? []).find(has);
  return r ? ["points at", r] : has(e.detail) ? ["about", e.detail] : null;
}

export function prepareIndex(doc) {
  const all = doc?.entries ?? [];
  const newest = new Map();
  all.forEach((e, i) => {
    const u = `${e.kind}:${e.id}`;
    const j = newest.get(u);
    if (j === undefined || (all[j].at ?? "") < (e.at ?? "")) newest.set(u, i);
  });
  const entries = all.filter((e, i) => newest.get(`${e.kind}:${e.id}`) === i);
  const byId = new Map();
  entries.forEach((e, i) => {
    e.uid = `${e.kind}:${e.id}`;
    e.hay = [e.id, e.title, e.detail, ...Object.entries(e.fields ?? {}).filter(([k]) => !UNSEARCHED.has(k)).map(([, v]) => v), ...(e.related ?? [])].join(" ").toLowerCase();
    e.titleLow = e.title.toLowerCase();
    e.n = i;
    if (!byId.has(e.id)) byId.set(e.id, []);
    byId.get(e.id).push(i);
  });
  return { generated: doc?.generated ?? null, entries, byId };
}

/**
 * Every word typed must appear somewhere in the item, case ignored; groups in
 * kind order, title matches before detail-only matches, then newest first; the
 * first six of each kind shown, with the kind's total.
 */
export function searchResults(idx, query) {
  const words = String(query ?? "").toLowerCase().split(/\s+/).filter(Boolean);
  if (!idx || !words.length) return [];
  const byKind = new Map();
  for (const e of idx.entries) {
    if (!words.every((w) => e.hay.includes(w))) continue;
    if (!byKind.has(e.kind)) byKind.set(e.kind, []);
    byKind.get(e.kind).push(e);
  }
  // An item whose id or whole title is what was typed comes first, and its kind with it.
  const whole = words.join(" ");
  const exact = (e) => e.id.toLowerCase() === whole || e.titleLow === whole;
  const kinds = SEARCH_KINDS.filter((k) => byKind.get(k)?.length);
  const named = new Set(kinds.filter((k) => byKind.get(k).some(exact)));
  return [...kinds.filter((k) => named.has(k)), ...kinds.filter((k) => !named.has(k))].map((k) => {
    const all = byKind.get(k);
    const keyed = all.map((e) => ({ e, t: exact(e) ? 2 : words.every((w) => e.titleLow.includes(w)) ? 1 : 0 }));
    keyed.sort((a, b) => (a.t !== b.t ? b.t - a.t : ((b.e.at ?? "") > (a.e.at ?? "") ? 1 : (b.e.at ?? "") < (a.e.at ?? "") ? -1 : a.e.n - b.e.n)));
    return { kind: k, shown: keyed.slice(0, PER_KIND).map((x) => x.e), total: all.length };
  });
}

/** The results in the order ↑ ↓ and ⌘G walk them. */
export const searchFlat = (groups) => groups.flatMap((g) => g.shown);

const LIST_HOME = { proposal: "proposals", hint: "hints", nudge: "hints", intention: "intentions", insight: "insights",
  session: "sessions", evidence: "evidence", gate: "gates", run: "runs", cycle: "runs" };

/**
 * Where an item lives: the pane that carries it, scoped to it, or null when no
 * pane can show it (a pattern past the drawn ones, an association, a job) and
 * it opens in the search's card instead. `sections` holds the record's
 * patterns, reader, landing and ledger sections.
 */
export function homeOf(e, sections) {
  const s = sections ?? {};
  if (e.kind === "pattern" && s.patterns?.nodes?.some((p) => p.id === e.id)) return { pane: "patterns", scope: { kind: "pattern", value: e.id } };
  if (e.kind === "finding" && s.reader?.findings?.some((f) => f.cluster === e.id)) return { pane: "reader", scope: { kind: "cluster", value: e.id } };
  if (e.kind === "slug" && s.landing?.effects?.some((x) => x.slug === e.id)) return { pane: "landing", scope: { kind: "slug", value: e.id } };
  if (e.kind === "source" && s.ledger?.sources?.some((x) => x.id === e.id)) return { pane: "ledger", scope: { kind: "source", value: e.id } };
  const list = LIST_HOME[e.kind];
  return list ? { pane: list, scope: { kind: "item", value: e.id } } : null;
}

const RESOLVE_ORDER = ["finding", "pattern", "slug", "source", "proposal", "hint", "nudge", "insight", "intention", "gate",
  "session", "evidence", "association", "run", "cycle", "job"];

/** The item an id names. Ids are unique within a kind, not across kinds, so the kinds with a home win. */
export function resolveId(idx, id) {
  const hits = (idx?.byId.get(id) ?? []).map((i) => idx.entries[i]);
  const rank = (k) => { const r = RESOLVE_ORDER.indexOf(k); return r < 0 ? 99 : r; };
  return hits.reduce((best, e) => (best === null || rank(e.kind) < rank(best.kind) ? e : best), null);
}

/** The first item with an id, as the detail card names a link. */
export const firstWithId = (idx, id) => { const i = idx?.byId.get(id)?.[0]; return i === undefined ? null : idx.entries[i]; };

// ---- The list homes, over the index (`AppModel.listRows`, `visibleRows`, `ListPane.chips`) ----

/** A list's value for its chip column: "?" when the item has no such field, as Swift writes it. */
const chipValue = (e, col) => e.fields?.[col] ?? "?";

/**
 * The rows a list shows: its kinds, the chosen chip, every word of the
 * search in the item (any case), newest first. Items with the same time keep
 * the index's order.
 */
export function listRows(idx, spec, f) {
  const words = String(f?.search ?? "").toLowerCase().split(/\s+/).filter(Boolean);
  const kinds = new Set(spec?.kinds ?? []);
  const col = spec?.chipColumn;
  return (idx?.entries ?? [])
    .filter((e) => kinds.has(e.kind)
      && (f?.chip == null || (col != null && chipValue(e, col) === f.chip))
      && words.every((w) => e.hay.includes(w)))
    .sort((a, b) => ((b.at ?? "") > (a.at ?? "") ? 1 : (b.at ?? "") < (a.at ?? "") ? -1 : a.n - b.n));
}

/** The rows a list draws: the opened row first when the cap would hide it, then the first `cap` rows. */
export function visibleListRows(rows, cap, expanded) {
  const head = rows.slice(0, cap);
  if (!expanded || head.some((e) => e.id === expanded)) return head;
  const opened = rows.find((e) => e.id === expanded);
  return opened ? [opened, ...head] : head;
}

/**
 * A list's chips: every value its chip column takes across all of the list's
 * items (not only the filtered ones, as today), with how many items carry it;
 * the `shown` most common, ties by name.
 */
export function listChips(idx, spec, shown = 10) {
  const col = spec?.chipColumn;
  if (col == null) return [];
  const kinds = new Set(spec.kinds);
  const counts = new Map();
  for (const e of idx?.entries ?? []) if (kinds.has(e.kind)) counts.set(chipValue(e, col), (counts.get(chipValue(e, col)) ?? 0) + 1);
  return [...counts].map(([value, count]) => ({ value, count }))
    .sort((a, b) => b.count - a.count || (a.value < b.value ? -1 : a.value > b.value ? 1 : 0))
    .slice(0, shown);
}

/** How many items a list holds before any filter: the "of N" its caption names. */
export const listTotal = (idx, spec) => { const k = new Set(spec?.kinds ?? []); return (idx?.entries ?? []).filter((e) => k.has(e.kind)).length; };

/** Items whose links name this one: the way back along a link. */
export const backlinks = (idx, e) => (idx?.entries ?? []).filter((b) => b.uid !== e.uid && b.related?.includes(e.id));

/** A piece of an item's detail sentence that only restates a field ("exit 0" beside exit = 0). */
export function restates(part, fields) {
  return Object.entries(fields ?? {}).some(([k, v]) => v && (part === v || part === `${k} ${v}` || (v.length >= 3 && part.endsWith(` ${v}`))));
}
