// A run's own log lines: the first few, with the rest one click away, and a
// copy of the whole log. Swift's `LogBlock`.

import { h, fill, icon } from "../dom.js";
import * as bridge from "../bridge.js";

export function logBlock(log, shown = 8) {
  const lines = String(log).split("\n");
  const more = lines.length - shown;
  let all = false, copied = false;
  const el = h("div", { class: "logblock", data: { act: "log" } });
  function render() {
    fill(el,
      h("div", { class: "lb-head" },
        h("span", { class: "lb-label" }, "this run's log lines"),
        h("button", { class: "linkish", data: { act: "copy-log" }, title: "Copy the whole log",
          on: { click: () => { bridge.post("copy", { text: log }); copied = true; render(); } } }, icon("copy", 12), copied ? "copied" : "copy"),
        more > 0 ? h("button", { class: "linkish", data: { act: "log-all" }, on: { click: () => { all = !all; render(); } } },
          icon("rows", 12), all ? "show fewer" : `show all ${lines.length}`) : null),
      h("pre", { class: "lb-text" }, all || more <= 0 ? log : lines.slice(0, shown).join("\n")));
  }
  render();
  return el;
}
