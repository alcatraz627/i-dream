// The keyboard, in one table per pane. The same table writes the Keys rows
// in each pane's help, so a key the help names is a key that works. Precedence
// (SPEC.md §2.5.1): ⌘ keys belong to the native menus; a text field keeps
// its keys; a focused control group owns its arrows and Return; the pane
// owns the rest, and j k always move the pane cursor.

const EVERYWHERE = [["⌘K", "search everything"], ["⌘G ⇧⌘G", "next and previous result"], ["⌘1-5", "change pane"], ["⌥↑ ⌥↓", "page above and below"], ["⌘[ ⌘]", "back and forward"],
  ["⌘+ ⌘− ⌘0", "text size"], ["⌘R", "refresh"], ["⌘,", "settings"], ["⌘/", "these keys"]];
const ROWS = [["↑ ↓", "move, also j k"], ["return", "open"], ["esc", "back out"], ["⌘F", "search this pane, also /"], ["f", "first filter"]];
const KEYS = {
  flow: [["↑ ↓", "step through cycles, also j k"], ["return", "open the cycle"], ["tab", "stages, then findings"], ["esc", "clear"]],
  patterns: [["↑ ↓", "move in the list, also j k"], ["return", "open"], ["arrows", "follow links from an open pattern"], ["⌥ arrows", "pan"],
    ["⌘+ ⌘− ⌘0", "zoom the map"], ["⌘F", "search this pane, also /"], ["f", "first category"], ["esc", "clear"]],
  ledger: ROWS, reader: ROWS, landing: ROWS,
  changes: [["↑ ↓", "move, also j k"], ["return", "open where it happened"]],
  settings: [["tab", "next control"], ["return", "save a number"], ["esc", "leave a field"]],
};

/** The keys that work on a pane, as [key, what it does]; the lists share one set. */
export const keysFor = (paneId) => {
  const own = KEYS[paneId] ?? ROWS;
  // A pane that gives a shared key its own job names it once.
  return [...own, ...EVERYWHERE.filter(([k]) => !own.some(([o]) => o === k || (o[0] === "⌥" && k[0] === "⌥")))];
};

let paneKeys = null;
let overlay = null;
let onStepPage = () => {};
/** Who moves to the page above or below in the sidebar, for ⌥↑ and ⌥↓. */
export function onStep(fn) { onStepPage = fn; }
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

/** Puts the keyboard in the pane's own search field; false when the pane has none. */
export function findInPane() {
  if (!paneKeys?.["/"]) return false;
  paneKeys["/"]();
  return true;
}

export function handle(e) {
  if (e.metaKey || e.ctrlKey) return false;
  // The keys sheet closes itself on esc, and nothing runs underneath it.
  if (document.querySelector("dialog[open]")) return false;
  if (overlay) {
    const r = overlay(e);
    if (r === "took") e.preventDefault();
    return true;
  }
  const t = e.target;
  const editing = t && (t.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(t.tagName || ""));
  if (editing) {
    if (e.key === "Escape") {
      // In a search, the first esc clears it and the second leaves it. Any other field keeps its words.
      if (t.type === "search" && t.value) { t.value = ""; t.dispatchEvent(new Event("input", { bubbles: true })); } else t.blur();
      e.preventDefault();
      return true;
    }
    // From a pane's search, the arrows move through what it found, return opens it, and the cursor stays in the box.
    if (e.key === "Enter" && t.type === "search" && paneKeys?.Enter) { paneKeys.Enter(e); e.preventDefault(); return true; }
    const step = t.type === "search" && { ArrowDown: "j", ArrowUp: "k" }[e.key];
    if (step && paneKeys?.[step]) { paneKeys[step](e); e.preventDefault(); return true; }
    return false;
  }
  // The map pans with ⌥ and the arrows, so there the pane takes them.
  if (e.altKey && (e.key === "ArrowUp" || e.key === "ArrowDown") && !paneKeys?.pans) { onStepPage(e.key === "ArrowUp" ? -1 : 1); e.preventDefault(); return true; }
  const group = t?.closest?.("[data-group]");
  if (group && e.key !== "j" && e.key !== "k") {
    const g = groups.get(group);
    if (g && g(e)) { e.preventDefault(); return true; }
  }
  // Return on a button or link the owner tabbed to is that control's own click: the pane's cursor may be on another row.
  if (e.key === "Enter" && t?.closest?.("button, a[href]")) return false;
  // Up and down move the cursor in every list; a pane that needs them for more says so itself.
  const fn = paneKeys?.[e.key] ?? (e.altKey ? null : paneKeys?.[{ ArrowDown: "j", ArrowUp: "k" }[e.key]]);
  if (fn && fn(e) !== false) { e.preventDefault(); return true; }
  return false;
}

document.addEventListener("keydown", handle);

/** Roving focus inside a group: one control takes Tab, arrows move between the rest. */
export function rove(items, i) {
  items.forEach((el, j) => el.setAttribute("tabindex", j === i ? "0" : "-1"));
  items[i]?.focus();
}
