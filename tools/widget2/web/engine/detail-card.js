// One item read in full, for a kind with no pane of its own (an association,
// a job, a pattern past the drawn ones): its kind, title and facts, its id,
// how long ago, every id it points at as a link that follows on through the
// index, and the open-in-claude row. Swift's `DetailCard`, word for word.

import { h, ageText, absTime } from "./dom.js";
import { fieldLines } from "./components/field-lines.js";
import { idChip } from "./components/id-chip.js";
import { openInClaude } from "./components/open-in-claude.js";
import { firstWithId } from "./select.js";

/** Fields drawn elsewhere in an opened item, or too long for one line. */
const ELSEWHERE = new Set(["source", "log", "transcript", "text"]);
export const POINTS_SHOWN = 24;

/** A piece of the detail sentence that only restates a field ("exit 0" beside exit = 0). */
function restates(part, fields) {
  return Object.entries(fields).some(([k, v]) => v && (part === v || part === `${k} ${v}` || (v.length >= 3 && part.endsWith(` ${v}`))));
}

/** e: an index entry; idx: the prepared index; follow(id): a link's click. */
export function detailCard(e, idx, follow) {
  const fields = e.fields ?? {};
  const parts = String(e.detail ?? "").split(" · ").map((p) => p.trim()).filter((p) => p && !restates(p, fields));
  const rows = Object.entries(fields).filter(([k, v]) => !ELSEWHERE.has(k) && v).sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0));
  const at = e.at ? new Date(e.at) : null;
  const rel = e.related ?? [];
  return h("article", { class: "dcard", data: { id: `card:${e.uid}`, kind: e.kind } },
    h("div", { class: "dc-kind" }, e.kind),
    h("h2", { class: "dc-title" }, fields.text || e.title),
    parts.map((p) => h("p", { class: "dc-part" }, p)),
    rows.length ? fieldLines(rows) : null,
    h("div", { class: "dc-id" }, idChip(e.id),
      at && !isNaN(at) ? h("span", { class: "dc-age", title: absTime(at) }, `· ${ageText((Date.now() - at) / 1000)} ago`) : null),
    rel.length ? [
      h("h3", { class: "dc-h" }, "points at"),
      h("div", { class: "dc-links" }, rel.slice(0, POINTS_SHOWN).map((id) => {
        const t = firstWithId(idx, id);
        const text = t ? `${t.kind}: ${t.title}` : id;
        return h("button", { class: "dc-link", title: text, data: { act: "follow", ref: id }, on: { click: () => follow(id) } }, text);
      })),
      rel.length > POINTS_SHOWN ? h("div", { class: "dc-more" }, `and ${rel.length - POINTS_SHOWN} more`) : null,
    ] : null,
    openInClaude(e.kind, e.id),
    h("div", { class: "dc-back" }, "esc goes back"));
}
