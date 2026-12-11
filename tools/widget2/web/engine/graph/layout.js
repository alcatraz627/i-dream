// Where each pattern sits on the map. The layout runs once per graph and is
// stored by the graph's key (SPEC.md §4.3): the sorted node ids with their
// categories, the sorted edges with their weights, and the look's layout
// settings. Positions are stored by id, never by array position, so a record
// that lists the same patterns in another order gets the same map. When the
// graph changes a little, kept ids keep their places and only the newcomers
// settle in.

/** SHA-256 of a string, as hex. Small and synchronous; the custom scheme is not a secure context. */
export function sha256(text) {
  const K = [];
  for (let n = 2, c = 0; c < 64; n++) {
    let p = true;
    for (let d = 2; d * d <= n; d++) if (n % d === 0) { p = false; break; }
    if (p) { K.push((Math.cbrt(n) % 1) * 2 ** 32 | 0); c++; }
  }
  const Hs = [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];
  const bytes = new TextEncoder().encode(text);
  const len = bytes.length, total = ((len + 9 + 63) >> 6) << 6;
  const m = new Uint8Array(total);
  m.set(bytes);
  m[len] = 0x80;
  const dv = new DataView(m.buffer);
  dv.setUint32(total - 4, (len * 8) >>> 0);
  dv.setUint32(total - 8, Math.floor((len * 8) / 2 ** 32));
  const w = new Uint32Array(64);
  const r = (x, n) => (x >>> n) | (x << (32 - n));
  for (let o = 0; o < total; o += 64) {
    for (let i = 0; i < 16; i++) w[i] = dv.getUint32(o + i * 4);
    for (let i = 16; i < 64; i++) {
      const s0 = r(w[i - 15], 7) ^ r(w[i - 15], 18) ^ (w[i - 15] >>> 3);
      const s1 = r(w[i - 2], 17) ^ r(w[i - 2], 19) ^ (w[i - 2] >>> 10);
      w[i] = (w[i - 16] + s0 + w[i - 7] + s1) | 0;
    }
    let [a, b, c, d, e, f, g, h] = Hs;
    for (let i = 0; i < 64; i++) {
      const t1 = (h + (r(e, 6) ^ r(e, 11) ^ r(e, 25)) + ((e & f) ^ (~e & g)) + K[i] + w[i]) | 0;
      const t2 = ((r(a, 2) ^ r(a, 13) ^ r(a, 22)) + ((a & b) ^ (a & c) ^ (b & c))) | 0;
      h = g; g = f; f = e; e = (d + t1) | 0; d = c; c = b; b = a; a = (t1 + t2) | 0;
    }
    Hs[0] += a; Hs[1] += b; Hs[2] += c; Hs[3] += d; Hs[4] += e; Hs[5] += f; Hs[6] += g; Hs[7] += h;
  }
  return Hs.map((x) => (x >>> 0).toString(16).padStart(8, "0")).join("");
}

/** The graph's layout key: first 12 hex of SHA-256 over what decides the positions. */
export function layoutKey(g, theme) {
  const L = theme.patterns.layout;
  const ids = g.nodes.map((n) => `${n.id}:${n.category}`).sort();
  const es = g.edges.map((e) => { const a = g.nodes[e.s].id, b = g.nodes[e.t].id; return `${a < b ? a : b}-${a < b ? b : a}:${e.assoc.size}`; }).sort();
  const cats = [...new Set(g.nodes.map((n) => n.category))].sort();
  return sha256(JSON.stringify([ids, es, theme.id, L.version, L.linkDistance, L.anchors(cats)])).slice(0, 12);
}

/** A number in [0, 1) from a string, so a node's start does not depend on list order. */
function unit(s, salt) {
  let h = 2166136261 ^ salt;
  for (let i = 0; i < s.length; i++) h = Math.imul(h ^ s.charCodeAt(i), 16777619);
  return ((h >>> 0) % 100000) / 100000;
}

/**
 * Places every node. `prev` is an id -> [x, y] map from a stored layout: a node
 * found there keeps its place, and when at most a fifth of the nodes are new,
 * only 60 settling steps run. Returns {positions, ms, kept, full}.
 */
export function computeLayout(g, theme, prev = null) {
  const t0 = performance.now();
  const L = theme.patterns.layout;
  const cats = [...new Set(g.nodes.map((n) => n.category))].sort();
  const A = L.anchors(cats);
  // Work in id order, so the result is the same whatever order the record lists the rows in.
  const order = g.nodes.map((n) => n.i).sort((a, b) => (g.nodes[a].id < g.nodes[b].id ? -1 : 1));
  const N = order.length;
  const pos = new Map(order.map((i, k) => [i, k]));
  const x = new Float64Array(N), y = new Float64Array(N), vx = new Float64Array(N), vy = new Float64Array(N);
  const fixed = new Uint8Array(N);
  let kept = 0;
  for (let k = 0; k < N; k++) {
    const n = g.nodes[order[k]];
    const p = prev?.[n.id];
    if (p) { x[k] = p[0]; y[k] = p[1]; fixed[k] = 1; kept++; continue; }
    const a = A[n.category] ?? [0, 0];
    x[k] = a[0] + (unit(n.id, 1) - 0.5) * 160;
    y[k] = a[1] + (unit(n.id, 2) - 0.5) * 160;
  }
  // A newcomer starts beside its strongest kept neighbour.
  if (kept) {
    for (let k = 0; k < N; k++) {
      if (fixed[k]) continue;
      const i = order[k];
      let best = -1;
      for (const [j, e] of g.nbr[i]) if (fixed[pos.get(j)] && (best < 0 || e.assoc.size > g.nbr[i].get(best).assoc.size)) best = j;
      if (best >= 0) { const b = pos.get(best); x[k] = x[b] + (unit(g.nodes[i].id, 3) - 0.5) * 30; y[k] = y[b] + (unit(g.nodes[i].id, 4) - 0.5) * 30; }
    }
  }
  const full = !prev || kept < N * 0.8;
  const IT = full ? 420 : 60;
  const deg = order.map((i) => g.nbr[i].size);
  const E = g.edges.map((e) => [pos.get(e.s), pos.get(e.t), g.nodes[e.s].category === g.nodes[e.t].category]);
  const cat = order.map((i) => A[g.nodes[i].category] ?? [0, 0]);
  const move = (k) => full || !fixed[k];
  // A grid cutoff keeps repulsion near O(n) past 400 nodes; below that the plain pass is cheaper.
  const CUT = 300, CUT2 = CUT * CUT;
  for (let it = 0; it < IT; it++) {
    const al = 1 - it / IT;
    const pair = (a, b) => {
      let dx = x[b] - x[a], dy = y[b] - y[a], d2 = dx * dx + dy * dy;
      if (d2 < 1) { dx = unit(String(a * 31 + b), it) - 0.5; dy = unit(String(b * 17 + a), it) - 0.5; d2 = 1; }
      if (d2 > CUT2) return;
      const f = (760 / d2) * al, d = Math.sqrt(d2);
      const fx = (dx / d) * f, fy = (dy / d) * f;
      vx[a] -= fx; vy[a] -= fy; vx[b] += fx; vy[b] += fy;
      if (d < 21) { const p = ((21 - d) / d) * 0.3; vx[a] -= dx * p; vy[a] -= dy * p; vx[b] += dx * p; vy[b] += dy * p; }
    };
    if (N <= 400) {
      for (let a = 0; a < N; a++) for (let b = a + 1; b < N; b++) pair(a, b);
    } else {
      const cells = new Map();
      for (let k = 0; k < N; k++) { const c = `${Math.floor(x[k] / CUT)},${Math.floor(y[k] / CUT)}`; (cells.get(c) ?? cells.set(c, []).get(c)).push(k); }
      for (let a = 0; a < N; a++) {
        const cx = Math.floor(x[a] / CUT), cy = Math.floor(y[a] / CUT);
        for (let ox = -1; ox <= 1; ox++) for (let oy = -1; oy <= 1; oy++) for (const b of cells.get(`${cx + ox},${cy + oy}`) ?? []) if (b > a) pair(a, b);
      }
    }
    for (const [a, b, same] of E) {
      const dx = x[b] - x[a], dy = y[b] - y[a], d = Math.sqrt(dx * dx + dy * dy) || 1;
      const k = ((same ? 0.05 : 0.012) / Math.sqrt(Math.min(deg[a], deg[b]) || 1)) * al;
      const f = (d - (same ? L.linkDistance.same : L.linkDistance.cross)) * k;
      vx[a] += (dx / d) * f; vy[a] += (dy / d) * f; vx[b] -= (dx / d) * f; vy[b] -= (dy / d) * f;
    }
    for (let k = 0; k < N; k++) {
      if (!move(k)) { vx[k] = 0; vy[k] = 0; continue; }
      const pull = deg[k] ? 0.010 : 0.022;
      vx[k] += (cat[k][0] - x[k]) * pull * (0.4 + al); vy[k] += (cat[k][1] - y[k]) * pull * (0.4 + al);
      vx[k] *= 0.55; vy[k] *= 0.55; x[k] += vx[k]; y[k] += vy[k];
    }
  }
  const positions = {};
  for (let k = 0; k < N; k++) positions[g.nodes[order[k]].id] = [Math.round(x[k] * 10) / 10, Math.round(y[k] * 10) / 10];
  return { positions, ms: Math.round(performance.now() - t0), kept, full };
}

/** Puts stored positions on the nodes; returns how many ids it found. */
export function apply(g, positions) {
  let hit = 0;
  for (const n of g.nodes) { const p = positions?.[n.id]; if (p) { n.x = p[0]; n.y = p[1]; hit++; } }
  return hit;
}
