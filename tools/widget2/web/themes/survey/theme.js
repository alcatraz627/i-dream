import { flowHero } from "./flow-hero.js";
import { cycleTrack } from "./cycle-track.js";
import { chain } from "./chain.js";
import { patterns } from "./patterns.js";

export default {
  id: "survey",
  name: "Survey",
  palettes: [
    { id: "night-survey", name: "Night Survey", scheme: "dark", css: "palettes/night-survey.css" },
    { id: "printed-sheet", name: "Printed Sheet", scheme: "light", css: "palettes/printed-sheet.css" },
  ],
  skin: "skin.css",
  legend: { flow: { produced: "productive cycle", idle: "idle", reader: "reader run" } },
  flowHero,
  cycleTrack,
  chain,
  patterns,
};
