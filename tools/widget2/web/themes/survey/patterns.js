import { clampLabel, shortText, NAME_SPOTS, nameOrder } from "../../engine/graph/labels.js";
import { controls, SUMMIT, COMPACT } from "./flair.js";
import { terrainFor, terrainImage } from "./terrain.js";

const NAMES = { "user-preference": "Preference", approach: "Approach", "tool-use": "Tool use", domain: "Domain", architecture: "Architecture" };
const ANCHORS = { "user-preference": [-295, 25], approach: [285, 35], "tool-use": [25, -275], domain: [-255, -180], architecture: [300, 245] };
const wingName = (cat) => NAMES[cat] ?? cat;
const FONT = '-apple-system, "Helvetica Neue", sans-serif';

function colors(css) {
  const line = (name) => css(`--survey-${name}`);
  return {
    surface: css("--surface"), lamp: line("sheet"), paper: line("paper") === "1",
    accent: css("--accent"), text: css("--text"), err: css("--err"), ok: css("--ok"),
    edge: css("--edge"), grid: line("grid"), border: css("--hair-2"),
    contour: line("contour"), index: line("index"), ink: line("ink"),
    cat: Object.fromEntries(Object.keys(NAMES).map((c) => [c, css(`--c-${c}`)])),
    tint: Object.fromEntries(Object.keys(NAMES).map((c) => [c, line(c)])),
  };
}

function sheet(ctx, v) {
  const { c, W, H } = v;
  ctx.clearRect(0, 0, W, H);
  ctx.fillStyle = c.lamp;
  ctx.fillRect(0, 0, W, H);
  const step = 100 * v.k;
  const [x0, y0] = v.toS(0, 0);
  ctx.strokeStyle = c.grid;
  ctx.lineWidth = 1;
  ctx.beginPath();
  for (let x = (x0 % step + step) % step; x < W; x += step) { ctx.moveTo(x, 0); ctx.lineTo(x, H); }
  for (let y = (y0 % step + step) % step; y < H; y += step) { ctx.moveTo(0, y); ctx.lineTo(W, y); }
  ctx.stroke();
  ctx.strokeStyle = c.border;
  ctx.strokeRect(6.5, 6.5, W - 13, H - 13);
}

function tint(ctx, v, terrain) {
  const { x0, y0, step, cols, rows } = terrain;
  const [x, y] = v.toS(x0, y0);
  const scale = step * v.k;
  ctx.save();
  ctx.globalAlpha = v.sel >= 0 ? .36 : 1;
  ctx.translate(x, y);
  ctx.scale(scale, scale);
  ctx.drawImage(terrainImage(terrain, v.c), -.5, -.5, cols, rows);
  for (const { index, byCat } of terrain.paths) {
    for (const [cat, curve] of byCat) {
      ctx.strokeStyle = v.c.paper ? (index ? v.c.index : v.c.contour) : v.c.cat[cat] ?? v.c.ink;
      if (!v.c.paper) {
        ctx.globalAlpha = v.sel < 0 ? .10 : .035;
        ctx.lineWidth = 3.2 / scale;
        ctx.stroke(curve);
      }
      ctx.globalAlpha = (v.sel < 0 ? 1 : .38) * (index ? .75 : .45);
      ctx.lineWidth = (index ? 1.25 : .74) / scale;
      ctx.stroke(curve);
    }
  }
  ctx.restore();
}

function regionLabels(ctx, v, terrain) {
  const { W, H, c } = v;
  ctx.font = '700 12px "Avenir Next Condensed", sans-serif';
  ctx.textAlign = "center";
  ctx.textBaseline = "middle";
  // Reserve the two map control areas so a clamped label stays legible.
  v.placer.take(H < COMPACT ? [7, H - 50, 44, 43] : [7, H - 80, 86, 73], true);
  v.placer.take([W - 112, H - 47, 105, 40], true);
  for (const anchor of terrain.labels) {
    const [x, y] = v.toS(anchor.x, anchor.y);
    const name = wingName(anchor.cat).toUpperCase();
    const width = ctx.measureText(name).width + 10;
    const p = clampLabel(x, y, width, W, H - 10, 12);
    for (const dy of [0, -15, 15, -30, 30]) {
      const labelY = Math.min(H - 21, Math.max(22, p.y + dy));
      if (!v.placer.take([p.x - width / 2, labelY - 8, width, 16])) continue;
      ctx.globalAlpha = v.sel < 0 ? .98 : .56;
      ctx.fillStyle = c.cat[anchor.cat] ?? c.ink;
      ctx.strokeStyle = c.lamp;
      ctx.lineWidth = 3;
      if (p.edge || Math.abs(labelY - y) > 1) {
        // The leader terminates on the hill even if the type had to move.
        ctx.beginPath();
        ctx.moveTo(p.x, labelY);
        ctx.lineTo(Math.min(W - 8, Math.max(8, x)), Math.min(H - 8, Math.max(8, y)));
        ctx.strokeStyle = ctx.fillStyle;
        ctx.lineWidth = 1;
        ctx.stroke();
        ctx.strokeStyle = c.lamp;
        ctx.lineWidth = 3;
      }
      ctx.strokeText(name, p.x, labelY);
      ctx.fillText(name, p.x, labelY);
      v.regionLabels.push({ cat: anchor.cat, x: p.x, y: labelY, edge: p.edge });
      break;
    }
  }
  ctx.globalAlpha = 1;
}

function trail(ctx, v, a, b) {
  const [x1, y1] = v.toS(a.x, a.y);
  const [x2, y2] = v.toS(b.x, b.y);
  ctx.moveTo(x1, y1);
  ctx.lineTo(x2, y2);
}

function edges(ctx, v) {
  ctx.beginPath();
  ctx.setLineDash([3, 4]);
  ctx.strokeStyle = v.c.edge;
  ctx.globalAlpha = v.sel < 0 ? .68 : .24;
  ctx.lineWidth = .8;
  const ns = v.g.nodes;
  for (const e of v.g.edges) {
    if (v.catOn(ns[e.s].category) && v.catOn(ns[e.t].category)) trail(ctx, v, ns[e.s], ns[e.t]);
  }
  ctx.stroke();
  ctx.setLineDash([]);
  if (v.sel < 0) return;
  const selected = ns[v.sel];
  ctx.globalAlpha = .92;
  ctx.lineWidth = 1.6;
  ctx.strokeStyle = v.c.cat[selected.category] ?? v.c.ink;
  ctx.beginPath();
  for (const j of v.lit) {
    if (j !== v.sel) trail(ctx, v, selected, ns[j]);
  }
  ctx.stroke();
}

function radius(n, v) {
  return (1.5 + 3 * n.strength) * Math.sqrt(Math.min(2.5, Math.max(.7, v.k)));
}

function node(ctx, n, v) {
  const [x, y] = v.toS(n.x, n.y), r = radius(n, v);
  const strong = n.strength >= SUMMIT;
  ctx.beginPath();
  if (strong) {
    ctx.moveTo(x, y - r * 1.15);
    ctx.lineTo(x + r, y + r * .65);
    ctx.lineTo(x - r, y + r * .65);
    ctx.closePath();
  } else ctx.arc(x, y, r, 0, Math.PI * 2);
  ctx.fillStyle = v.c.paper ? v.c.ink : v.c.cat[n.category] ?? v.c.ink;
  ctx.strokeStyle = v.c.lamp;
  ctx.lineWidth = 1;
  ctx.fill();
  ctx.stroke();
  if (n.trend === "worsening" || n.trend === "reinforced") {
    ctx.beginPath();
    ctx.moveTo(x - r, y + r + 3);
    ctx.lineTo(x + r, y + r + 3);
    ctx.strokeStyle = n.trend === "worsening" ? v.c.err : v.c.ok;
    ctx.stroke();
  }
}

function ring(ctx, v, i, color, dash = []) {
  const n = v.g.nodes[i];
  if (!n) return;
  const [x, y] = v.toS(n.x, n.y);
  ctx.setLineDash(dash);
  ctx.beginPath();
  ctx.arc(x, y, radius(n, v) + 5, 0, Math.PI * 2);
  ctx.strokeStyle = color;
  ctx.lineWidth = 1.5;
  ctx.stroke();
  ctx.setLineDash([]);
}

function nameNode(ctx, v, i, selected) {
  const n = v.g.nodes[i];
  const [x, y] = v.toS(n.x, n.y);
  const label = shortText(n.text, selected ? 36 : 22);
  ctx.font = `${selected ? 650 : 500} 11px ${FONT}`;
  const width = ctx.measureText(label).width + 8;
  for (const [sx, sy] of NAME_SPOTS) {
    const p = clampLabel(x + sx * (width / 2 + 9), y + sy * 11, width, v.W, v.H - 43);
    if (!selected && p.edge) continue;
    // The selected name is always drawn, at the first spot.
    if (!v.placer.take([p.x - width / 2, p.y - 9, width, 18], selected && sx === 1 && sy === -1)) continue;
    ctx.textAlign = "center";
    ctx.textBaseline = "middle";
    ctx.strokeStyle = v.c.lamp;
    ctx.lineWidth = 3.5;
    ctx.strokeText(label, p.x, p.y);
    ctx.fillStyle = v.c.text;
    ctx.fillText(label, p.x, p.y);
    return;
  }
}

export const patterns = {
  layout: {
    version: 1,
    linkDistance: { same: 37, cross: 100 },
    anchors(cats) {
      return Object.fromEntries(cats.map((cat, i) => [cat, ANCHORS[cat] ?? [220 * Math.cos(i), 220 * Math.sin(i)]]));
    },
  },
  /** The hills reach about this far past their outermost marks. */
  spread: 50,
  colors,
  controls,
  wingName,
  legend: [
    { mark: "survey-contour", text: "Density contour" },
    { mark: "survey-summit", text: "Summit · strength × 1,000" },
    { mark: "survey-trail", text: "Association trail" },
    { mark: "survey-worn", text: "Worsening" },
    { mark: "survey-gain", text: "Reinforced" },
  ],
  drawMain(ctx, v) {
    sheet(ctx, v);
    const terrain = terrainFor(v);
    if (terrain) tint(ctx, v, terrain);
    edges(ctx, v);
    for (const n of v.g.nodes) {
      const lit = v.sel < 0 ? v.shown(n.i) : v.lit.has(n.i);
      ctx.globalAlpha = lit ? .96 : .20;
      node(ctx, n, v);
    }
    ctx.globalAlpha = 1;
    if (terrain) regionLabels(ctx, v, terrain);
    if (v.sel < 0) {
      ctx.font = `500 10px ${FONT}`;
      ctx.textAlign = "left";
      ctx.textBaseline = "middle";
      ctx.fillStyle = v.c.ink;
      ctx.strokeStyle = v.c.lamp;
      ctx.lineWidth = 3;
      for (const n of v.g.nodes) {
        if (!v.shown(n.i) || n.strength < SUMMIT) continue;
        const [x, y] = v.toS(n.x, n.y);
        if (x < 8 || x > v.W - 36 || y < 14 || y > v.H - 36) continue;
        if (!v.placer.take([x + 6, y - 6, 24, 12])) continue;
        const spot = String(Math.round(n.strength * 1000));
        ctx.strokeText(spot, x + 7, y);
        ctx.fillText(spot, x + 7, y);
      }
    }
  },
  drawOverlay(ctx, v) {
    ctx.clearRect(0, 0, v.W, v.H);
    if (v.match) for (const i of v.match) if (v.shown(i)) ring(ctx, v, i, v.c.accent);
    if (v.sel >= 0) {
      ring(ctx, v, v.sel, v.c.accent, [3, 2]);
      nameNode(ctx, v, v.sel, true);
      for (const i of nameOrder(v)) if (v.shown(i)) nameNode(ctx, v, i, false);
    }
    if (v.group) {
      ctx.beginPath();
      ctx.strokeStyle = v.c.accent;
      ctx.lineWidth = 1.6;
      for (const [index, i] of v.group.entries()) {
        for (const j of v.group.slice(index + 1)) trail(ctx, v, v.g.nodes[i], v.g.nodes[j]);
      }
      ctx.stroke();
      for (const i of v.group) ring(ctx, v, i, v.c.accent);
    }
    for (const i of new Set([v.cursor, v.hov, v.kf])) {
      if (i >= 0 && i !== v.sel && v.shown(i)) ring(ctx, v, i, v.c.text);
    }
  },
};
