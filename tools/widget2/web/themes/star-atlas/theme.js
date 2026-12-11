import { cycleTrack } from "../librarium/cycle-track.js";
import { flowHero } from "./flow-hero.js";
import { chain } from "./chain.js";
import { flair } from "./flair.js";
import { patterns } from "./patterns.js";

export default {
  id: "star-atlas",
  name: "Star atlas",
  palettes: [
    { id: "night", name: "Night", scheme: "dark", css: "palettes/night.css" },
    { id: "dawn", name: "Dawn", scheme: "light", css: "palettes/dawn.css" },
  ],
  skin: "skin.css",
  legend: {
    flow: { produced: "filled star: productive cycle", idle: "faint star: idle", reader: "ring: reader run" },
  },
  flowHero,
  cycleTrack,
  chain,
  flair,
  patterns,
};
