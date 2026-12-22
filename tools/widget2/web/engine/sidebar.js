// The sidebar every look shares: whose window this is, back and forward with
// the search button, the five work panes and the lists with their attention
// dots, and a foot that never scrolls away: the last seven days in miniature,
// the look, the text size, dark or light, and Settings.
// A look restyles it through its skin; it never rebuilds it.

import { h, fill, icon } from "./dom.js";
import * as bridge from "./bridge.js";
import * as nav from "./nav.js";
import * as statusline from "./statusline.js";
import { THEMES } from "./looks.js";
import { SIZES } from "./sizes.js";
import { art } from "./look-art.js";

const WORK = ["flow", "ledger", "patterns", "reader", "landing"];
const LISTS = ["changes", "proposals", "hints", "intentions", "insights", "sessions", "evidence", "gates", "runs"];
/** Every page in the order the sidebar shows them, for ⌥↑ and ⌥↓. */
export const PAGES = [...WORK, ...LISTS, "settings"];

/**
 * One mark that slides from the old choice to the new, so a pick reads as "this
 * replaced that". The mark outlives the buttons, which may be drawn again.
 */
function slide(mark, on, along) {
  mark.classList.toggle("off", !on);
  if (!on) return;
  const [at, size] = along === "x" ? [on.offsetLeft, on.offsetWidth] : [on.offsetTop, on.offsetHeight];
  // The first placing, and one after the mark was away, does not travel.
  mark.classList.toggle("set", mark.dataset.placed === "1");
  mark.style[along === "x" ? "width" : "height"] = `${size}px`;
  mark.style.transform = along === "x" ? `translateX(${at}px)` : `translateY(${at}px)`;
  mark.dataset.placed = size ? "1" : "";
}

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

  // ---- the parts that stay put while their contents are drawn again ----
  const top = h("div", { class: "side-top" });
  const navMark = h("i", { class: "nav-mark off", "aria-hidden": "true" });
  const navHost = h("div", { class: "nav-host" });
  const middle = h("div", { class: "side-mid" }, navMark, navHost);
  /** The last visible page fades while there are more below it. */
  const fade = () => middle.classList.toggle("more", middle.scrollHeight - middle.clientHeight - middle.scrollTop > 4);
  middle.addEventListener("scroll", fade, { passive: true });
  const week = h("div", { class: "side-week" });
  const last = h("nav", { class: "nav nav-foot" });

  /** A row of choices with the sliding mark. `draw(value)` gives each button's face. */
  function choice(name, key, cls, options, lead) {
    const mark = h("i", { class: "seg-mark off", "aria-hidden": "true" });
    const buttons = options.map(([v, label, face]) => h("button", { class: "pref-opt", title: `${name}: ${label}`, "aria-label": `${name} ${label}`,
      data: { pref: key, value: v }, on: { click: (e) => { e.currentTarget.classList.add("play"); bridge.post("ui.set", { key, value: v }); },
        animationend: (e) => e.currentTarget.classList.remove("play"), mouseenter: () => statusline.setHelp(`${name}: ${label}`), mouseleave: () => statusline.setHelp("") } }, face));
    const seg = h("div", { class: ["pref-seg", cls], role: "group", "aria-label": name }, mark, buttons);
    return {
      row: h("div", { class: ["pref-row", `pref-row-${cls}`] }, lead, seg),
      buttons,
      set(value) {
        for (const b of buttons) { const on = b.dataset.value === value; b.classList.toggle("on", on); b.setAttribute("aria-pressed", String(on)); }
        slide(mark, buttons.find((b) => b.dataset.value === value), "x");
      },
    };
  }

  const built = THEMES.filter((t) => t.built);
  /** Any look but the one worn. */
  function roll() {
    const others = built.filter((t) => t.id !== prefs?.theme);
    dice.classList.remove("play"); void dice.offsetWidth; dice.classList.add("play");
    bridge.post("ui.set", { key: "ui.theme", value: others[Math.floor(Math.random() * others.length)].id });
  }
  const dice = h("button", { class: "pref-icon pref-dice", data: { act: "roll-look" }, title: "Pick a look at random", "aria-label": "Pick a look at random",
    on: { click: roll, mouseenter: () => statusline.setHelp(prefs?.shuffle ? "Pick a look at random; a new one also comes each time the window opens" : "Pick a look at random"), mouseleave: () => statusline.setHelp("") } }, icon("dice", 15));
  const looks = choice("Look", "ui.theme", "looks", built.map((t) => [t.id, t.name, h("span", { class: "look-art" })]), dice);
  const sizes = choice("Text size", "ui.scale", "sizes", SIZES.map((s) => [s.id, s.name, h("span", { class: "a", style: { "--a": `${s.letter}px` } }, "A")]),
    h("span", { class: "pref-icon", "aria-hidden": "true" }, icon("size", 14)));
  const scheme = choice("Appearance", "ui.appearance", "scheme",
    [["light", "Light", icon("sun", 14)], ["dark", "Dark", icon("moon", 14)], ["system", "Follow the system", icon("system", 14)]],
    h("span", { class: "pref-icon", "aria-hidden": "true" }, icon("contrast", 14)));
  const foot = h("div", { class: "side-foot" }, week, looks.row, sizes.row, scheme.row, last);
  el.append(top, middle, foot);

  let drawn = null;
  /** The little scenes, in the scheme on screen. */
  function drawArt() {
    const s = prefs?.scheme ?? "dark";
    if (s === drawn) return;
    drawn = s;
    looks.buttons.forEach((b, i) => art(built[i].id, s).then((svg) => { if (drawn === s && svg) b.firstChild.replaceChildren(svg); }));
  }

  function place() {
    slide(navMark, navHost.querySelector(".nav-item.on"), "y");
    looks.set(prefs?.theme ?? built[0].id);
    sizes.set(prefs?.scale ?? "M");
    scheme.set(prefs?.appearance ?? "system");
  }

  function render() {
    const said = meta?.lastSearch ?? "";
    const step = (id, label, key, can, go) => h("button", { class: "side-step", data: { act: id }, title: `${label} (${key})`, "aria-label": label, disabled: !can, on: { click: go } }, icon(id, 14));
    fill(top,
      h("div", { class: "idcard", "aria-label": `i-dream v${meta?.appVersion ?? ""}` },
        h("img", { class: "appicon", src: "engine/app-icon.svg", alt: "" }),
        h("div", {}, h("b", {}, "i-dream"), h("small", {}, `v${meta?.appVersion ?? ""}`))),
      h("div", { class: "side-tools" },
        step("back", "Back", "⌘[", nav.canGoBack(), nav.goBack), step("forward", "Forward", "⌘]", nav.canGoForward(), nav.goForward),
        h("button", { class: "side-search", data: { act: "search" }, title: said ? `Search everything, last: ${said} (⌘K)` : "Search everything (⌘K)",
          on: { click: () => search?.() } }, icon("search", 13), h("span", {}, said || "Search  ⌘K"))));
    fill(navHost,
      h("nav", { class: "nav", "aria-label": "Work" }, WORK.map(navItem)),
      h("div", { class: "shelfhead" }, "Lists"),
      h("nav", { class: "nav", "aria-label": "Lists" }, LISTS.map(navItem)));
    fill(week, flow ? h("div", { class: "shelfhead" }, "Last 7 days") : null, mini());
    fill(last, navItem("settings"));
    dice.classList.toggle("on", !!prefs?.shuffle);
    drawArt();
    place();
  }

  render();
  // A look's own fonts and a new size move every row; the marks follow.
  new ResizeObserver(place).observe(navHost);
  new ResizeObserver(fade).observe(middle);
  return {
    update(next) {
      if ("meta" in next) meta = next.meta;
      if ("prefs" in next) prefs = next.prefs;
      if ("flow" in next) flow = next.flow;
      const moved = "pane" in next && next.pane !== current;
      if ("pane" in next) current = next.pane;
      render();
      if (moved) navHost.querySelector(".nav-item.on")?.scrollIntoView({ block: "nearest" });
    },
  };
}
