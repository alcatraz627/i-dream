// The spike page: loads the bundled font, fetches one data section, talks to
// Swift over the reply bridge, and records every result in window.__spike for
// the probe to read.
import { SPIKE } from "./dep.js";

const s = (window.__spike = {
  module: SPIKE,
  inlineRan: window.__inlineRan === true,
  cspViolations: [],
  errors: [],
});

document.addEventListener("securitypolicyviolation", (e) => {
  s.cspViolations.push(`${e.violatedDirective} ${e.blockedURI}`);
});

const bridge = (action, args) => window.webkit.messageHandlers.idream.postMessage({ action, args });

async function fontCheck() {
  await document.fonts.ready;
  // check() alone also answers true when no face of that family exists, so the
  // face's own status is read too.
  s.fontCheck = document.fonts.check("12px 'IBM Plex Mono'");
  s.fontFaces = [];
  document.fonts.forEach((f) => s.fontFaces.push(`${f.family}:${f.status}`));
  s.fontLoaded = s.fontFaces.some((f) => /IBM Plex Mono.*:loaded/.test(f));
}

// An iframe under the page's CSP (frame-src falls back to 'none') must not load.
function frameUnderCSP() {
  return new Promise((resolve) => {
    const f = document.createElement("iframe");
    f.src = "sub.html";
    f.style.display = "none";
    document.body.appendChild(f);
    setTimeout(() => {
      s.mainPageFrameRan = window.__subRan === true;
      f.remove();
      resolve();
    }, 600);
  });
}

async function main() {
  const t0 = performance.now();
  try {
    await fontCheck();
    const r = await fetch("data/meta.json?seq=1");
    s.firstFetchStatus = r.status;
    if (!r.ok) {
      await bridge("loadFailed", { status: r.status });
      return;
    }
    s.meta = await r.text();
    document.getElementById("meta").textContent = s.meta;
    const firstData = performance.now();
    s.manifest = await bridge("manifest");
    s.unknown = await bridge("nope");
    await frameUnderCSP();
    await bridge("ready", { t0, firstData });
    s.done = true;
  } catch (e) {
    s.errors.push(String(e));
  }
}

main();
