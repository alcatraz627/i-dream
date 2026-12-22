// An id, shown as itself, that opens where the item lives. The page does not
// decide where that is: it sends `openId`, and Swift resolves the id with its
// own index and routes the dive, here or to a native pane; an item with no
// pane opens in the search's card.

import { h, icon } from "../dom.js";
import * as bridge from "../bridge.js";
import * as nav from "../nav.js";

export function idChip(id, { label } = {}) {
  const copy = h("button", { class: "idchip-copy", title: "Copy the id", "aria-label": `Copy ${id}`, data: { act: "copy-id" } }, icon("copy", 12));
  copy.addEventListener("click", () => {
    bridge.post("copy", { text: id });
    copy.textContent = "copied";
  });
  return h("span", { class: "idchip", data: { ref: id } },
    label ? h("span", { class: "idchip-label" }, label) : null,
    h("button", { class: "idchip-open", title: "Open where this lives", data: { act: "open-id" },
      on: { click: () => nav.openId(id) } }, id),
    copy);
}
