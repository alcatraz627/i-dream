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

/** A chip's count: the rows the current filters would keep with that chip added, as today's chips count. */
export function patternChipCounts(nodes, f, categories, trends) {
  const add = (set, v) => new Set([...set, v]);
  return {
    cats: Object.fromEntries(categories.map((c) => [c, patternRows(nodes, { ...f, cats: add(f.cats, c) }).length])),
    trends: Object.fromEntries(trends.map((t) => [t, patternRows(nodes, { ...f, trends: add(f.trends, t) }).length])),
  };
}
