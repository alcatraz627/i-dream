// The line at the foot of the window: the hover help or the pane's key hint
// on the left; the outcome-check state and how fresh the record is on the
// right. Every word and tooltip is the native status line's.

import { h, clear, fill } from "./dom.js";
import * as bridge from "./bridge.js";
import { HINTS } from "./keys.js";

let el = null;
let help = "";
let hint = HINTS.flow;
let meta = null;

export function mount(node) { el = node; render(); }
export function setHelp(text) { if (text !== help) { help = text || ""; render(); } }
export function setHint(text) { hint = text; render(); }
export function setMeta(m) { meta = m; render(); }

function render() {
  if (!el) return;
  const right = [];
  if (meta?.verifying) {
    right.push(h("span", { class: "st-busy", data: { st: "verifying" } }, h("i", { class: "busy-dot" }), "Checking outcomes"));
  } else if (meta?.verifyError) {
    right.push(h("button", { class: "st-warn linkish", title: meta.verifyError, data: { st: "verify-failed" },
      on: { click: () => bridge.post("verifyRetry") } }, "Outcome checks did not run, try again"));
  }
  const rd = meta?.reading;
  if (rd?.state === "fresh") right.push(h("span", { class: "st-read", title: `Read from the CLI at ${rd.abs}`, data: { st: "fresh" } }, `read ${rd.ago} ago`));
  if (rd?.state === "stale") right.push(h("span", { class: "st-warn", title: `Last good read at ${rd.abs}`, data: { st: "stale" } }, `as of ${rd.ago}: ${rd.why}`));
  fill(el, h("span", { class: "st-left", data: { st: help ? "help" : "hint" } }, help || hint), h("span", { class: "st-right" }, right));
}
