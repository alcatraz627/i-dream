// The reading room floor plan. Each category is a wing, a soft territory
// with its name in spaced capitals; each pattern is a book spine, its width
// the strength and its height the confidence; associations are faint ink
// lines, and the open card's links are slack red threads. A worsening
// pattern has a torn top; a reinforced one is gilt. Search hits sit in a
// pool of lamplight. The engine says what is lit, dimmed and hovered; this
// file only draws.

import { clampLabel, shortText } from "../../engine/graph/labels.js";

const WING = { "user-preference": "Preference", approach: "Approach", "tool-use": "Tool use", domain: "Domain", architecture: "Architecture" };
const ANCHOR = { "user-preference": [-260, 40], approach: [250, 10], "tool-use": [10, -250], domain: [-40, 290], architecture: [300, 290] };

export const wingName = (c) => WING[c] ?? c;

/** The tokens the map paints with, read once per palette. */
function colors(css) {
  const c = {
    edge: css("--edge"), thread: css("--thread"), text: css("--text"), text2: css("--text-2"), text3: css("--text-3"),
    accent: css("--accent"), hit: css("--hit"), surface: css("--surface"), lamp: css("--lamp"), lamp2: css("--lamp-2"),
    hullA: +css("--hull-a") || 0.15, warn: css("--warn"), err: css("--err"), gilt: css("--stamp-2") || css("--accent"),
  };
  for (const k of Object.keys(WING)) c[k] = css(`--c-${k}`);
  return c;
}

function spine(n, z) {
  return [(3 + Math.sqrt(Math.max(0, n.strength)) * 8) * z, (11 + (n.confidence ?? 0.8) * 9) * z];
}

function thread(ctx, v, i, j, w, a) {
  const [x1, y1] = v.toS(v.g.nodes[i].x, v.g.nodes[i].y), [x2, y2] = v.toS(v.g.nodes[j].x, v.g.nodes[j].y);
  const mx = (x1 + x2) / 2, my = (y1 + y2) / 2 + Math.hypot(x2 - x1, y2 - y1) * 0.12;
  ctx.globalAlpha = a; ctx.lineWidth = w; ctx.strokeStyle = v.c.thread;
  ctx.beginPath(); ctx.moveTo(x1, y1); ctx.quadraticCurveTo(mx, my, x2, y2); ctx.stroke();
}

function label(ctx, v, i, strong) {
  const n = v.g.nodes[i];
  const [x, y] = v.toS(n.x, n.y);
  ctx.font = strong ? '600 12.5px -apple-system, "Helvetica Neue", sans-serif' : '12px -apple-system, "Helvetica Neue", sans-serif';
  // Shorter, still between words, until the label fits the map.
  let t = shortText(n.text, strong ? 52 : 30);
  for (let max = t.length; ctx.measureText(t).width + 10 > v.W - 16 && max > 8; max -= 6) t = shortText(n.text, max);
  const tw = ctx.measureText(t).width + 10;
  let lx = x + 12;
  if (lx + tw > v.W - 8) lx = x - 12 - tw;
  if (lx < 8) lx = Math.max(8, Math.min(v.W - 8 - tw, x + 12));
  const r = [lx, y - 9, tw, 18];
  if (!v.placer.take(r, strong)) return;
  ctx.globalAlpha = 0.94; ctx.fillStyle = v.c.surface;
  ctx.beginPath(); ctx.roundRect(r[0], r[1], r[2], r[3], 3); ctx.fill();
  if (strong) { ctx.globalAlpha = 1; ctx.strokeStyle = v.c.thread; ctx.lineWidth = 1; ctx.stroke(); }
  ctx.globalAlpha = 1; ctx.fillStyle = strong ? v.c.text : v.c.text2; ctx.textAlign = "left";
  ctx.fillText(t, r[0] + 5, y + 4);
}

export const patterns = {
  layout: {
    version: 1,
    linkDistance: { same: 36, cross: 80 },
    anchors(cats) {
      const out = {};
      cats.forEach((c, i) => { out[c] = ANCHOR[c] ?? [Math.cos(i * 1.3) * 300, Math.sin(i * 1.3) * 300]; });
      return out;
    },
  },
  colors,
  legend: [
    { mark: "spines", text: "spine: wide is strong, tall is sure" },
    { mark: "thread", text: "association" },
    { mark: "torn", text: "torn: worsening" },
    { mark: "gilt", text: "gilt: reinforced" },
  ],
  wingName,

  /** Floor, wings, ink lines, the open card's threads, the spines and the open card's label. */
  drawMain(ctx, v) {
    const { W, H, c, g } = v;
    ctx.clearRect(0, 0, W, H);
    const pool = ctx.createRadialGradient(W * 0.5, H * 0.45, 20, W * 0.5, H * 0.45, Math.max(W, H) * 0.7);
    pool.addColorStop(0, c.lamp); pool.addColorStop(1, c.lamp2);
    ctx.fillStyle = pool; ctx.fillRect(0, 0, W, H);
    const focus = v.sel >= 0;

    // Wings: each hull drawn opaque on one scratch canvas, then laid down translucent.
    const s = v.scratch, o = s.getContext("2d");
    const labels = [];
    for (const cat of v.categories) {
      const h = v.hull(cat);
      if (!h.pts.length) continue;
      const pad = Math.max(16, 26 * v.k);
      o.setTransform(v.dpr, 0, 0, v.dpr, 0, 0); o.clearRect(0, 0, W, H);
      o.fillStyle = o.strokeStyle = c[cat] ?? c.text3; o.lineJoin = "round"; o.lineCap = "round"; o.lineWidth = pad * 2;
      o.beginPath(); h.pts.forEach((p, i) => (i ? o.lineTo(p[0], p[1]) : o.moveTo(p[0], p[1])));
      if (h.pts.length > 2) o.closePath();
      o.fill(); o.stroke();
      ctx.globalAlpha = c.hullA * (focus ? 0.55 : 1) * (v.catOn(cat) ? 1 : 0.4);
      ctx.drawImage(s, 0, 0, W, H);
      labels.push([cat, h.label[0], h.label[1] - pad - 6]);
    }
    ctx.globalAlpha = 1;
    ctx.font = `500 ${Math.round(14 + Math.min(2, v.k))}px "EB Garamond", Georgia, serif`;
    ctx.textAlign = "center";
    const taken = [];
    for (const [cat, x, y] of labels) {
      const text = wingName(cat).toUpperCase().split("").join(" ");
      const w = ctx.measureText(text).width;
      // The zoom buttons sit along the bottom; a wing name stays above them.
      const p = clampLabel(x, y, w + 12, W, H - 40);
      // Two wings pushed against the same edge stack instead of overprinting.
      for (let tries = 0; tries < 8 && taken.some((r) => Math.abs(r[0] - p.x) < (r[2] + w) / 2 + 6 && Math.abs(r[1] - p.y) < 18); tries++) {
        p.y += p.y > H / 2 ? -20 : 20;
      }
      taken.push([p.x, p.y, w]);
      ctx.globalAlpha = (focus ? 0.5 : 1) * (v.catOn(cat) ? 1 : 0.5);
      ctx.fillStyle = c[cat] ?? c.text3;
      // A wing pushed in from off the view points to where it lies.
      const mark = { left: "‹ ", right: " ›", top: "˄ ", bottom: "˅ " }[p.edge] ?? "";
      ctx.fillText(p.edge === "right" || p.edge === "bottom" ? text + mark : mark + text, p.x, p.y);
      v.regionLabels.push({ cat, edge: p.edge, x: p.x, y: p.y });
    }
    ctx.globalAlpha = 1;

    // Ink lines at rest.
    ctx.lineWidth = Math.max(0.5, 0.8 * Math.sqrt(v.k));
    ctx.strokeStyle = c.edge;
    ctx.globalAlpha = focus ? 0.25 : 1;
    ctx.beginPath();
    for (const e of g.edges) {
      if (!v.shown(e.s) && !v.shown(e.t)) continue;
      const [x1, y1] = v.toS(g.nodes[e.s].x, g.nodes[e.s].y), [x2, y2] = v.toS(g.nodes[e.t].x, g.nodes[e.t].y);
      ctx.moveTo(x1, y1); ctx.lineTo(x2, y2);
    }
    ctx.stroke();
    ctx.globalAlpha = 1;

    if (focus) for (const [j, e] of g.nbr[v.sel]) thread(ctx, v, v.sel, j, 1.2 + Math.min(3, e.assoc.size) * 0.6, 0.85);
    ctx.globalAlpha = 1;

    const z = Math.max(1, Math.min(1.9, Math.sqrt(v.k)));
    for (const n of g.nodes) {
      const [x, y] = v.toS(n.x, n.y);
      if (x < -20 || y < -30 || x > W + 20 || y > H + 30) continue;
      const [w, h] = spine(n, z);
      let a = v.shown(n.i) ? 1 : 0.2;
      if (focus) a = v.lit.has(n.i) ? 1 : Math.min(a, 0.22);
      if (v.match && !v.match.has(n.i)) a = Math.min(a, 0.25);
      if (v.match?.has(n.i)) {
        const hg = ctx.createRadialGradient(x, y, 2, x, y, 18 * z);
        hg.addColorStop(0, c.hit); hg.addColorStop(1, "rgba(0,0,0,0)");
        ctx.globalAlpha = 0.55; ctx.fillStyle = hg; ctx.beginPath(); ctx.arc(x, y, 18 * z, 0, 7); ctx.fill();
      }
      ctx.globalAlpha = a;
      ctx.fillStyle = c[n.category] ?? c.text3;
      const top = y - h / 2;
      if (n.trend === "worsening") {
        // A torn top: the spine's head is a jagged edge in the warning ink.
        ctx.beginPath(); ctx.moveTo(x - w / 2, y + h / 2); ctx.lineTo(x - w / 2, top + 3 * z);
        ctx.lineTo(x - w / 6, top); ctx.lineTo(x + w / 6, top + 3 * z); ctx.lineTo(x + w / 2, top + 0.5 * z);
        ctx.lineTo(x + w / 2, y + h / 2); ctx.closePath(); ctx.fill();
        ctx.fillStyle = c.err; ctx.fillRect(x - w / 2, top + 3 * z, w, 1.6 * z);
      } else {
        ctx.fillRect(x - w / 2, top, w, h);
        if (n.trend === "reinforced") { ctx.fillStyle = c.gilt; ctx.fillRect(x - w / 2, top, w, 3 * z); }
        else { ctx.fillStyle = "rgba(255,255,255,.35)"; ctx.fillRect(x - w / 2, top + 2 * z, w, 1.2 * z); }
      }
      if (n.i === v.sel) {
        ctx.globalAlpha = 1; ctx.lineWidth = 1.5; ctx.strokeStyle = c.text;
        ctx.strokeRect(x - w / 2 - 3, top - 3, w + 6, h + 6);
      }
    }
    ctx.globalAlpha = 1;
    if (focus) {
      label(ctx, v, v.sel, true);
      if (v.k > 1.3) for (const i of v.lit) if (i !== v.sel) label(ctx, v, i, false);
    } else if (v.k > 2.1) {
      for (const n of g.nodes) if (v.shown(n.i)) label(ctx, v, n.i, false);
    }
  },

  /** What follows the pointer and the keyboard: hover, list cursor, a hovered neighbour or cross-reference. */
  drawOverlay(ctx, v) {
    const { W, H, g, c } = v;
    ctx.clearRect(0, 0, W, H);
    const z = Math.max(1, Math.min(1.9, Math.sqrt(v.k)));
    const ring = (i, col, dash) => {
      const n = g.nodes[i]; const [x, y] = v.toS(n.x, n.y); const [w, h] = spine(n, z);
      ctx.globalAlpha = 1; ctx.lineWidth = 1.5; ctx.strokeStyle = col; ctx.setLineDash(dash ? [3, 2] : []);
      ctx.strokeRect(x - w / 2 - 3, y - h / 2 - 3, w + 6, h + 6); ctx.setLineDash([]);
    };
    if (v.group) {
      const t = v.group;
      for (let a = 0; a < t.length; a++) for (let b = a + 1; b < t.length; b++) thread(ctx, v, t[a], t[b], 2.4, 1);
      for (const i of t) ring(i, c.thread, false);
    }
    if (v.hov >= 0 && v.hov !== v.sel) {
      for (const [j] of g.nbr[v.hov]) thread(ctx, v, v.hov, j, 1, 0.45);
      ring(v.hov, c.accent, false);
      label(ctx, v, v.hov, false);
    }
    if (v.kf >= 0) { ring(v.kf, c.accent, false); label(ctx, v, v.kf, false); }
    if (v.cursor >= 0 && v.cursor !== v.sel) ring(v.cursor, c.text2, true);
    ctx.globalAlpha = 1;
  },
};
