// An opened item's facts, one per line: a label beside its value. A value can
// be marked as a warning (the fix line) or as a path to copy.

import { h, icon } from "../dom.js";
import * as bridge from "../bridge.js";

/** lines: [label, value, {tone, mono, copy}] with null or empty values left out. */
export function fieldLines(lines) {
  return h("dl", { class: "fields" }, lines.filter((l) => l && l[1] != null && l[1] !== "").map(([label, value, o = {}]) => [
    h("dt", {}, label),
    h("dd", { class: [o.tone && `tone-${o.tone}`, o.mono && "mono"], data: { field: label } },
      o.mono ? h("span", { class: "sel" }, value) : value,
      o.copy ? h("button", { class: "linkish copy", title: `Copy the ${label}`, data: { act: `copy-${label}` },
        on: { click: (e) => { bridge.post("copy", { text: value }); e.currentTarget.textContent = "copied"; } } }, icon("copy", 12)) : null),
  ]));
}
