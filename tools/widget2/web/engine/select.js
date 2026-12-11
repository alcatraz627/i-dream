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

/** A chip's count: the rows the current filters would keep with that chip added, as today's chips count. */
export function patternChipCounts(nodes, f, categories, trends) {
  const add = (set, v) => new Set([...set, v]);
  return {
    cats: Object.fromEntries(categories.map((c) => [c, patternRows(nodes, { ...f, cats: add(f.cats, c) }).length])),
    trends: Object.fromEntries(trends.map((t) => [t, patternRows(nodes, { ...f, trends: add(f.trends, t) }).length])),
  };
}
