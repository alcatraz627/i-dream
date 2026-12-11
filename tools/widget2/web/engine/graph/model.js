// The pattern graph as data: one node per drawn pattern, and every
// association as a whole group. A group of three or more members links each
// pair of its members; a pair two associations share is one edge that
// remembers both. Positions are added later by the layout.

/** Builds nodes, deduplicated edges, neighbours and each node's associations. */
export function buildGraph(section) {
  const nodes = (section?.nodes ?? []).map((n, i) => ({ ...n, i, x: 0, y: 0 }));
  const byId = new Map(nodes.map((n) => [n.id, n.i]));
  const assocs = section?.associations ?? [];
  const pairs = new Map();
  const assocOf = nodes.map(() => []);
  for (const a of assocs) {
    const idx = [...new Set(a.members)].map((m) => byId.get(m)).filter((i) => i != null);
    for (const i of idx) assocOf[i].push(a);
    for (let x = 0; x < idx.length; x++) {
      for (let y = x + 1; y < idx.length; y++) {
        const s = Math.min(idx[x], idx[y]), t = Math.max(idx[x], idx[y]);
        const k = `${s}-${t}`;
        if (!pairs.has(k)) pairs.set(k, { s, t, assoc: new Set() });
        pairs.get(k).assoc.add(a.id);
      }
    }
  }
  const edges = [...pairs.values()];
  const nbr = nodes.map(() => new Map());
  for (const e of edges) { nbr[e.s].set(e.t, e); nbr[e.t].set(e.s, e); }
  for (const list of assocOf) list.sort((a, b) => b.confidence - a.confidence || a.id.localeCompare(b.id));
  return { nodes, byId, edges, nbr, assocOf, assocs, assocById: new Map(assocs.map((a) => [a.id, a])) };
}

/** A node's neighbours, most shared associations first, then strongest. */
export function neighbours(g, i) {
  if (i == null || i < 0) return [];
  return [...g.nbr[i].keys()].sort((a, b) =>
    g.nbr[i].get(b).assoc.size - g.nbr[i].get(a).assoc.size || g.nodes[b].strength - g.nodes[a].strength || a - b);
}
