// Settings: the few settings a control can really change, and every other
// one read-only. Controls holds when cycles run, the usage guard, the
// modules, and the window's own look (size, appearance, look, palette, Dock).
// All settings shows the rest in two columns. Swift says what each control
// holds, whether it can be used and why not; the page draws it and sends a
// change back through the bridge. Today's `SettingsPane`.

import { h, clear, fill, icon } from "./dom.js";
import * as bridge from "./bridge.js";
import * as keys from "./keys.js";
import * as header from "./pane-header.js";
import { THEMES, paletteFor } from "./looks.js";
import { SIZES, DEFAULT as DEFAULT_SIZE } from "./sizes.js";
import { art } from "./look-art.js";
import { setShown, countDraw } from "./scheduler.js";

/** When a change takes effect, where that is not at once: most controls work straight away, so only the others are tagged. */
const APPLIES = { "next-recon": ["next daily recon", "info"], restart: ["after daemon restart", "warn"] };
const SCHEMES = { dark: "dark", light: "light" };

export function create(root, theme, api) {
  // Set when something arrived while the pane was away: an unchanged pane comes back as it was drawn.
  let stale = true;
  let sec = null, prefs = null, copy = null, look = theme, waitSince = null, waitTimer = 0, asked = false;
  let revision = null;
  // A number field keeps what is typed across redraws, until Return saves it or Swift's revision moves.
  const fields = new Map();

  const el = h("section", { class: "pane pane-settings", data: { id: "settings" }, "aria-label": "Settings", hidden: true });
  const scroll = h("div", { class: "pane-scroll" });
  const head = h("header", { class: "pane-head" });
  const tabs = h("div", { class: "st-tabs", role: "tablist", "aria-label": "Settings view" });
  const status = h("div", { class: "st-status", "aria-live": "polite" });
  const content = h("div", { class: "st-content" });
  const body = h("div", { class: "st-body" }, tabs, status, content);
  scroll.append(head, body);
  el.append(scroll);
  root.append(el);

  const hdr = header.mount(head, "settings", { changed: api.changed });
  const tab = () => (prefs?.settingsTab === "all" ? "all" : "controls");
  const post = (action, args) => bridge.post(action, args);

  // ---- render ----
  function render() {
    // Drawn on show, from the latest data.
    if (el.hidden) { stale = true; return; }
    stale = false;
    hdr.update({ copy, chips: [], status: "" });
    renderTabs();
    renderStatus();
    if (sec && revision !== sec.revision) {
      // Swift ran a command: a field showing a rejected or unsaved value goes back to the saved one.
      revision = sec.revision;
      fields.clear();
    }
    if (tab() === "all") renderAll(); else renderControls();
    countDraw("settings", "body");
  }

  function renderTabs() {
    const t = tab();
    fill(tabs, [["controls", "Controls", "gauge"], ["all", "All settings", "doc"]].map(([id, label, ic]) =>
      h("button", { class: ["st-tab", t === id && "on"], role: "tab", "aria-selected": String(t === id), data: { tab: id },
        on: { click: () => { if (tab() !== id) post("ui.set", { key: "ui.settingsTab", value: id }); } } }, icon(ic, 13), label)));
  }

  /** One line under the tabs: what failed, what is running, or what just saved; and the restart a change waits for. */
  function renderStatus() {
    clear(status);
    clearTimeout(waitTimer);
    if (!sec) return;
    if (sec.error) {
      status.append(h("div", { class: "st-error", data: { st: "failed" }, role: "alert" }, h("b", {}, sec.error),
        !sec.loaded ? h("button", { class: "btn", data: { act: "settings-retry" }, on: { click: () => post("settings.load") } }, icon("cycle", 13), "Try again") : null));
    } else if (sec.busy) {
      status.append(h("div", { class: "busy", data: { st: "busy" } }, h("i", { class: "busy-dot" }), sec.busy));
    } else if (sec.notice) {
      status.append(h("div", { class: "st-notice", data: { st: "notice" } }, `✓ ${sec.notice}`));
    } else if (!sec.loaded) {
      // Nothing for the first second of waiting, then a line that says what is happening.
      waitSince ??= performance.now();
      const left = 1000 - (performance.now() - waitSince);
      const show = () => { if (sec && !sec.loaded && !sec.error) status.replaceChildren(h("div", { class: "busy", data: { st: "loading" } }, h("i", { class: "busy-dot" }), "Reading the settings")); };
      if (left <= 0) show(); else waitTimer = setTimeout(show, left);
    }
    if (sec.loaded) waitSince = null;
    if (sec.pending) {
      const busy = !!sec.busy;
      status.append(h("div", { class: "st-pending", data: { st: "pending" } }, icon("cycle", 14), h("span", {}, sec.pending.text),
        h("button", { class: "btn", data: { act: "restart" }, disabled: busy, title: busy ? "Wait for the current change to finish" : "Restart so the change takes effect",
          on: { click: () => post("settings.restartDaemon") } }, icon("cycle", 13), "Restart daemon")));
    }
  }

  // ---- Controls ----
  function renderControls() {
    // A field being typed in keeps the keyboard and its cursor when new data redraws the page around it.
    const at = document.activeElement, field = [...fields.values()].includes(at) ? [at.selectionStart, at.selectionEnd] : null;
    const groups = sec?.loaded ? (sec.groups ?? []).map(group) : [];
    fill(content, h("div", { class: "st-groups" }, groups, windowGroup()));
    if (field && at.isConnected && document.activeElement !== at) { at.focus(); at.setSelectionRange(...field); }
  }

  function card(id, ic, title, kids, note) {
    return h("section", { class: "st-card", data: { group: id }, "aria-label": title },
      h("h2", { class: "st-card-title" }, icon(ic, 14), h("span", {}, title), note ? h("small", {}, note) : null), kids);
  }

  function group(g) {
    return card(g.id, g.icon, g.title, [
      g.inactive ? h("p", { class: "st-inactive", data: { st: "inactive" } }, g.inactive) : null,
      g.rows.map(row),
    ]);
  }

  function appliesTag(a) {
    const t = APPLIES[a];
    return t ? h("span", { class: ["st-applies", `tone-${t[1]}`] }, t[0]) : null;
  }

  /** One control: its words on the left, the control on the right, disabled with its reason when it cannot be used. */
  function row(r) {
    const why = r.enabled ? null : r.reason;
    return h("div", { class: ["st-row", !r.enabled && "off", r.kind === "number" && "st-row-number"], data: { key: r.key, kind: r.kind } },
      h("div", { class: "st-words" },
        h("div", { class: "st-title" }, h("span", {}, r.title), appliesTag(r.applies)),
        r.detail ? h("p", { class: "st-detail" }, r.detail) : null,
        // A schedule that cannot be switched says why in words as well as on hover; a wait for a
        // running change is said once, on the busy line.
        why && r.kind === "schedule" && !sec?.busy ? h("p", { class: "st-reason", data: { st: "reason" } }, why) : null),
      h("span", { class: "st-control", title: why ?? null }, control(r)));
  }

  function control(r) {
    const off = !r.enabled;
    if (r.kind === "choice") {
      const sel = h("select", { class: "st-select", "aria-label": r.title, disabled: off, data: { key: r.key } },
        r.choices.map((c) => h("option", { value: c.value, selected: c.value === r.value }, c.label)));
      sel.addEventListener("change", () => post("settings.set", { key: r.key, value: sel.value }));
      return sel;
    }
    if (r.kind === "number") return numberField(r, off);
    const on = r.value === true;
    const send = () => {
      if (r.kind === "schedule") post("settings.schedule", { name: r.key, on: !on });
      else if (r.kind === "usageGuard") post("settings.usageGuard", { on: !on });
      else post("settings.set", { key: r.key, value: on ? "false" : "true" });
    };
    return toggle(r.title, on, off, send, r.key);
  }

  function toggle(label, on, off, send, key) {
    return h("button", { class: ["st-switch", on && "on"], role: "switch", "aria-checked": String(on), "aria-label": label, disabled: off,
      data: { key }, on: { click: send } }, h("i", {}));
  }

  /** A whole number saved on Return; anything else snaps back to the saved value. 0 leaves the window unchecked. */
  function numberField(r, off) {
    let input = fields.get(r.key);
    if (!input) {
      input = h("input", { class: "st-number", type: "text", inputmode: "numeric", autocomplete: "off", spellcheck: "false", "aria-label": r.title, data: { key: r.key } });
      input.value = r.value;
      input.addEventListener("keydown", (e) => {
        if (e.key !== "Enter") return;
        e.preventDefault();
        const typed = input.value.trim().replace(/,/g, "");
        const cur = fields.get(r.key)?.dataset.saved ?? r.value;
        if (/^\d+$/.test(typed)) post("settings.set", { key: r.key, value: String(parseInt(typed, 10)) });
        else input.value = cur;
      });
      fields.set(r.key, input);
    }
    // A saved number moves on screen once Swift's reread brings it, unless the owner has typed something else since.
    const was = input.dataset.saved;
    if (was !== undefined && was !== String(r.value) && input.value === was) input.value = r.value;
    input.dataset.saved = r.value;
    input.disabled = off;
    return h("span", { class: "st-numwrap" }, input, h("span", { class: "st-unit" }, r.unit));
  }

  // ---- Window: the dashboard's own look ----
  function windowGroup() {
    const w = sec?.window ?? {};
    const appearance = prefs?.appearance ?? "system";
    const dock = prefs?.dock ?? w.dock ?? false;
    const seg = (name, key, value, options) => h("div", { class: "st-seg", role: "group", "aria-label": name },
      options.map(([v, label, name]) => h("button", { class: ["st-seg-opt", value === v && "on"], title: name ?? null, "aria-label": name ?? null, "aria-pressed": String(value === v), data: { pref: key, value: v },
        on: { click: () => { if (value !== v) post("ui.set", { key, value: v }); } } }, label)));
    const line = (title, ctl, detail) => h("div", { class: "st-row st-row-window" },
      h("div", { class: "st-words" }, h("div", { class: "st-title" }, h("span", {}, title)), detail ? h("p", { class: "st-detail" }, detail) : null),
      h("span", { class: "st-control" }, ctl));
    return card("window", "window", "Window", [
      lookPicker(),
      line("New look each time", h("span", { class: "st-dock" },
        h("button", { class: "btn st-dice", data: { act: "roll" }, title: "Pick a look at random now", on: { click: (e) => { e.currentTarget.classList.add("play"); rollLook(); } } }, icon("dice", 14), "Roll now"),
        toggle("New look each time", !!prefs?.shuffle, false, () => post("ui.set", { key: "ui.theme.shuffle", value: prefs?.shuffle ? "false" : "true" }), "ui.theme.shuffle")), "Picked at random when the dashboard opens"),
      line("Text size", seg("Text size", "ui.scale", prefs?.scale ?? DEFAULT_SIZE, SIZES.map((s) => [s.id, h("span", { style: { fontSize: `${s.letter}px`, lineHeight: 1 } }, "A"), s.name]))),
      line("Appearance", seg("Appearance", "ui.appearance", appearance, [["light", "Light"], ["dark", "Dark"], ["system", "System"]])),
      palettePicker(appearance),
      line("Dock", h("span", { class: "st-dock", title: "Dock icon and app switcher entry while open" },
        toggle("Show in Dock and app switcher", dock, false, () => post("ui.set", { key: "appSwitcher", value: dock ? "false" : "true" }), "appSwitcher"),
        h("span", {}, "Show in Dock and app switcher"))),
      h("div", { class: "st-notes" },
        w.refresh ? h("p", { class: "st-detail" }, w.refresh) : null,
        w.cli ? h("p", { class: "st-path" }, w.cli) : null,
        w.openLog ? h("p", { class: "st-path" }, w.openLog) : null),
      h("button", { class: "btn st-forget", data: { act: "forget" }, title: "Reset what counts as new since you last looked",
        on: { click: () => post("lastLook.forget") } }, icon("clock", 13), "Forget my last look"),
    ]);
  }

  function rollLook() {
    const others = THEMES.filter((t) => t.built && t.id !== (prefs?.theme ?? look.id));
    post("ui.set", { key: "ui.theme", value: others[Math.floor(Math.random() * others.length)].id });
  }

  /** Every look, built or coming: only a built one can be picked; the rest say they are not yet available. */
  function lookPicker() {
    const current = prefs?.theme ?? look.id;
    return h("div", { class: "st-row st-row-window st-row-pick" },
      h("div", { class: "st-words" }, h("div", { class: "st-title" }, h("span", {}, "Look")),
        h("p", { class: "st-detail" }, "How the whole dashboard is drawn")),
      h("div", { class: "st-picks", role: "radiogroup", "aria-label": "Look" }, THEMES.map((t) => {
        const on = t.built && t.id === current;
        const scene = h("span", { class: "look-art" });
        if (t.built) art(t.id, prefs?.scheme ?? "dark").then((svg) => svg && scene.replaceChildren(svg));
        return h("button", { class: ["st-pick", "st-look", on && "on", !t.built && "soon"], role: "radio", "aria-checked": String(on),
          disabled: !t.built, title: t.built ? t.name : `${t.name}: not yet available`, data: { theme: t.id },
          on: { click: () => { if (t.built && !on) post("ui.set", { key: "ui.theme", value: t.id }); } } },
          scene, h("b", {}, t.name), on || !t.built ? h("small", {}, on ? "in use" : "not yet available") : null);
      })));
  }

  /**
   * The look's palettes, and following the system. A palette is drawn in one scheme, so
   * picking one also sets Appearance to that scheme; following the system shows the
   * picked palette of whichever scheme the system is in.
   */
  function palettePicker(appearance) {
    const following = appearance === "system";
    const pick = following ? null : paletteFor(look, appearance, prefs?.palettes)?.id;
    const opt = (id, name, sub, on, click) => h("button", { class: ["st-pick", on && "on"], role: "radio", "aria-checked": String(on),
      data: { palette: id }, title: name, on: { click } }, h("b", {}, name), h("small", {}, sub));
    return h("div", { class: "st-row st-row-window st-row-pick" },
      h("div", { class: "st-words" }, h("div", { class: "st-title" }, h("span", {}, "Palette")),
        h("p", { class: "st-detail" }, `${look.name}'s colours, light or dark.`)),
      h("div", { class: "st-picks", role: "radiogroup", "aria-label": "Palette" },
        opt("system", "Follow the system", "night or day with macOS", following, () => { if (!following) post("ui.set", { key: "ui.appearance", value: "system" }); }),
        // Dark palettes first, then light, each in the look's own order.
        [...look.palettes].sort((a, b) => (a.scheme === b.scheme ? 0 : a.scheme === "dark" ? -1 : 1)).map((p) => opt(p.id, p.name, SCHEMES[p.scheme] ?? p.scheme, p.id === pick, async () => {
          if (p.id === pick) return;
          await post("ui.set", { key: `ui.palette.${look.id}.${p.scheme}`, value: p.id });
          if (appearance !== p.scheme) post("ui.set", { key: "ui.appearance", value: p.scheme });
        }))));
  }

  // ---- All settings ----
  function renderAll() {
    if (!sec?.loaded || !sec.all) { clear(content); return; }
    const col = (title, sections) => h("div", { class: "st-col" }, h("h2", { class: "st-colhead" }, title),
      sections.map((s, i) => h("section", { class: "st-card st-ro", data: { group: `${title}-${i}` }, "aria-label": s.title },
        h("h3", { class: "st-card-title" }, icon(s.icon, 13), h("span", {}, s.title), s.note ? h("small", {}, s.note) : null),
        h("dl", { class: "st-dl" }, s.rows.map(([k, v]) => [h("dt", {}, k), h("dd", { class: String(v).includes(" ") ? null : "mono" }, v)])))));
    fill(content, h("div", { class: "st-cols" }, col(sec.all.leftTitle, sec.all.left), col(sec.all.rightTitle, sec.all.right)));
  }

  // Settings has no keys of its own, as today: Tab walks the controls, Return saves a number.
  const paneKeys = {};

  return {
    el,
    setData(next) {
      if ("copy" in next) copy = next.copy;
      if ("prefs" in next) prefs = next.prefs;
      if ("theme" in next) look = next.theme;
      if ("settings" in next) sec = next.settings;
      if (!el.hidden && sec && !sec.loaded && !sec.error && !asked) { asked = true; post("settings.load"); }
      if (sec?.loaded) asked = false;
      render();
    },
    show() {
      el.hidden = false; setShown("settings", true); keys.setPaneKeys(paneKeys);
      // The report is read when Settings first opens, as today's pane does on appear.
      if (sec && !sec.loaded && !sec.error && !asked) { asked = true; post("settings.load"); }
      // The daily run and the command line change these too, so each opening reads them again.
      else if (sec?.loaded) post("settings.load");
      if (stale) render();
    },
    hide() { el.hidden = true; if (!sec?.loaded) stale = true; setShown("settings", false); clearTimeout(waitTimer); api.hover(""); },
    capture: () => ({ terms: hdr.isOpen(), scroll: scroll.scrollTop }),
    restore(s) {
      if (!s) return;
      if (s.terms) hdr.update({ open: true });
      render();
      if (s.scroll) scroll.scrollTop = s.scroll;
    },
    applyScope: () => { scroll.scrollTop = 0; return "settings"; },
    selected: () => null,
    api: {
      state: () => ({
        tab: tab(), loaded: !!sec?.loaded, busy: sec?.busy ?? null, error: sec?.error ?? null, revision: sec?.revision ?? null,
        rows: [...el.querySelectorAll(".st-row[data-key]")].map((r) => {
          const c = r.querySelector("select, input, .st-switch");
          return { key: r.dataset.key, kind: r.dataset.kind, enabled: !!c && !c.disabled,
            value: c?.tagName === "BUTTON" ? c.getAttribute("aria-checked") === "true" : c?.value ?? null,
            reason: r.querySelector(".st-control")?.title || null };
        }),
        looks: [...el.querySelectorAll("[data-theme]")].map((b) => ({ id: b.dataset.theme, enabled: !b.disabled, checked: b.getAttribute("aria-checked") === "true", text: b.textContent })),
        palettes: [...el.querySelectorAll("[data-palette]")].map((b) => ({ id: b.dataset.palette, checked: b.getAttribute("aria-checked") === "true" })),
        dock: el.querySelector('.st-switch[data-key="appSwitcher"]')?.getAttribute("aria-checked") === "true",
        columns: [...el.querySelectorAll(".st-col")].map((c) => c.querySelectorAll(".st-card").length),
      }),
      openTerms: (on) => hdr.update({ open: on }),
      field: (key) => fields.get(key) ?? null,
      /** Draws a section Swift would send (a drive's busy or failed state) without taking its place in the store. */
      demo: (s) => { sec = s; render(); },
    },
    destroy() { clearTimeout(waitTimer); el.remove(); },
  };
}
