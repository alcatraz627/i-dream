// Do fixes work: how often a mistake came up less after its fix, against
// mistakes that had none. Mistakes fade on their own, so only the gap between
// the two bars says a fix did something. Beside it, how many mistakes were
// recorded each week, because the weekly moves below ride on that.

import { h } from "../dom.js";

function bar(label, [n, of], tone) {
  return h("div", { class: "fx-row" }, h("span", { class: "fx-label" }, label),
    h("span", { class: "fx-bar", role: "img", "aria-label": `${label}: ${n} of ${of}` }, h("i", { class: tone, style: { width: `${of ? (n / of) * 100 : 0}%` } })),
    h("span", { class: "fx-n" }, of ? `${n} of ${of}` : "none yet"));
}

export function effectMeter(effect, weeks) {
  const hi = Math.max(1, ...(weeks ?? []).map((w) => w.count));
  return h("div", { class: "fx", data: { id: "effect-meter" } },
    h("div", { class: "fx-main" },
      h("div", { class: "fx-head" }, h("b", { class: ["fx-word", `tone-${effect.sev}`] }, effect.word), h("span", {}, "mistakes that came up less")),
      bar("With a fix", effect.fixed, "with"),
      bar("Without one", effect.unfixed, "without")),
    weeks?.length ? h("div", { class: "fx-weeks" },
      h("div", { class: "fx-head" }, h("b", {}, "Mistakes recorded"), h("span", {}, "a week")),
      h("div", { class: "fx-cols" }, weeks.map((w, i) => h("span", { class: ["fx-col", i === weeks.length - 1 && "last"], title: `${w.week}: ${w.count}` },
        h("em", {}, String(w.count)), h("i", { style: { height: `${Math.max(1, (w.count / hi) * 26)}px` } }))))) : null);
}
