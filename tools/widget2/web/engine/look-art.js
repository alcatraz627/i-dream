// Each look's small scene, dark and light, from its own folder. The drawing is
// put in the page as markup, so base.css can move one part of it on hover.

const held = new Map();

/** A fresh copy of a look's scene as an SVG element; null when its file does not load. */
export function art(id, scheme) {
  const url = `themes/${id}/thumb-${scheme === "light" ? "light" : "dark"}.svg`;
  if (!held.has(url)) {
    held.set(url, fetch(url).then((r) => (r.ok ? r.text() : "")).catch(() => "").then((text) => {
      if (!text) held.delete(url);
      const t = document.createElement("template");
      t.innerHTML = text;
      const svg = t.content.firstElementChild;
      svg?.setAttribute("aria-hidden", "true");
      return svg;
    }));
  }
  return held.get(url).then((svg) => svg?.cloneNode(true) ?? null);
}
