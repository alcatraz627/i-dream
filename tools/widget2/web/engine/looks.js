// Settings shows built and upcoming looks. Each look supplies palettes for
// the owner's chosen scheme, with its first palette as the default.

export const THEMES = [
  { id: "librarium", name: "Librarium", built: true, load: () => import("../themes/librarium/theme.js") },
  { id: "star-atlas", name: "Star atlas", built: true, load: () => import("../themes/star-atlas/theme.js") },
  { id: "survey", name: "Survey", built: true, load: () => import("../themes/survey/theme.js") },
  { id: "culture", name: "Culture", built: true, load: () => import("../themes/culture/theme.js") },
];

/** The built look a stored id names, or the first built one. */
export const themeFor = (id) => THEMES.find((t) => t.id === id && t.built) ?? THEMES.find((t) => t.built);

/** The palette a look shows in a scheme: the owner's pick for that scheme when the look has it, else its first. */
export function paletteFor(theme, scheme, picks) {
  const own = theme.palettes.filter((p) => p.scheme === scheme);
  return own.find((p) => p.id === picks?.[scheme]) ?? own[0] ?? theme.palettes[0];
}

/** Where a palette's stylesheet is: inside its look, or at its own path (a test palette). */
export const paletteHref = (theme, p) => p.href ?? `themes/${theme.id}/${p.css}`;
