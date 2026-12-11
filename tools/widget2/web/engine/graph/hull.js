// The outline around a set of points: the convex hull (monotone chain), and
// where a region's label goes on it.

export function hull(pts) {
  if (pts.length < 3) return pts.slice();
  const p = pts.slice().sort((a, b) => a[0] - b[0] || a[1] - b[1]);
  const cr = (o, a, b) => (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0]);
  const lo = [], up = [];
  for (const q of p) { while (lo.length >= 2 && cr(lo[lo.length - 2], lo[lo.length - 1], q) <= 0) lo.pop(); lo.push(q); }
  for (const q of p.reverse()) { while (up.length >= 2 && cr(up[up.length - 2], up[up.length - 1], q) <= 0) up.pop(); up.push(q); }
  return lo.slice(0, -1).concat(up.slice(0, -1));
}

/** The top centre of a hull: where a region's name sits. */
export function labelPoint(h) {
  let top = Infinity, cx = 0;
  for (const p of h) { if (p[1] < top) top = p[1]; cx += p[0]; }
  return [cx / (h.length || 1), top];
}
