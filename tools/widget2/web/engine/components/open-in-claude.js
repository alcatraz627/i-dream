// The "open in claude" row: copy a command that starts a Claude session on
// this item, or show it. Swift builds the command (its quoting is checked by
// the probe); the page only asks for it.

import { h, fill, icon } from "../dom.js";
import * as bridge from "../bridge.js";

export function openInClaude(kind, id) {
  let cmd = null, showing = false, copied = false;
  const el = h("div", { class: "oic", data: { act: "open-in-claude" } });
  async function command() {
    if (!cmd) cmd = (await bridge.post("openInClaude", { kind, id }))?.command ?? null;
    return cmd;
  }
  function render() {
    fill(el,
      h("span", { class: "oic-label" }, "open in claude"),
      h("button", { class: "linkish", data: { act: "oic-copy" }, title: "Copy a command that opens a Claude session on this item",
        on: { click: async () => { const c = await command(); if (c) { await bridge.post("copy", { text: c }); copied = true; render(); } } } },
        icon("copy", 12), copied ? "copied" : "copy"),
      h("button", { class: "linkish", data: { act: "oic-show" },
        on: { click: async () => { await command(); showing = !showing; render(); } } }, icon("code", 12), showing ? "hide command" : "show command"),
      showing && cmd ? h("code", { class: "oic-cmd" }, cmd) : null);
  }
  render();
  return el;
}
