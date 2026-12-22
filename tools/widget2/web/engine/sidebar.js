// The sidebar every look shares: whose window this is, the search button,
// the five work panes and the lists with their attention dots, the last
// seven days in miniature, the Size and Appearance rows, and Settings.
// A look restyles it through its skin; it never rebuilds it.

import { h, clear, fill, icon } from "./dom.js";
import * as bridge from "./bridge.js";
import * as nav from "./nav.js";
import * as statusline from "./statusline.js";

const WORK = ["flow", "ledger", "patterns", "reader", "landing"];
const LISTS = ["changes", "proposals", "hints", "intentions", "insights", "sessions", "evidence", "gates", "runs"];

export function mount(el, { search } = {}) {
  let meta = null, prefs = null, flow = null, current = "flow";

  function title(id) { return meta?.panes?.find((p) => p.id === id)?.title ?? id; }
  function navItem(id) {
    const att = meta?.attention?.find((a) => a.pane === id);
    const key = meta?.panes?.find((p) => p.id === id)?.key;
    return h("button", {
      class: ["nav-item", current === id && "on"], data: { pane: id }, title: key ? `${title(id)} (${key})` : title(id),
      "aria-current": current === id ? "page" : null, on: { click: () => nav.go(id) },
    }, icon(id), h("span", { class: "nav-name" }, title(id)),
      att ? h("span", { class: ["dot", `sev-${att.sev}`], role: "img", "aria-label": att.phrase, title: att.phrase })
          : key ? h("kbd", { class: "nav-kbd" }, key) : null);
  }

  function prefRow(name, iconName, key, options, value) {
    return h("div", { class: "pref-row" }, h("span", { class: "pref-icon", title: name }, icon(iconName, 13)),
      h("div", { class: "pref-seg", role: "group", "aria-label": name }, options.map(([v, label, glyph]) =>
        h("button", { class: ["pref-opt", value === v && "on"], title: `${name}: ${label}`, "aria-label": `${name} ${label}`,
          "aria-pressed": String(value === v), data: { pref: key, value: v },
          on: { click: () => bridge.post("ui.set", { key, value: v }) } }, glyph))));
  }

  function mini() {
    if (!flow) return null;
    const span = flow.window.to - flow.window.from;
    return h("button", { class: "mini-track", title: "Cycles of the last 7 days (opens Flow)", data: { act: "mini" },
      on: { click: () => nav.go("flow"), mouseenter: () => statusline.setHelp("Cycles of the last 7 days (opens Flow)"),
            mouseleave: () => statusline.setHelp("") } },
      flow.days.map((d, i) => h("i", { class: "mini-day", style: { left: `${(i / 7) * 100}%` } })),
      flow.cycles.map((c) => h("i", { class: ["mini-mark", `k-${c.kind}`, c.produced && "produced"],
        style: { left: `${((c.t - flow.window.from) / span) * 100}%`, height: `${4 + c.depth * 5}px` } })));
  }

  function render() {
    const last = meta?.lastSearch ?? "";
    fill(el, 
      h("div", { class: "idcard", "aria-label": `i-dream v${meta?.appVersion ?? ""}` },
        h("img", { class: "appicon", src: "engine/app-icon.svg", alt: "" }),
        h("div", {}, h("b", {}, "i-dream"), h("small", {}, `v${meta?.appVersion ?? ""}`))),
      h("button", { class: "side-search", data: { act: "search" }, title: last ? `Search everything, last: ${last} (⌘K)` : "Search everything (⌘K)",
        on: { click: () => search?.() } }, icon("search", 13), h("span", {}, last || "Search  ⌘K")),
      h("nav", { class: "nav", "aria-label": "Work" }, WORK.map(navItem)),
      h("div", { class: "shelfhead" }, "Lists"),
      h("nav", { class: "nav", "aria-label": "Lists" }, LISTS.map(navItem)),
      h("div", { class: "grow" }),
      flow ? h("div", { class: "shelfhead" }, "Last 7 days") : null,
      mini(),
      prefRow("Size", "size", "ui.scale", [["S", "Small", h("span", { class: "a s" }, "A")], ["M", "Medium", h("span", { class: "a m" }, "A")], ["L", "Large", h("span", { class: "a l" }, "A")]], prefs?.scale ?? "S"),
      prefRow("Appearance", "contrast", "ui.appearance", [["system", "Follow the system", icon("system", 13)], ["dark", "Dark", icon("moon", 13)], ["light", "Light", icon("sun", 13)]], prefs?.appearance ?? "system"),
      h("nav", { class: "nav nav-foot" }, navItem("settings")),
    );
  }

  render();
  return {
    update(next) {
      if ("meta" in next) meta = next.meta;
      if ("prefs" in next) prefs = next.prefs;
      if ("flow" in next) flow = next.flow;
      if ("pane" in next) current = next.pane;
      render();
    },
  };
}
