import { flowHero } from "./flow-hero.js";
import { cycleTrack } from "./cycle-track.js";
import { chain } from "./chain.js";
import { flair } from "./flair.js";
import { patterns } from "./patterns.js";

export default {
  id: "culture",
  name: "Culture",
  palettes: [
    { id: "dark-field", name: "Dark Field", scheme: "dark", css: "palettes/dark-field.css" },
    { id: "bright-field", name: "Bright Field", scheme: "light", css: "palettes/bright-field.css" },
  ],
  skin: "skin.css",
  legend: { flow: { produced: "productive cycle", idle: "idle", reader: "reader run" } },
  flowHero,
  cycleTrack,
  chain,
  flair,
  patterns,
};
