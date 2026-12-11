import { clampLabel, shortText, NAME_SPOTS, nameOrder } from "../../engine/graph/labels.js";
import { controls, pulseFor } from "./flair.js";

const TAU = Math.PI * 2;
const NAMES = { approach: "Approach", "user-preference": "Preference", "tool-use": "Tool use", architecture: "Architecture", domain: "Domain" };
const ANCHOR = { approach: [-285, 15], "user-preference": [285, 15], "tool-use": [0, -270], architecture: [-135, 245], domain: [150, 245] };
const wingName = (cat) => NAMES[cat] ?? cat;
const stain = (v, n) => v.c.cat[n.category] ?? v.c.accent;

function colors(css) {
  return {
    surface: css("--surface"), lamp: css("--culture-field-core"), rim: css("--culture-field-rim"),
    aperture: css("--culture-aperture"), bright: css("--culture-bright") === "1",
    edge: css("--edge"), hit: css("--hit"), text: css("--text"),
    accent: css("--accent"), ok: css("--ok"), err: css("--err"),
    cat: Object.fromEntries(Object.keys(NAMES).map((cat) => [cat, css(`--c-${cat}`)])),
  };
}

function field(ctx, v) {
  const { W, H, c } = v;
  ctx.clearRect(0, 0, W, H);
  const radius = Math.min(W, H) * .47;
  const gradient = ctx.createRadialGradient(W / 2, H / 2, 0, W / 2, H / 2, Math.max(W, H) * .62);
  gradient.addColorStop(0, c.lamp);
  gradient.addColorStop(1, c.rim);
  ctx.fillStyle = gradient;
  ctx.fillRect(0, 0, W, H);
  ctx.beginPath();
  ctx.arc(W / 2, H / 2, radius, 0, TAU);
  ctx.strokeStyle = c.aperture;
  ctx.setLineDash([1, 6]);
  ctx.lineWidth = 1;
  ctx.stroke();
  ctx.setLineDash([]);
}

function membrane(ctx, v, cat) {
  const { pts, label } = v.hull(cat);
  if (!pts.length) return null;
  const ink = v.c.cat[cat] ?? v.c.accent;
  const dim = !v.catOn(cat) || (v.sel >= 0 && v.g.nodes[v.sel].category !== cat);
  const pad = Math.min(36, 10 + v.k * 6);
  ctx.save();
  ctx.lineCap = "round";
  ctx.lineJoin = "round";
  ctx.fillStyle = ctx.strokeStyle = ink;
  ctx.beginPath();
  if (pts.length === 1) ctx.arc(...pts[0], .6, 0, TAU);
  else {
    ctx.moveTo(...pts[0]);
    for (const point of pts.slice(1)) ctx.lineTo(...point);
    if (pts.length > 2) ctx.closePath();
  }
  // The broader stroke leaves a stained rim around the filled territory.
  ctx.lineWidth = 2 * pad + (v.c.bright ? 2 : 5);
  ctx.globalAlpha = dim ? .085 : (v.c.bright ? .32 : .24);
  ctx.stroke();
  ctx.lineWidth = 2 * pad;
  ctx.fillStyle = ctx.strokeStyle = v.c.lamp;
  ctx.globalAlpha = dim ? .15 : .91;
  ctx.fill();
  ctx.stroke();
  ctx.fillStyle = ctx.strokeStyle = ink;
  ctx.globalAlpha = dim ? .035 : (v.c.bright ? .12 : .065);
  ctx.fill();
  ctx.stroke();
  ctx.restore();
  return { cat, x: label[0], y: Math.min(...pts.map((p) => p[1])) - pad - 9, ink, dim };
}

function labels(ctx, v, regions) {
  ctx.font = "650 10.5px -apple-system, sans-serif";
  ctx.textAlign = "center";
  ctx.textBaseline = "middle";
  v.placer.take([8, v.H - 47, 142, 39], true);
  v.placer.take([v.W - 108, v.H - 44, 100, 36], true);
  for (const region of regions) {
    const name = wingName(region.cat).toUpperCase();
    const width = ctx.measureText(name).width + 8;
    const p = clampLabel(region.x, region.y, width, v.W, v.H - 40);
    for (const dy of [0, 15, -15, 30, -30]) {
      const y = Math.min(v.H - 50, Math.max(16, p.y + dy));
      if (!v.placer.take([p.x - width / 2, y - 6, width, 13])) continue;
      ctx.fillStyle = region.ink;
      ctx.strokeStyle = v.c.lamp;
      ctx.globalAlpha = region.dim ? .62 : 1;
      ctx.lineWidth = 3;
      const arrow = { left: "← ", right: " →", top: "↑ ", bottom: " ↓" }[p.edge] ?? "";
      const title = p.edge === "right" || p.edge === "bottom" ? name + arrow : arrow + name;
      ctx.strokeText(title, p.x, y);
      ctx.fillText(title, p.x, y);
      v.regionLabels.push({ cat: region.cat, edge: p.edge, x: p.x, y });
      break;
    }
  }
  ctx.globalAlpha = 1;
}

function filament(ctx, v, a, b) {
  const [x1, y1] = v.toS(a.x, a.y), [x2, y2] = v.toS(b.x, b.y);
  const cx = (x1 + x2) / 2 - (y2 - y1) * .12;
  const cy = (y1 + y2) / 2 + (x2 - x1) * .12;
  ctx.moveTo(x1, y1);
  ctx.quadraticCurveTo(cx, cy, x2, y2);
}

function edges(ctx, v) {
  const ns = v.g.nodes;
  ctx.lineCap = "round";
  ctx.globalAlpha = v.sel < 0 ? 1 : .34;
  ctx.strokeStyle = v.c.edge;
  ctx.lineWidth = .8;
  ctx.beginPath();
  for (const e of v.g.edges) {
    if (v.shown(e.s) || v.shown(e.t)) filament(ctx, v, ns[e.s], ns[e.t]);
  }
  ctx.stroke();
  if (v.sel < 0) return;
  ctx.globalAlpha = .85;
  for (const [i, e] of v.g.nbr[v.sel]) {
    ctx.beginPath();
    ctx.lineWidth = 1.15 + Math.min(4, e.assoc.size) * .22;
    ctx.strokeStyle = stain(v, ns[i]);
    filament(ctx, v, ns[v.sel], ns[i]);
    ctx.stroke();
  }
}

function radius(n, k) {
  return (2.2 + n.strength * 5.7) * Math.sqrt(Math.max(.63, Math.min(6, k)));
}

function ring(ctx, x, y, r) {
  ctx.beginPath();
  ctx.arc(x, y, r, 0, TAU);
}

function cell(ctx, v, n) {
  const [x, y] = v.toS(n.x, n.y);
  if (x < -24 || y < -24 || x > v.W + 24 || y > v.H + 24) return;
  const r = radius(n, v.k), ink = stain(v, n);
  const lit = v.sel >= 0 ? v.lit.has(n.i) : v.shown(n.i);
  const opacity = lit ? 1 : .19;
  ctx.fillStyle = ctx.strokeStyle = ink;
  if (!v.c.bright && lit) {
    ctx.globalAlpha = .10;
    ring(ctx, x, y, r * 1.75);
    ctx.fill();
  }
  ring(ctx, x, y, r);
  ctx.globalAlpha = .24 * opacity;
  ctx.fill();
  ctx.globalAlpha = .93 * opacity;
  ctx.lineWidth = v.sel === n.i ? 2 : 1.15;
  ctx.stroke();
  ring(ctx, x - r * .18, y - r * .15, Math.max(.9, r * .33));
  ctx.fill();
  if (n.trend === "new" || n.trend === "worsening" || n.trend === "reinforced") {
    ctx.strokeStyle = n.trend === "worsening" ? v.c.err : n.trend === "reinforced" ? v.c.ok : ink;
    ctx.lineWidth = n.trend === "worsening" ? 2.2 : 1.25;
    ctx.globalAlpha = (n.trend === "new" ? .48 : .90) * opacity;
    ctx.setLineDash(n.trend === "worsening" ? [2, 2] : []);
    ring(ctx, x, y, r + 3);
    ctx.stroke();
    ctx.setLineDash([]);
  }
}

function highlight(ctx, v, i, color, dash) {
  const n = v.g.nodes[i];
  if (!n) return;
  const [x, y] = v.toS(n.x, n.y);
  ctx.globalAlpha = 1;
  ctx.strokeStyle = color;
  ctx.lineWidth = 1.5;
  ctx.setLineDash(dash ? [3, 2] : []);
  ring(ctx, x, y, radius(n, v.k) + 5);
  ctx.stroke();
  ctx.setLineDash([]);
}

function names(ctx, v) {
  if (v.sel < 0 && v.k < 1.75) return;
  ctx.font = "500 11px -apple-system, sans-serif";
  ctx.textAlign = "left";
  ctx.textBaseline = "middle";
  ctx.globalAlpha = 1;
  ctx.fillStyle = v.c.text;
  ctx.strokeStyle = v.c.lamp;
  ctx.lineWidth = 4;
  // The selected cell first, then its most associated neighbours; the rest are on the card.
  const order = v.sel >= 0 ? [v.sel, ...nameOrder(v)] : v.g.nodes.filter((n) => v.shown(n.i)).map((n) => n.i);
  for (const i of order) {
    const n = v.g.nodes[i];
    const [x, y] = v.toS(n.x, n.y);
    const text = shortText(n.text, i === v.sel ? 34 : 21);
    const w = ctx.measureText(text).width + 6;
    for (const [sx, sy] of NAME_SPOTS) {
      const p = clampLabel(x + sx * (w / 2 + radius(n, v.k) + 7), y + sy * 10, w, v.W, v.H - 40);
      if (i !== v.sel && p.edge) continue;
      if (!v.placer.take([p.x - w / 2, p.y - 9, w, 18], i === v.sel && sx === 1 && sy === -1)) continue;
      ctx.strokeText(text, p.x - w / 2 + 3, p.y);
      ctx.fillText(text, p.x - w / 2 + 3, p.y);
      break;
    }
  }
}

export const patterns = {
  layout: {
    version: 1,
    linkDistance: { same: 35, cross: 100 },
    anchors(cats) {
      return Object.fromEntries(cats.map((cat, i) => [cat, ANCHOR[cat] ?? [220 * Math.cos(i), 220 * Math.sin(i)]]));
    },
  },
  colors,
  controls,
  wingName,
  legend: [
    { mark: "culture-cell", text: "Cell size · strength" },
    { mark: "culture-new", text: "Double ring · new" },
    { mark: "culture-inflamed", text: "Inflamed · worsening" },
    { mark: "culture-gain", text: "Green ring · reinforced" },
    { mark: "culture-filament", text: "Filament · association" },
  ],
  drawMain(ctx, v) {
    field(ctx, v);
    const regions = v.categories.map((cat) => membrane(ctx, v, cat)).filter(Boolean);
    edges(ctx, v);
    for (const n of v.g.nodes) cell(ctx, v, n);
    ctx.globalAlpha = 1;
    labels(ctx, v, regions);
    names(ctx, v);
  },
  drawOverlay(ctx, v) {
    ctx.clearRect(0, 0, v.W, v.H);
    const pulse = pulseFor(v.g);
    if (pulse != null) {
      for (const n of v.g.nodes) {
        if (n.trend !== "new" || !v.shown(n.i) || (v.sel >= 0 && !v.lit.has(n.i))) continue;
        const [x, y] = v.toS(n.x, n.y);
        const progress = Math.max(0, (pulse - (n.i % 7) * .028) / .832);
        const phase = Math.min(1, progress);
        ctx.globalAlpha = .54 * Math.sin(Math.PI * phase);
        ctx.lineWidth = 1.25;
        ctx.strokeStyle = stain(v, n);
        ring(ctx, x, y, radius(n, v.k) + 4 + 10 * phase);
        ctx.stroke();
      }
    }
    ctx.globalAlpha = 1;
    for (const i of v.match ?? []) if (v.shown(i)) highlight(ctx, v, i, v.c.hit, false);
    if (v.sel >= 0) highlight(ctx, v, v.sel, v.c.text, true);
    if (v.group) {
      ctx.strokeStyle = v.c.accent;
      ctx.lineWidth = 1.9;
      ctx.beginPath();
      for (const [m, i] of v.group.entries()) {
        for (const j of v.group.slice(m + 1)) filament(ctx, v, v.g.nodes[i], v.g.nodes[j]);
      }
      ctx.stroke();
      for (const i of v.group) highlight(ctx, v, i, v.c.accent, false);
    }
    for (const i of new Set([v.hov, v.kf, v.cursor])) {
      if (i >= 0 && i !== v.sel) highlight(ctx, v, i, v.c.text, i === v.cursor);
    }
  },
};
