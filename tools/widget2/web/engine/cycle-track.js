// The cycle track's behaviour, whatever a look draws: hover names a cycle
// on the status line, a click picks it, a drag across the week picks a range.
// The look supplies the marks' geometry (rects) and how a point maps to a
// time (timeAt); the engine owns hit-testing and what each gesture does.

import { countDraw } from "./scheduler.js";

export function mount(el, theme, api) {
  const part = theme.cycleTrack.mount(el, api);
  const view = { flow: null, picked: null, cursor: -1, hover: null, range: null, drag: null };
  let down = null;

  const local = (e) => { const r = el.getBoundingClientRect(); return { x: e.clientX - r.left, y: e.clientY - r.top }; };
  function hit(p) {
    let best = null, bd = Infinity;
    for (const r of part.rects()) {
      const dx = Math.max(r.x - p.x, 0, p.x - (r.x + r.w)), dy = Math.max(r.y - p.y, 0, p.y - (r.y + r.h));
      const d = Math.hypot(dx, dy);
      if (d < bd && d <= 6) { bd = d; best = r.id; }
    }
    return best;
  }
  function draw() { part.update(view); countDraw("flow", "track"); }

  const onMove = (e) => {
    const p = local(e);
    if (down) {
      if (!down.dragging && Math.hypot(p.x - down.x, p.y - down.y) >= 6) down.dragging = true;
      if (down.dragging) {
        const a = part.timeAt(down.x, down.y), b = part.timeAt(p.x, p.y);
        if (a != null && b != null) { view.drag = { from: Math.min(a, b), to: Math.max(a, b) }; draw(); }
        return;
      }
    }
    const id = hit(p);
    if (id !== view.hover) {
      view.hover = id;
      api.hover(id ? view.flow.cycles.find((c) => c.id === id)?.hover ?? "" : "");
      draw();
    }
  };
  const onDown = (e) => { if (e.button !== 0) return; const p = local(e); down = { ...p, dragging: false }; el.setPointerCapture?.(e.pointerId); };
  const onUp = (e) => {
    if (!down) return;
    const p = local(e), was = down;
    down = null;
    el.releasePointerCapture?.(e.pointerId);
    if (was.dragging && view.drag) { const r = view.drag; view.drag = null; api.onRange(r.from, r.to); return; }
    const id = hit(p);
    if (id) api.onPick(id);
  };
  const onLeave = () => { if (view.hover) { view.hover = null; api.hover(""); draw(); } };

  el.addEventListener("pointermove", onMove);
  el.addEventListener("pointerdown", onDown);
  el.addEventListener("pointerup", onUp);
  el.addEventListener("pointerleave", onLeave);

  return {
    update(patch) { Object.assign(view, patch); draw(); },
    rects: () => part.rects(),
    timeAt: (x, y) => part.timeAt(x, y),
    destroy() {
      el.removeEventListener("pointermove", onMove);
      el.removeEventListener("pointerdown", onDown);
      el.removeEventListener("pointerup", onUp);
      el.removeEventListener("pointerleave", onLeave);
      part.destroy();
    },
  };
}
