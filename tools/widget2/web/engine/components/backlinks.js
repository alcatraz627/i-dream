// An opened item's links, both ways: what it points at, and what points at
// it. Each link is named by the item it reaches ("hint: …") and opens where
// that item lives; Swift resolves the id, as an id chip does. At most `shown`
// of each, with the rest counted.

import { h } from "../dom.js";
import * as nav from "../nav.js";
import { resolveId } from "../select.js";

function link(id, item) {
  const text = item ? `${item.kind === "slug" ? "mistake" : item.kind}: ${item.title}` : id;
  return h("button", { class: "bl-link", title: item ? `Open ${item.title}` : `Open ${id}`, data: { act: "open-link", ref: id },
    on: { click: () => nav.openId(id) } }, text);
}

/** related: ids this item points at; back: items that point at it; idx: the prepared index. */
export function backlinks(related, back, idx, shown = 40) {
  const rel = related ?? [];
  // A link that runs both ways is named once.
  back = back.filter((b) => !rel.includes(b.id));
  return [
    rel.length ? h("section", { class: "bl", data: { links: "out" } },
      h("h4", { class: "bl-h" }, "points at"),
      h("div", { class: "bl-links" }, rel.slice(0, shown).map((id) => link(id, resolveId(idx, id)))),
      rel.length > shown ? h("div", { class: "bl-more" }, `and ${rel.length - shown} more`) : null) : null,
    back.length ? h("section", { class: "bl", data: { links: "in" } },
      h("h4", { class: "bl-h" }, "pointed at by"),
      h("div", { class: "bl-links" }, back.slice(0, shown).map((b) => link(b.id, b))),
      back.length > shown ? h("div", { class: "bl-more" }, `and ${back.length - shown} more`) : null) : null,
  ];
}
