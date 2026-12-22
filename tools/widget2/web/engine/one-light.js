// One lit row at a time. The arrow keys and the pointer both light rows, and two lit rows read
// as a selection somewhere the pointer is not. So the row the pointer moves over becomes the
// arrow keys' row, and while the keys are in use the row under a resting pointer is not lit.

const root = document.documentElement;

document.addEventListener("keydown", (e) => { if (["ArrowUp", "ArrowDown", "j", "k"].includes(e.key)) root.classList.add("keyed"); }, true);
document.addEventListener("pointermove", (e) => { if (e.movementX || e.movementY) root.classList.remove("keyed"); }, { capture: true, passive: true });

/**
 * Calls `take` with the row index the pointer moves over. `rows` finds the element that carries
 * the index (data-i) and `lit` the class that marks it, on that element or the one `mark` names.
 * A row that scrolls under a resting pointer does not count as pointed at.
 */
export function followPointer(box, rows, lit, take, mark = rows) {
  box.addEventListener("mousemove", (e) => {
    if (!e.movementX && !e.movementY) return;
    const m = e.target.closest?.(mark), row = m?.matches(rows) ? m : m?.querySelector(rows);
    if (!row || m.classList.contains(lit)) return;
    for (const was of box.querySelectorAll(`${mark}.${lit}`)) was.classList.remove(lit);
    m.classList.add(lit);
    take(+row.dataset.i);
  }, { passive: true });
}
