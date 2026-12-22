// The view onto the map: a centre and a zoom, with fit, focus-fit and zoom
// about a point. Moves tween through the engine's frame scheduler, so a
// hidden pane or reduced motion jumps straight to the end.

/** `spread` is how far a look draws around a mark, in map units, so a fit keeps that ground in view. */
export function createCamera(onChange, animate, spread = 0) {
  const cam = { x: 0, y: 0, k: 1, W: 0, H: 0 };
  let tween = null;

  const toS = (x, y) => [(x - cam.x) * cam.k + cam.W / 2, (y - cam.y) * cam.k + cam.H / 2];
  const toW = (sx, sy) => [(sx - cam.W / 2) / cam.k + cam.x, (sy - cam.H / 2) / cam.k + cam.y];

  function set(x, y, k, anim) {
    tween?.cancel();
    tween = null;
    if (!anim) { cam.x = x; cam.y = y; cam.k = k; onChange(); return; }
    const s = { x: cam.x, y: cam.y, k: cam.k };
    tween = animate((p) => {
      const e = 1 - Math.pow(1 - p, 3);
      cam.x = s.x + (x - s.x) * e; cam.y = s.y + (y - s.y) * e; cam.k = s.k + (k - s.k) * e;
      onChange();
    }, 320);
  }

  function bounds(pts) {
    let x0 = Infinity, y0 = Infinity, x1 = -Infinity, y1 = -Infinity;
    for (const [x, y] of pts) { x0 = Math.min(x0, x); y0 = Math.min(y0, y); x1 = Math.max(x1, x); y1 = Math.max(y1, y); }
    return { x0, y0, x1, y1 };
  }

  /** Where `fit` puts the camera for these points, as { x, y, k }; null when there is nothing to fit. */
  function fitTarget(pts) {
    if (!pts.length || !cam.W) return null;
    const b = bounds(pts);
    const k = Math.max(0.2, Math.min(3, (cam.W - 60) / (b.x1 - b.x0 + 40 + 2 * spread), (cam.H - 70) / (b.y1 - b.y0 + 60 + 2 * spread)));
    return { x: (b.x0 + b.x1) / 2, y: (b.y0 + b.y1) / 2 - 8, k };
  }
  /** The zoom `fit` uses, so a look can offer steps of it (0 when there is nothing to fit). */
  const fitZoom = (pts) => fitTarget(pts)?.k ?? 0;

  return {
    cam, toS, toW, set, fitTarget,
    resize(W, H) { cam.W = W; cam.H = H; },
    fitZoom,
    /** Every given point in view, with room for labels. */
    fit(pts, anim) {
      const t = fitTarget(pts);
      if (t) set(t.x, t.y, t.k, anim);
    },
    /** A node, its neighbours and its whole category in view, zoom capped so a small cluster stays recognisable (E8). */
    focusFit(pts, anim) {
      if (!pts.length || !cam.W) return;
      const b = bounds(pts);
      const k = Math.max(0.2, Math.min(2.2, (cam.W - 120) / (b.x1 - b.x0 + 60), (cam.H - 120) / (b.y1 - b.y0 + 60)));
      set((b.x0 + b.x1) / 2, (b.y0 + b.y1) / 2, k, anim);
    },
    zoomAt(f, sx = cam.W / 2, sy = cam.H / 2) {
      const [wx, wy] = toW(sx, sy);
      const k = Math.max(0.2, Math.min(6, cam.k * f));
      set(wx - (sx - cam.W / 2) / k, wy - (sy - cam.H / 2) / k, k, false);
    },
    pan(dx, dy) { set(cam.x + dx / cam.k, cam.y + dy / cam.k, cam.k, false); },
    stop() { tween?.cancel(); tween = null; },
  };
}
