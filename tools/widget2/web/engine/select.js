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
    .filter((e) => (!groups.size || e.groups.some((g) => groups.has(g))) && (!q || e.slug.includes(q)))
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
