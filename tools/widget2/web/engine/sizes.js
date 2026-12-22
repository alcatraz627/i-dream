// The five text sizes. Text takes a step of 1.125; everything around it takes a
// smaller one, so a larger size reads larger without its headings, icons and
// margins taking over the window. `UIScale` in Sources/Kit.swift holds the same rule.

const STEP = 1.125;
/** How much of a text step each part takes. */
const SHARE = { text: 1, icon: 0.8, display: 0.75, space: 0.6 };

export const SIZES = [
  { id: "XS", name: "Smallest", n: -1, letter: 9 },
  { id: "S", name: "Small", n: 0, letter: 11 },
  { id: "M", name: "Medium", n: 1, letter: 13 },
  { id: "L", name: "Large", n: 2, letter: 15.5 },
  { id: "XL", name: "Largest", n: 3, letter: 18 },
];
export const DEFAULT = "M";

const by = (part, n) => STEP ** (n * SHARE[part]);

/**
 * A size as the page's tokens. The window's zoom carries spacing and charts;
 * type and icons are set against it, so each ends at its own share of the step.
 */
export function tokens(id) {
  const { n } = SIZES.find((s) => s.id === id) ?? SIZES.find((s) => s.id === DEFAULT);
  const space = by("space", n), against = (part) => (by(part, n) / space).toFixed(4);
  return { "--k": space.toFixed(4), "--t": against("text"), "--td": against("display"), "--ti": against("icon") };
}
