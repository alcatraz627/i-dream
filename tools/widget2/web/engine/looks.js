// The looks the dashboard can wear. Librarium is built; star atlas, survey
// and culture are coming, and Settings names them as not yet available
// rather than hiding them. A look's palettes are token sets for one scheme
// each; which one shows is the owner's pick per scheme, else the first.

export const THEMES = [
  { id: "librarium", name: "Librarium", built: true, load: () => import("../themes/librarium/theme.js") },
  { id: "atlas", name: "Star atlas", built: false },
  { id: "survey", name: "Survey", built: false },
  { id: "culture", name: "Culture", built: false },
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
