// The keys that work here, over the page: ⌘/ opens it, ⌘/ or esc closes it.
// Its rows come from the table the key handler sits beside.

import { h, fill } from "./dom.js";
import { keysFor } from "./keys.js";

let sheet = null;

/** Any other command puts the sheet away first, so a key looked up works at once. */
export const close = () => { if (sheet?.open) sheet.close(); };

export function toggle(paneId) {
  if (!sheet) {
    sheet = h("dialog", { class: "keysheet", "aria-label": "Keys" });
    // A click on the dimmed page around the sheet closes it.
    sheet.addEventListener("click", (e) => { if (e.target === sheet) sheet.close(); });
    document.body.append(sheet);
  }
  if (sheet.open) { sheet.close(); return; }
  fill(sheet, h("div", { class: "keysheet-in" }, h("h2", {}, "Keys"),
    h("dl", {}, keysFor(paneId).map(([k, what]) => [h("dt", {}, k.split(" ").map((one) => h("kbd", {}, one))), h("dd", {}, what)]))));
  sheet.showModal();
}
