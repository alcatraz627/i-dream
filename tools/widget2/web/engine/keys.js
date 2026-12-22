// The keyboard, in one table per pane. The same table writes the Keys rows
// in each pane's help, so a key the help names is a key that works. Precedence
// (SPEC.md §2.5.1): ⌘ keys belong to the native menus; a text field keeps
// its keys; a focused control group owns its arrows and Return; the pane
// owns the rest, and j k always move the pane cursor.

const EVERYWHERE = [["⌘F", "search everything"], ["⌘1-5", "change pane"], ["⌘[", "back"]];
const ROWS = [["j k", "move"], ["return", "open"], ["esc", "back out"], ["/", "search this pane"], ["f", "first filter"]];
const KEYS = {
  flow: [["j k", "step through cycles"], ["return", "open the cycle"], ["tab", "stages, then findings"], ["esc", "clear"]],
  patterns: [["j k", "move in the list"], ["arrows", "follow links"], ["return", "open"], ["⌥ arrows", "pan"], ["⌘= ⌘- ⌘0", "zoom"],
    ["/", "search this pane"], ["f", "first category"], ["esc", "clear"]],
  ledger: ROWS, reader: ROWS, landing: ROWS,
  changes: [],
  settings: [["tab", "next control"], ["return", "save a number"], ["esc", "leave a field"]],
};

/** The keys that work on a pane, as [key, what it does]; the lists share one set. */
export const keysFor = (paneId) => [...(KEYS[paneId] ?? ROWS), ...EVERYWHERE];

let paneKeys = null;
let overlay = null;
const groups = new Map();

/** The pane's own keys: { j: fn, k: fn, Enter: fn, Escape: fn, "/": fn, f: fn }. */
export function setPaneKeys(map) { paneKeys = map; }

/** A focused control group's handler: (event) => true when it took the key. */
export function setGroup(el, fn) { groups.set(el, fn); return () => groups.delete(el); }

/**
 * The search overlay, while it is open: (event) => "took" (handled, default
 * prevented), "pass" (let the key through to the field) or false. It ranks
 * above a focused field, so ↑ ↓ return esc work with the cursor in the search
 * box, and no pane key runs underneath it.
 */
export function setOverlay(fn) { overlay = fn; }

export function handle(e) {
  if (e.metaKey || e.ctrlKey) return false;
  if (overlay) {
    const r = overlay(e);
    if (r === "took") e.preventDefault();
    return true;
  }
  const t = e.target;
  const editing = t && (t.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(t.tagName || ""));
  if (editing) {
    if (e.key === "Escape") { t.blur(); e.preventDefault(); return true; }
    return false;
  }
  const group = t?.closest?.("[data-group]");
  if (group && e.key !== "j" && e.key !== "k") {
    const g = groups.get(group);
    if (g && g(e)) { e.preventDefault(); return true; }
  }
  // Return on a button or link the owner tabbed to is that control's own click: the pane's cursor may be on another row.
  if (e.key === "Enter" && t?.closest?.("button, a[href]")) return false;
  const fn = paneKeys?.[e.key];
  if (fn && fn(e) !== false) { e.preventDefault(); return true; }
  return false;
}

document.addEventListener("keydown", handle);

/** Roving focus inside a group: one control takes Tab, arrows move between the rest. */
export function rove(items, i) {
  items.forEach((el, j) => el.setAttribute("tabindex", j === i ? "0" : "-1"));
  items[i]?.focus();
}
