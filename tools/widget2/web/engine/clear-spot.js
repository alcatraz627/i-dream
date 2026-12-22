// Where a mark's card opens: the nearest place to the mark, inside the page, where the card
// covers none of the marks and labels being compared. Each look draws its stages in its own
// shape (a row, a ridge, two dials), so the place is found on the page and not set by the look.

const STEP = 14, GAP = 8;

/**
 * Puts `card` in the clear spot nearest `mark`. `marks` are what it must not cover, `within`
 * the element it stays inside. The card is positioned (absolute) and laid out, seen or not.
 */
export function placeClear(card, mark, marks, within) {
  Object.assign(card.style, { left: "0", top: "0", right: "auto", bottom: "auto", transform: "none" });
  const at = card.getBoundingClientRect(), room = within.getBoundingClientRect();
  const k = card.offsetWidth ? at.width / card.offsetWidth : 0;
  if (!k) return;
  const parts = marks.flatMap((m) => [...m.querySelectorAll("*")].filter((e) => !card.contains(e) && !e.closest(".pop") && !e.contains(card)));
  const taken = parts.map((e) => ({ r: e.getBoundingClientRect(), own: mark.contains(e) })).filter(({ r }) => r.width > 0 && r.height > 0);
  const own = taken.filter((t) => t.own).map((t) => t.r), m = mark.getBoundingClientRect();
  const box = own.length ? { l: Math.min(...own.map((r) => r.left)), r: Math.max(...own.map((r) => r.right)), t: Math.min(...own.map((r) => r.top)), b: Math.max(...own.map((r) => r.bottom)) }
    : { l: m.left, r: m.right, t: m.top, b: m.bottom };
  const cx = (box.l + box.r) / 2, cy = (box.t + box.b) / 2;
  let best = null;
  const lo = { x: room.left + GAP, y: room.top + GAP }, hi = { x: room.right - at.width - GAP, y: room.bottom - at.height - GAP };
  const tryAt = (x, y) => {
    if (x < lo.x || y < lo.y || x > hi.x || y > hi.y) return;
    let over = 0;
    for (const { r, own: mine } of taken) {
      const w = Math.min(r.right + GAP, x + at.width) - Math.max(r.left - GAP, x), h = Math.min(r.bottom + GAP, y + at.height) - Math.max(r.top - GAP, y);
      if (w > 0 && h > 0) over += w * h * (mine ? 1 : 3);
    }
    // How far the card's nearest edge is from the mark, then how far off centre it sits.
    const dx = Math.max(x - cx, 0, cx - x - at.width), dy = Math.max(y - cy, 0, cy - y - at.height);
    const cost = over * 10 + Math.hypot(dx, dy) + Math.hypot(x + at.width / 2 - cx, y + at.height / 2 - cy) / 10;
    if (!best || cost < best.cost) best = { x, y, cost };
  };
  // Centred under and over the mark first, so a row of marks opens its cards in line with them.
  for (const y of [box.b + GAP, box.t - GAP - at.height]) tryAt(Math.max(lo.x, Math.min(hi.x, cx - at.width / 2)), y);
  for (let y = lo.y; y <= hi.y; y += STEP) for (let x = lo.x; x <= hi.x; x += STEP) tryAt(x, y);
  if (!best) best = { x: Math.max(lo.x, Math.min(hi.x, cx - at.width / 2)), y: box.b + GAP };
  card.style.left = `${(best.x - at.left) / k}px`;
  card.style.top = `${(best.y - at.top) / k}px`;
}
