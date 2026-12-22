// The pointer on the map: hover picks the nearest mark within reach, a click
// opens it (a click on empty floor clears), a drag pans, the wheel pans and a
// pinch or ⌘-wheel zooms. Every mark is pickable, dimmed ones included, as
// today's map allows. Hover reports only when the hovered mark changes.

export function bindPointer(el, cam, g, on) {
  let drag = null;
  let hov = -1;

  /** The nearest node within reach of a screen point, or -1. */
  function pick(sx, sy) {
    const [wx, wy] = cam.toW(sx, sy);
    let best = -1, bd = (14 / cam.cam.k) ** 2;
    for (const n of g.nodes) {
      const d = (n.x - wx) ** 2 + (n.y - wy) ** 2;
      if (d < bd) { bd = d; best = n.i; }
    }
    return best;
  }
  // The page is zoomed by the text size: the pointer reports screen pixels, the map is laid out in its own.
  const zoom = () => { const r = el.getBoundingClientRect(); return el.offsetWidth ? r.width / el.offsetWidth || 1 : 1; };
  const local = (e) => { const r = el.getBoundingClientRect(), z = zoom(); return [(e.clientX - r.left) / z, (e.clientY - r.top) / z]; };
  const setHov = (i) => { if (i !== hov) { hov = i; on.hover(i); } };

  const handlers = {
    wheel: (e) => {
      e.preventDefault();
      const [sx, sy] = local(e);
      if (e.ctrlKey || e.metaKey) cam.zoomAt(Math.max(0.8, Math.min(1.25, Math.exp(-e.deltaY * 0.012))), sx, sy);
      else { const z = zoom(); cam.pan(e.deltaX / z, e.deltaY / z); }
    },
    pointerdown: (e) => {
      drag = { x: e.clientX, y: e.clientY, cx: cam.cam.x, cy: cam.cam.y, moved: false };
      el.setPointerCapture?.(e.pointerId);
    },
    pointermove: (e) => {
      if (drag && e.buttons) {
        const dx = e.clientX - drag.x, dy = e.clientY - drag.y;
        if (Math.abs(dx) + Math.abs(dy) > 3) { drag.moved = true; el.classList.add("drag"); }
        if (drag.moved) { const per = cam.cam.k * zoom(); cam.set(drag.cx - dx / per, drag.cy - dy / per, cam.cam.k, false); return; }
      }
      setHov(pick(...local(e)));
    },
    pointerup: (e) => {
      el.classList.remove("drag");
      if (drag && !drag.moved) on.click(pick(...local(e)));
      drag = null;
    },
    pointerleave: () => { if (!drag) setHov(-1); },
  };
  for (const [k, fn] of Object.entries(handlers)) el.addEventListener(k, fn, k === "wheel" ? { passive: false } : undefined);
  return {
    pick,
    hovered: () => hov,
    setGraph(next) { g = next; hov = -1; },
    destroy() { for (const [k, fn] of Object.entries(handlers)) el.removeEventListener(k, fn); },
  };
}
