// Stars carry strength by size. Category borders and linked clouds give them a place on the chart.

import { clampLabel, shortText } from "../../engine/graph/labels.js";

const ANCHORS = {
  approach: [-280, 0],
  "user-preference": [280, 0],
  "tool-use": [-45, 255],
  architecture: [0, -255],
  domain: [260, 250],
};
const NAMES = {
  approach: "Approach", "user-preference": "User preference", "tool-use": "Tool use",
  architecture: "Architecture", domain: "Domain",
};
const TAU = Math.PI * 2;
const chartData = new WeakMap();

function colors(css) {
  const c = {
    surface: css("--surface"), lamp: css("--lamp"), rim: css("--chart-rim"),
    grid: css("--grid-ink"), edge: css("--edge"), accent: css("--accent"),
    hit: css("--hit"), text: css("--text"), quiet: css("--text-3"), warn: css("--err"), ok: css("--ok"),
    fill: +css("--hull-a"),
    dawn: css("color-scheme") === "light",
  };
  c.categories = Object.fromEntries(Object.keys(NAMES).map((key) => [key, css(`--c-${key}`)]));
  return c;
}

function color(c, category) {
  return c.categories[category] || c.quiet;
}

function circle(ctx, x, y, r) {
  ctx.beginPath();
  ctx.arc(x, y, r, 0, TAU);
}

function radius(n, k) {
  return (1.5 + Math.pow(Math.max(0, n.strength), 1.6) * 5.1) * Math.min(1.45, Math.max(.84, Math.sqrt(k)));
}

function backdrop(ctx, v) {
  const { W, H, c } = v;
  const sky = ctx.createRadialGradient(W * .45, H * .45, 0, W * .45, H * .45, Math.max(W, H) * .73);
  sky.addColorStop(0, c.lamp);
  sky.addColorStop(1, c.rim);
  ctx.fillStyle = sky;
  ctx.fillRect(0, 0, W, H);
  ctx.strokeStyle = c.grid;
  ctx.lineWidth = 1;
  ctx.beginPath();
  for (let x = 0; x <= W + 2; x += W / 10) {
    const bend = (x - W / 2) * .19;
    ctx.moveTo(x + bend, 0);
    ctx.quadraticCurveTo(x - bend, H / 2, x + bend, H);
  }
  for (let y = 18; y < H; y += Math.max(32, H / 10)) {
    ctx.moveTo(0, y);
    ctx.quadraticCurveTo(W / 2, y + 31, W, y);
  }
  ctx.stroke();
}

/** The engine's association members share a wash of ink. */
function clouds(ctx, v) {
  const { g, c, W, H } = v;
  let groups = chartData.get(g);
  if (!groups) {
    groups = g.assocs.map((a) => [...new Set(a.members.map((id) => g.byId.get(id)))].filter((i) => i !== undefined))
      .filter((members) => members.length >= 3);
    chartData.set(g, groups);
  }
  ctx.save();
  // On paper a wash laid over a wash only darkens, so stacked clouds would bury the stars:
  // the light palette lays them with source-over at a far lower strength.
  ctx.globalCompositeOperation = c.dawn ? "source-over" : "screen";
  const [litA, dimA] = c.dawn ? [.03, .01] : [.079, .022];
  for (const members of groups) {
    const lit = v.sel < 0 || members.includes(v.sel);
    for (const i of members) {
      if (!v.shown(i)) continue;
      const n = g.nodes[i];
      const [x, y] = v.toS(n.x, n.y);
      const r = Math.max(14, Math.min(52, (35 + 21 * n.strength) * v.k));
      if (x + r < 0 || y + r < 0 || x - r > W || y - r > H) continue;
      const glow = ctx.createRadialGradient(x, y, 0, x, y, r);
      glow.addColorStop(0, color(c, n.category));
      glow.addColorStop(1, "transparent");
      ctx.globalAlpha = lit ? litA : dimA;
      ctx.fillStyle = glow;
      ctx.fillRect(x - r, y - r, r * 2, r * 2);
    }
  }
  ctx.restore();
}

function territory(ctx, pts, pad) {
  const x = pts.reduce((sum, p) => sum + p[0], 0) / pts.length;
  const y = pts.reduce((sum, p) => sum + p[1], 0) / pts.length;
  const outer = pts.map(([px, py]) => {
    const norm = Math.hypot(px - x, py - y) || 1;
    return [px + pad * (px - x) / norm, py + pad * (py - y) / norm];
  });
  if (pts.length === 1) {
    circle(ctx, x, y, pad);
    return;
  }
  if (pts.length === 2) {
    const [a, b] = outer;
    const dx = b[0] - a[0], dy = b[1] - a[1];
    const length = Math.hypot(dx, dy) || 1;
    const nx = -dy * pad / length, ny = dx * pad / length;
    ctx.beginPath();
    ctx.moveTo(a[0] + nx, a[1] + ny);
    ctx.lineTo(b[0] + nx, b[1] + ny);
    ctx.quadraticCurveTo(b[0] + dx * pad / length, b[1] + dy * pad / length, b[0] - nx, b[1] - ny);
    ctx.lineTo(a[0] - nx, a[1] - ny);
    ctx.quadraticCurveTo(a[0] - dx * pad / length, a[1] - dy * pad / length, a[0] + nx, a[1] + ny);
    ctx.closePath();
    return;
  }
  ctx.beginPath();
  ctx.moveTo(...outer[0]);
  for (const p of outer.slice(1)) ctx.lineTo(...p);
  ctx.closePath();
}

function regions(ctx, v) {
  const { W, H, c, sel, g, k } = v;
  const picked = g.nodes[sel]?.category;
  const order = v.categories.slice().sort((a, b) => Number(b === picked) - Number(a === picked));
  // Names shrink with a small chart, and the zoom buttons' corner is kept clear of them.
  ctx.font = `italic 600 ${Math.max(11, Math.min(16, W / 30))}px "Iowan Old Style", Georgia, serif`;
  ctx.textAlign = "center";
  v.placer.take([W - 46, H - 96, 40, 90], true);
  for (const cat of order) {
    const { pts, label } = v.hull(cat);
    if (!pts.length) continue;
    ctx.strokeStyle = ctx.fillStyle = color(c, cat);
    const featured = !picked || cat === picked;
    const dim = v.catOn(cat) ? (featured ? 1 : .47) : .24;
    const pad = Math.min(19, Math.max(10, 17 * k));
    territory(ctx, pts, pad);
    ctx.globalAlpha = c.fill * dim;
    ctx.fill();
    ctx.globalAlpha = .72 * dim;
    ctx.setLineDash(c.dawn ? [4, 4] : [2, 5]);
    ctx.stroke();
    ctx.setLineDash([]);
    const text = (NAMES[cat] ?? cat).toUpperCase();
    const width = ctx.measureText(text).width + 22;
    const p = clampLabel(label[0], label[1] - pad - 6, width, W, H - 36);
    // Down in the corner a name stays left of the zoom buttons.
    if (p.y > H - 100 && p.x + width / 2 > W - 46) p.x = W - 46 - width / 2;
    while (!v.placer.take([p.x - width / 2, p.y - 14, width, 17])) {
      p.y += 18;
      if (p.y > H - 48) { p.y = H - 48; break; }
    }
    const left = { left: "‹ ", top: "⌃ " }[p.edge] ?? "";
    const right = { right: " ›", bottom: " ⌄" }[p.edge] ?? "";
    ctx.globalAlpha = dim;
    ctx.fillText(left + text + right, p.x, p.y);
    v.regionLabels.push({ cat, ...p });
  }
  ctx.globalAlpha = 1;
  ctx.textAlign = "left";
}

function link(ctx, v, from, to) {
  const a = v.g.nodes[from];
  const b = v.g.nodes[to];
  ctx.moveTo(...v.toS(a.x, a.y));
  ctx.lineTo(...v.toS(b.x, b.y));
}

function lines(ctx, v) {
  const { g, c, sel } = v;
  ctx.strokeStyle = c.edge;
  ctx.globalAlpha = sel < 0 ? .73 : .32;
  ctx.lineWidth = .75;
  ctx.beginPath();
  for (const e of g.edges) if (v.shown(e.s) && v.shown(e.t)) link(ctx, v, e.s, e.t);
  ctx.stroke();
  ctx.globalAlpha = 1;
  if (sel < 0) return;
  ctx.strokeStyle = c.accent;
  for (const [other, edge] of g.nbr[sel]) {
    ctx.lineWidth = 1.05 + Math.min(2, Math.log1p(edge.assoc.size)) * .43;
    ctx.beginPath();
    link(ctx, v, sel, other);
    ctx.stroke();
  }
}

function stars(ctx, v) {
  const { c, g, sel, W, H } = v;
  for (const n of g.nodes) {
    const [x, y] = v.toS(n.x, n.y);
    if (x < -18 || y < -18 || x > W + 18 || y > H + 18) continue;
    const r = radius(n, v.k);
    const ink = color(c, n.category);
    const unlinked = !g.nbr[n.i].size;
    const dim = !v.shown(n.i) || (sel >= 0 && !v.lit.has(n.i));
    ctx.globalAlpha = dim ? .24 : 1;
    if (c.dawn) {
      circle(ctx, x, y, r + .9);
      ctx.fillStyle = c.surface;
      ctx.fill();
      circle(ctx, x, y, r);
      ctx.fillStyle = unlinked ? c.quiet : ink;
      ctx.fill();
    } else {
      const halo = ctx.createRadialGradient(x, y, 0, x, y, r * 2.8);
      halo.addColorStop(0, "#fff");
      halo.addColorStop(.24, ink);
      halo.addColorStop(1, "transparent");
      ctx.fillStyle = halo;
      circle(ctx, x, y, r * 2.8);
      ctx.fill();
    }
    if (n.strength >= .72) {
      ctx.lineWidth = .75;
      ctx.strokeStyle = ink;
      if (c.dawn) circle(ctx, x, y, r + 3);
      else {
        ctx.beginPath();
        ctx.moveTo(x - r * 2.1, y); ctx.lineTo(x + r * 2.1, y);
        ctx.moveTo(x, y - r * 2.1); ctx.lineTo(x, y + r * 2.1);
      }
      ctx.stroke();
    }
    if (n.trend === "worsening" || n.trend === "reinforced") {
      ctx.strokeStyle = n.trend === "worsening" ? c.warn : c.ok;
      ctx.lineWidth = 1.5;
      ctx.beginPath();
      ctx.arc(x, y, r + 3.6, .32 * Math.PI, .68 * Math.PI);
      ctx.stroke();
    }
    if (v.match?.has(n.i) && v.shown(n.i)) {
      ctx.strokeStyle = c.hit;
      ctx.lineWidth = 1.3;
      circle(ctx, x, y, r + 5.5);
      ctx.stroke();
    }
  }
  ctx.globalAlpha = 1;
}

function reticle(ctx, v, i, full = false) {
  const n = v.g.nodes[i];
  const [x, y] = v.toS(n.x, n.y);
  const r = radius(n, v.k) + (full ? 8 : 5);
  ctx.strokeStyle = v.c.accent;
  ctx.lineWidth = 1.3;
  circle(ctx, x, y, r);
  ctx.stroke();
  if (!full) return;
  ctx.beginPath();
  for (let a = Math.PI / 4; a < TAU; a += Math.PI / 2) {
    const dx = Math.cos(a), dy = Math.sin(a);
    ctx.moveTo(x + dx * (r + 3), y + dy * (r + 3));
    ctx.lineTo(x + dx * (r + 9), y + dy * (r + 9));
  }
  ctx.stroke();
}

/** Where a name may go beside its star, in the order tried: right above, right below, then the left. */
const SPOTS = [[1, -1], [1, 1], [-1, -1], [-1, 1]];
/** A selected star's neighbours that get a name: the most associated first, the rest are on the card. */
const NAMED = 8;

function nameStar(ctx, v, i, selected = false) {
  const n = v.g.nodes[i];
  const [x, y] = v.toS(n.x, n.y);
  if (x < 0 || y < 0 || x > v.W || y > v.H) return;
  const text = shortText(n.text, selected ? 42 : 24);
  ctx.font = "12px -apple-system, sans-serif";
  const width = ctx.measureText(text).width + 12;
  if (width > v.W - 14) return;
  for (const [sx, sy] of SPOTS) {
    const p = clampLabel(x + sx * (17 + width / 2), y + sy * 15, width, v.W, v.H - 31);
    const box = [p.x - width / 2, p.y - 13, width, 19];
    // The selected name is always drawn, at the first spot.
    if (!v.placer.take(box, selected && sx === 1 && sy === -1)) continue;
    ctx.fillStyle = v.c.surface;
    ctx.beginPath();
    ctx.roundRect(...box, 4);
    ctx.fill();
    if (selected) { ctx.strokeStyle = v.c.accent; ctx.lineWidth = .9; ctx.stroke(); }
    ctx.fillStyle = v.c.text;
    ctx.fillText(text, box[0] + 6, p.y);
    return;
  }
}

/** The neighbours worth naming around the selected star. */
function named(v) {
  const edges = v.g.nbr[v.sel];
  return [...v.lit].filter((i) => i !== v.sel)
    .sort((a, b) => edges.get(b).assoc.size - edges.get(a).assoc.size || v.g.nodes[b].strength - v.g.nodes[a].strength)
    .slice(0, NAMED);
}

export const patterns = {
  layout: {
    version: 1,
    linkDistance: { same: 43, cross: 98 },
    anchors: (cats) => Object.fromEntries(cats.map((cat, i) => [
      cat, ANCHORS[cat] ?? [Math.cos(i * 1.6) * 290, Math.sin(i * 1.6) * 290],
    ])),
  },
  colors,
  wingName: (cat) => NAMES[cat] ?? cat,
  legend: [
    { mark: "atlas-star", text: "larger star: stronger pattern" },
    { mark: "atlas-haze", text: "nebula: linked patterns" },
    { mark: "atlas-warn", text: "red arc: worsening" },
    { mark: "atlas-ok", text: "green arc: reinforced" },
  ],
  drawMain(ctx, v) {
    backdrop(ctx, v);
    clouds(ctx, v);
    regions(ctx, v);
    lines(ctx, v);
    stars(ctx, v);
    if (v.sel < 0) return;
    reticle(ctx, v, v.sel, true);
    nameStar(ctx, v, v.sel, true);
    for (const i of named(v)) nameStar(ctx, v, i);
  },
  drawOverlay(ctx, v) {
    ctx.clearRect(0, 0, v.W, v.H);
    if (v.group) {
      const members = new Set(v.group);
      ctx.strokeStyle = v.c.accent;
      ctx.lineWidth = 1.5;
      ctx.beginPath();
      for (const i of members) {
        for (const j of v.g.nbr[i].keys()) if (j > i && members.has(j)) link(ctx, v, i, j);
      }
      ctx.stroke();
      for (const i of members) reticle(ctx, v, i);
    }
    for (const i of new Set([v.cursor, v.hov, v.kf])) {
      if (i >= 0 && i !== v.sel) reticle(ctx, v, i);
    }
  },
};
