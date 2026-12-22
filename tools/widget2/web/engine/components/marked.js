// A search's words, marked in the text they matched.

import { h } from "../dom.js";

const wordsOf = (query) => String(query ?? "").trim().split(/\s+/).filter(Boolean);

/** The text with every typed word marked where it matched. */
export function marked(text, query) {
  // A longer word goes first, so "reviewer" is not cut short by "review".
  const words = wordsOf(query).map((w) => w.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")).sort((a, b) => b.length - a.length);
  if (!words.length || !text) return text;
  return text.split(new RegExp(`(${words.join("|")})`, "gi")).map((part, i) => (i % 2 ? h("mark", {}, part) : part));
}

/** The part of a long text around its first match, cut between words. */
export function around(text, query, room = 70) {
  const low = text.toLowerCase();
  const at = Math.min(...wordsOf(query).map((w) => low.indexOf(w.toLowerCase())).filter((i) => i >= 0));
  if (!isFinite(at) || text.length <= room * 2) return text;
  const from = at > room ? text.indexOf(" ", at - room) + 1 : 0;
  const end = at + room < text.length ? text.lastIndexOf(" ", at + room) : text.length;
  return `${from ? "…" : ""}${text.slice(from > at ? at : from, end <= at ? text.length : end)}${end > at && end < text.length ? "…" : ""}`;
}
