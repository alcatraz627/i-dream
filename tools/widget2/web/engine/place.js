// Where the reader is on a scrolled page, kept by row and not by number: a new size, a new
// look or fresh data moves every row, and the one being read should stay under the eye.

const box = (pane) => pane?.el?.querySelector(".pane-scroll") ?? null;

/** The row being read: the open one when any of it is on screen, else the selected one, else the first whole one. Null at the top of the page. */
export function spot(pane) {
  const b = box(pane);
  if (!b || !b.scrollTop) return null;
  const seen = b.getBoundingClientRect();
  if (!seen.height) return null;
  const inView = (e) => { const r = e.getBoundingClientRect(); return r.height > 0 && r.bottom > seen.top && r.top < seen.bottom; };
  const find = (css, ok = inView) => [...b.querySelectorAll(css)].find(ok);
  const el = find("[data-id].open, [data-id]:has(> [aria-expanded=true])") ?? find(".cursor")
    ?? find("[data-id]", (e) => inView(e) && e.getBoundingClientRect().top >= seen.top);
  if (!el) return null;
  return { id: el.closest("[data-id]")?.dataset.id ?? null, cursor: el.classList.contains("cursor"), at: (el.getBoundingClientRect().top - seen.top) / seen.height };
}

/** Scrolls that row back to where it was. True when the row is still on the page. */
export function putBack(pane, s) {
  const b = box(pane);
  if (!b || !s) return false;
  const row = s.id ? b.querySelector(`[data-id="${CSS.escape(s.id)}"]`) : null;
  const el = s.cursor ? (row?.matches(".cursor") ? row : row?.querySelector(".cursor")) ?? row ?? b.querySelector(".cursor") : row;
  if (!el) return false;
  const now = b.getBoundingClientRect(), k = b.offsetWidth ? now.width / b.offsetWidth : 0;
  if (!k) return false;
  const by = (el.getBoundingClientRect().top - now.top - s.at * now.height) / k;
  // A pixel is rounding, and a scroll still gliding is not stopped for it.
  if (Math.abs(by) > 1) b.scrollTop += by;
  return true;
}
