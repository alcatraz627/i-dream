// The keyboard, in one table per pane. The same table writes the status
// line's hint, so a key the line names is a key that works. Precedence
// (SPEC.md §2.5.1): ⌘ keys belong to the native menus; a text field keeps
// its keys; a focused control group owns its arrows and Return; the pane
// owns the rest, and j k always move the pane cursor.

export const HINTS = {
  flow: "j k cycles · return loads · tab stages and chain · esc clears · ⌘F search · ⌘1-5 panes",
  patterns: "/ search · j k list · arrows walk links · return opens · ⌥ arrows pan · ⌘= ⌘- ⌘0 zoom · f first category · esc clears",
  work: "j k move · return opens · esc backs out · / search · f first filter · ⌘F · ⌘1-5",
  list: "j k move · return opens · esc backs out · / search · f first chip · ⌘[ back · ⌘F",
  changes: "click opens where it happened · ⌘F",
  settings: "tab moves between controls · return saves a number · esc leaves a field · ⌘F · ⌘1-5",
};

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
