// Librarium: the dashboard as a library after hours. Night is lamps on
// walnut; day is paper and iron-gall ink. This module names the look's
// palettes, fonts and legend words, and hands the engine the parts it draws.

import { flowHero } from "./flow-hero.js";
import { cycleTrack } from "./cycle-track.js";
import { chain } from "./chain.js";
import { flair } from "./flair.js";
import { patterns } from "./patterns.js";

export default {
  id: "librarium",
  name: "Librarium",
  palettes: [
    { id: "night", name: "Night", scheme: "dark", css: "palettes/night.css" },
    { id: "day", name: "Day", scheme: "light", css: "palettes/day.css" },
  ],
  fonts: ["fonts/eb-garamond-latin-400-normal.woff2", "fonts/ibm-plex-mono.woff2"],
  skin: "skin.css",
  legend: {
    flow: { produced: "inked stamp: a cycle that produced", idle: "faint stamp: idle", reader: "double-ruled stamp: a reader run" },
  },
  flowHero,
  cycleTrack,
  chain,
  flair,
  patterns,
};
