// The terrain is sampled in world coordinates, so panning and zooming reuse it.
const SIGMA = 30;
const MARGIN = SIGMA * 3;
const FIELD_FLOOR = .18;
const MAX_GRID = 192;
const ISOLINES = [.18, .30, .48, .70, 1, 1.45, 2, 2.8, 3.8, 5, 6.7, 9, 12, 16, 22, 30];
const cache = new WeakMap();

// Edge pairs for the four corners of a marching square, clockwise from top left.
const CASES = [
  [], [[2, 3]], [[1, 2]], [[1, 3]], [[0, 1]], [[0, 1], [2, 3]], [[0, 2]], [[0, 3]],
  [[0, 3]], [[0, 2]], [[0, 3], [1, 2]], [[0, 1]], [[1, 3]], [[1, 2]], [[2, 3]], [],
];
const CORNERS = [[0, 0], [1, 0], [1, 1], [0, 1]];

function isolines(total, owner, cols, rows, cats) {
  const paths = [];
  for (const [level, threshold] of ISOLINES.entries()) {
    const byCat = new Map();
    for (let y = 0; y < rows - 1; y++) {
      for (let x = 0; x < cols - 1; x++) {
        const i = y * cols + x;
        const ids = [i, i + 1, i + cols + 1, i + cols];
        const v = ids.map((id) => total[id]);
        const mask = (v[0] >= threshold ? 8 : 0) | (v[1] >= threshold ? 4 : 0)
          | (v[2] >= threshold ? 2 : 0) | (v[3] >= threshold ? 1 : 0);
        if (mask === 0 || mask === 15) continue;
        const corner = v.indexOf(Math.max(...v));
        const cat = cats[owner[ids[corner]]];
        let path = byCat.get(cat);
        if (!path) { path = new Path2D(); byCat.set(cat, path); }
        let pairs = CASES[mask];
        if ((mask === 5 || mask === 10) && v.reduce((a, b) => a + b, 0) >= 4 * threshold) {
          pairs = CASES[mask === 5 ? 10 : 5];
        }
        for (const pair of pairs) {
          const [a, b] = pair.map((edge) => {
            const next = (edge + 1) % 4;
            const f = (threshold - v[edge]) / (v[next] - v[edge]);
            const [ax, ay] = CORNERS[edge], [bx, by] = CORNERS[next];
            return [x + ax + f * (bx - ax), y + ay + f * (by - ay)];
          });
          path.moveTo(...a);
          path.lineTo(...b);
        }
      }
    }
    if (byCat.size) paths.push({ index: level % 4 === 3, byCat });
  }
  return paths;
}

/** The largest connected part of each tinted hill owns its label. */
function labelCells(owner, strongest, cols, rows) {
  const seen = new Uint8Array(owner.length);
  const largest = new Map();
  for (let start = 0; start < owner.length; start++) {
    if (seen[start] || owner[start] < 0) continue;
    const cat = owner[start];
    const queue = [start];
    seen[start] = 1;
    let best = start;
    for (let cursor = 0; cursor < queue.length; cursor++) {
      const i = queue[cursor], x = i % cols, y = Math.floor(i / cols);
      if (strongest[i] > strongest[best]) best = i;
      const adjacent = [];
      if (x > 0) adjacent.push(i - 1);
      if (x < cols - 1) adjacent.push(i + 1);
      if (y > 0) adjacent.push(i - cols);
      if (y < rows - 1) adjacent.push(i + cols);
      for (const j of adjacent) {
        if (seen[j] || owner[j] !== cat) continue;
        seen[j] = 1;
        queue.push(j);
      }
    }
    if (queue.length > (largest.get(cat)?.size ?? 0)) largest.set(cat, { size: queue.length, cell: best });
  }
  return largest;
}

function build(nodes, cats) {
  if (!nodes.length) return null;
  let minX = Infinity, minY = Infinity, maxX = -Infinity, maxY = -Infinity;
  for (const n of nodes) {
    minX = Math.min(minX, n.x); minY = Math.min(minY, n.y);
    maxX = Math.max(maxX, n.x); maxY = Math.max(maxY, n.y);
  }
  const x0 = minX - MARGIN, y0 = minY - MARGIN;
  const w = maxX - minX + 2 * MARGIN, h = maxY - minY + 2 * MARGIN;
  const step = Math.max(4, Math.max(w, h) / (MAX_GRID - 2));
  const cols = 1 + Math.ceil(w / step), rows = 1 + Math.ceil(h / step);
  const fields = new Map(cats.map((c) => [c, new Float32Array(cols * rows)]));
  const reach = MARGIN / step;
  const factor = step * step / (2 * SIGMA * SIGMA);
  for (const n of nodes) {
    const field = fields.get(n.category);
    const gx = (n.x - x0) / step, gy = (n.y - y0) / step;
    const weight = .55 + 1.5 * Math.max(0, n.strength);
    for (let y = Math.max(0, Math.ceil(gy - reach)); y < rows && y <= gy + reach; y++) {
      const row = y * cols, dy2 = (y - gy) ** 2;
      for (let x = Math.max(0, Math.ceil(gx - reach)); x < cols && x <= gx + reach; x++) {
        field[row + x] += weight * Math.exp(-factor * ((x - gx) ** 2 + dy2));
      }
    }
  }
  const total = new Float32Array(cols * rows);
  const strongest = new Float32Array(total.length);
  const owner = new Int16Array(total.length).fill(-1);
  for (const [cat, name] of cats.entries()) {
    const field = fields.get(name);
    for (let i = 0; i < total.length; i++) {
      total[i] += field[i];
      if (field[i] > strongest[i]) { strongest[i] = field[i]; owner[i] = cat; }
    }
  }
  for (let i = 0; i < total.length; i++) {
    if (total[i] < FIELD_FLOOR) owner[i] = -1;
  }
  const labels = [...labelCells(owner, strongest, cols, rows)].map(([cat, { cell }]) => ({
    cat: cats[cat], cell, x: x0 + (cell % cols) * step, y: y0 + Math.floor(cell / cols) * step,
  }));
  return { cats, x0, y0, step, cols, rows, owner, total, labels, paths: isolines(total, owner, cols, rows, cats) };
}

export function terrainFor(view) {
  const cats = view.categories.filter(view.catOn);
  const key = cats.join(",");
  const recent = cache.get(view.g) ?? new Map();
  if (!cache.has(view.g)) cache.set(view.g, recent);
  if (recent.has(key)) {
    const found = recent.get(key);
    recent.delete(key);
    recent.set(key, found);
    return found;
  }
  const active = new Set(cats);
  const next = build(view.g.nodes.filter((n) => active.has(n.category)), cats);
  recent.set(key, next);
  if (recent.size > 2) recent.delete(recent.keys().next().value);
  return next;
}

/** The slope shade and category tint share the same cells as the labels. */
export function terrainImage(terrain, colors) {
  if (terrain.ink === colors) return terrain.image;
  const { cols, rows, cats, owner, total } = terrain;
  const image = terrain.image ?? document.createElement("canvas");
  image.width = cols;
  image.height = rows;
  const ctx = image.getContext("2d");
  const pixels = ctx.createImageData(cols, rows);
  const inks = cats.map((cat) => {
    const color = Number.parseInt((colors.tint[cat] || colors.ink).slice(1), 16);
    return [color >> 16, (color >> 8) & 255, color & 255];
  });
  for (let i = 0; i < owner.length; i++) {
    if (owner[i] < 0) continue;
    const shade = Math.max(-.25, Math.min(.25, (total[i] - (total[i - cols - 1] ?? total[i])) * .19));
    const alpha = colors.paper ? .40 + shade : .17 + shade * .35;
    pixels.data.set([...inks[owner[i]], Math.round(alpha * 255)], i * 4);
  }
  ctx.putImageData(pixels, 0, 0);
  terrain.ink = colors;
  terrain.image = image;
  return image;
}
