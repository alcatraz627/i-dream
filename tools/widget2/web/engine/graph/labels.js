// Label placement on the map. Node labels skip a spot another label holds
// unless forced; region labels are clamped inside the view, and one pushed in
// from off the edge carries an arrow pointing to where its region lies (E6).

export function createPlacer() {
  const placed = [];
  return {
    /** Reserves a rectangle; returns false when it overlaps one already placed and force is off. */
    take(r, force) {
      if (!force && placed.some((p) => r[0] < p[0] + p[2] && p[0] < r[0] + r[2] && r[1] < p[1] + p[3] && p[1] < r[1] + r[3])) return false;
      placed.push(r);
      return true;
    },
  };
}

/**
 * Clamps a label of width w centred at (x, y) inside a W x H view with a margin.
 * Returns {x, y, edge}: edge is "left", "right", "top", "bottom" or null.
 */
export function clampLabel(x, y, w, W, H, m = 8) {
  let edge = null;
  let cx = x, cy = y;
  if (cx - w / 2 < m) { cx = m + w / 2; edge = "left"; }
  if (cx + w / 2 > W - m) { cx = W - m - w / 2; edge = "right"; }
  if (cy < m + 12) { cy = m + 12; edge = edge ?? "top"; }
  if (cy > H - m) { cy = H - m; edge = edge ?? "bottom"; }
  return { x: cx, y: cy, edge };
}

/** Words up to n characters, cut between words; never an ellipsis (the UI brief rules it out). */
export function shortText(t, n) {
  const words = String(t).replace(/\s*—\s*/g, ", ").split(" ");
  let s = "";
  for (const w of words) {
    if ((s ? s.length + 1 : 0) + w.length > n) return s || w.slice(0, n);
    s = s ? `${s} ${w}` : w;
  }
  return s;
}

/** Where a name may go beside its node, in the order tried: right above, right below, then the left. */
export const NAME_SPOTS = [[1, -1], [1, 1], [-1, -1], [-1, 1]];

/** The neighbours of the selected node that get a name: the most associated first (then the strongest), at most `limit`; the rest are on its card. */
export function nameOrder(v, limit = 8) {
  const edges = v.g.nbr[v.sel];
  return [...v.lit].filter((i) => i !== v.sel)
    .sort((a, b) => edges.get(b).assoc.size - edges.get(a).assoc.size || v.g.nodes[b].strength - v.g.nodes[a].strength)
    .slice(0, limit);
}
