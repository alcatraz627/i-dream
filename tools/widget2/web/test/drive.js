// The Flow journey, driven with real key and pointer events. Runs in both
// lanes: in the browser from #drive=flow, and in the app's WebKit lane
// through callAsyncJavaScript, where `dry` keeps navigation from switching
// the window to a native pane mid-drive. Returns PASS, FAIL and NOTE lines.

window.__drive = async function (name, expected, opts = {}) {
  const out = [];
  // opts.names collects each check's verdict and name without its detail, so two runs of a drive can be compared.
  const ok = (c, n, d = "") => { out.push(`${c ? "PASS" : "FAIL"} ${n}${d ? `: ${d}` : ""}`); opts.names?.push(`${c ? "PASS" : "FAIL"} ${n}`); };
  const A = window.app;
  const F = A.flow;
  if (opts.dry) A.setDry(true);
  const wait = (ms) => new Promise((r) => setTimeout(r, ms));
  const key = (k, target) => (target || document.activeElement || document.body)
    .dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true, cancelable: true }));
  const mark = () => A.actions.length;
  const since = (n) => A.actions.slice(n);
  // Waits for something the page does after an answer from Swift, which a busy machine delays.
  const until = async (f, ms = 3000) => { for (const t = performance.now(); !f() && performance.now() - t < ms;) await wait(20); };
  const native = (n) => since(n).find((a) => a.action === "nav.native");
  const heads = () => F.state().headlines.map(Number);
  const ptr = (type, el, x, y) => el.dispatchEvent(new PointerEvent(type, { bubbles: true, clientX: x, clientY: y, button: 0, buttons: type === "pointerup" ? 0 : 1, pointerId: 1, isPrimary: true }));

  if (name === "bootthrow") {
    const lf = A.actions.filter((a) => a.action === "loadFailed");
    ok(lf.length === 1 && !A.ready && /restore broke/.test(lf[0].args?.why ?? ""), "an exception while the page starts is reported to Swift as loadFailed, with its message", JSON.stringify(lf));
    return out;
  }
  if (name === "layout") {
    await wait(300);
    const w = (q) => { const e = document.querySelector(q); if (!e) return `${q} none`; const r = e.getBoundingClientRect(); return `${q} ${Math.round(r.width)} (scroll ${e.scrollWidth}, client ${e.clientWidth})`; };
    const kids = [...document.querySelector(".side").children].map((c) => `${c.className || c.tagName}:${Math.round(c.getBoundingClientRect().width)}/${c.scrollWidth}`);
    return [".app", ".side", ".main", ".pane-scroll", ".flow-body", ".ledger", ".cols"].map((q) => `NOTE ${w(q)}`).concat([`NOTE side kids ${kids.join(" ")}`, `NOTE innerWidth ${innerWidth}`]);
  }
  if (name === "patterns") {
    try { await drivePatterns(); } catch (e) { out.push(`FAIL drive threw: ${e && e.stack || e}`); }
    if (opts.dry) A.setDry(false);
    return out;
  }
  if (name === "ledger") {
    try { await driveLedger(); } catch (e) { out.push(`FAIL drive threw: ${e && e.stack || e}`); }
    if (opts.dry) A.setDry(false);
    return out;
  }
  if (name === "reader" || name === "landing") {
    try { await (name === "reader" ? driveReader() : driveLanding()); } catch (e) { out.push(`FAIL drive threw: ${e && e.stack || e}`); }
    if (opts.dry) A.setDry(false);
    return out;
  }
  if (name === "search" || name === "changes") {
    try { await (name === "search" ? driveSearch() : driveChanges()); } catch (e) { out.push(`FAIL drive threw: ${e && e.stack || e}`); }
    A.searchOverlay?.close();
    if (opts.dry) A.setDry(false);
    return out;
  }
  if (name === "switch") {
    try { await driveSwitch(); } catch (e) { out.push(`FAIL drive threw: ${e && e.stack || e}`); }
    if (opts.dry) A.setDry(false);
    return out;
  }
  if (name === "switchshown" || name === "chainempty") {
    try { await (name === "switchshown" ? driveSwitchShown() : driveChainEmpty()); } catch (e) { out.push(`FAIL drive threw: ${e && e.stack || e}`); }
    if (opts.dry) A.setDry(false);
    return out;
  }
  if (name === "camera") {
    try { await driveCamera(); } catch (e) { out.push(`FAIL drive threw: ${e && e.stack || e}`); }
    return out;
  }
  if (name === "controls") {
    try { await driveControls(); } catch (e) { out.push(`FAIL drive threw: ${e && e.stack || e}`); }
    if (opts.dry) A.setDry(false);
    return out;
  }
  if (name === "settings") {
    try { await driveSettings(); } catch (e) { out.push(`FAIL drive threw: ${e && e.stack || e}`); }
    if (opts.dry) A.setDry(false);
    return out;
  }
  if (name === "lists") {
    try { await driveLists(); } catch (e) { out.push(`FAIL drive threw: ${e && e.stack || e}`); }
    if (opts.dry) A.setDry(false);
    return out;
  }
  if (name !== "flow") return [`FAIL unknown drive ${name}`];

  function same(a, b) { return JSON.stringify(a) === JSON.stringify(b); }
  function sortObj(o) { return Object.fromEntries(Object.entries(o).sort()); }

  /** Today's key map (Probe.swift's): j j k return esc / f, each one moves something. */
  function keyMap(P, paneName, fieldId) {
    document.body.focus();
    let moved = false;
    // ↓ then ↑ ends where j then k does.
    const step = (a, b) => { key(a, document.body); const x = JSON.stringify(P.state()); key(b, document.body); return x + JSON.stringify(P.state()); };
    key("j", document.body); key("k", document.body);
    const letters = step("j", "k"), arrows = step("ArrowDown", "ArrowUp");
    ok(letters === arrows, `the arrows move the list on ${paneName} as j and k do`);
    // The third row opened and closed: the next arrow goes on to the fourth.
    P.clear?.(); document.body.focus();
    if ((P.state().rows?.length ?? 0) > 3 && "cursorId" in P.state()) {
      for (let i = 0; i < 40; i++) key("ArrowUp", document.body);
      const ids = [P.state().cursorId];
      for (let i = 0; i < 3; i++) { key("ArrowDown", document.body); ids.push(P.state().cursorId); }
      key("ArrowUp", document.body);
      key("Enter", document.body); key("Escape", document.body); key("ArrowDown", document.body);
      ok(new Set(ids).size === 4 && P.state().cursorId === ids[3], `the third row on ${paneName} opened and closed, then down: the fourth is selected`, `${ids.indexOf(P.state().cursorId) + 1}`);
    } else out.push(`NOTE ${paneName} says no cursor row: opening and closing the third row not exercised`);
    P.clear?.();
    for (const k of ["j", "j", "k", "Enter", "Escape", "/", "f"]) {
      // The active element goes under its own key: Landing's state has a "focus" (its open row).
      const before = JSON.stringify({ ...P.state(), activeId: document.activeElement?.id ?? "" });
      key(k, k === "f" ? document.body : document.activeElement || document.body);
      const after = JSON.stringify({ ...P.state(), activeId: document.activeElement?.id ?? "" });
      const changed = before !== after;
      const atEnd = k === "j" && moved && !changed;
      if (k === "j" && changed) moved = true;
      ok(changed || atEnd, `key ${k === "Enter" ? "return" : k === "Escape" ? "esc" : k} on ${paneName}`, changed ? "" : "nothing changed");
      if (k === "/") { ok(document.activeElement?.id === fieldId, `/ focuses the ${paneName} search`); document.activeElement.blur(); }
    }
    // From the search box: down twice, then return opens the row the arrows are on.
    P.clear?.(); document.body.focus(); key("/", document.body);
    const box = document.activeElement;
    if (box?.id === fieldId && (P.state().rows?.length ?? 0) > 1 && "cursorId" in P.state()) {
      const opened = (s) => JSON.stringify([s.sel, s.expanded, s.focus]);
      key("ArrowDown", box); key("ArrowDown", box);
      const a = P.state(); key("Enter", box); const b = P.state();
      ok(opened(a) !== opened(b) && opened(b).includes(a.cursorId) && b.cursorId === a.cursorId, `down, down, return in the ${paneName} search opens the second row`, `${a.cursorId}: ${opened(b)}`);
      P.clear?.(); box.blur();
    }
  }

  /** Deep-sorted JSON, so two objects compare equal whatever order their keys came in (the WebKit lane hands Swift dictionaries over). */
  function canon(o) {
    const sort = (v) => (Array.isArray(v) ? v.map(sort) : v && typeof v === "object" ? Object.fromEntries(Object.keys(v).sort().map((k) => [k, sort(v[k])])) : v);
    return JSON.stringify(sort(o));
  }
  function mb(b) { return b == null ? "n/a" : `${(b / 1048576).toFixed(1)} MB`; }

  async function driveSearch() {
    const S = A.searchOverlay, Q = A.search;
    A.command("pane:flow");
    await wait(20);
    // The index's cost, read in this page: transfer, parse, first search, and the JS heap where the browser says it.
    const heap = () => (performance.memory ? performance.memory.usedJSHeapSize : null);
    if (window.gc) window.gc();
    const h0 = heap();
    ok(!Q.index(), "the page holds no index before search opens");
    S.open({ keepQuery: false });
    const t0 = performance.now();
    const idx = await Q.ready(20000);
    const tReady = Math.round(performance.now() - t0);
    ok(!!idx, "the index loads when search opens", `${tReady} ms to a searchable index`);
    if (!idx) return;
    const hLoaded = heap();
    if (window.gc) window.gc();
    const h1 = heap();
    Q.setQuery("claim");
    out.push(`NOTE index: ${JSON.stringify(A.stats.index)}; JS heap before ${mb(h0)}, just after load ${mb(hLoaded)}, after GC ${mb(h1)}`);

    // Groups, totals, shown items and where each lives equal Swift's for twelve queries, read from the drawn panel.
    for (const x of expected.searchStates || []) {
      Q.setQuery(x.query);
      const got = [...document.querySelectorAll(".so-group")].map((g) => ({ kind: g.dataset.kind, total: +g.dataset.total, uids: [...g.querySelectorAll(".so-row")].map((r) => r.dataset.uid) }));
      const want = x.groups.map((g) => ({ kind: g.kind, total: g.total, uids: g.uids }));
      const badHome = x.groups.flatMap((g) => g.uids.filter((u, i) => canon(Q.home(u)) !== canon(g.homes[i])));
      const note = document.querySelector(".so-note")?.textContent ?? "";
      const noteOk = x.flat > 0 ? note.startsWith(`1 of ${x.flat} · `) : note.endsWith(" items");
      ok(canon(got) === canon(want) && !badHome.length && noteOk, `groups, totals and homes equal Swift's for "${x.query}"`,
        `${got.map((g) => `${g.kind} ${g.total}`).join(", ") || "none"}; want ${want.map((g) => `${g.kind} ${g.total}`).join(", ") || "none"}${badHome.length ? `; homes differ for ${badHome.slice(0, 3)}` : ""}; note "${note}"`);
    }
    if (!(expected.searchStates || []).length) out.push("FAIL no searchStates in the fixture");
    // An exact name is the first result, selected and marked, whatever its kind: the item is taken from a kind that is drawn late.
    const named = idx.entries.find((e) => e.kind === "source" && !idx.entries.some((x) => x.kind !== "source" && (x.id === e.id || x.titleLow === e.id)));
    if (named) {
      Q.setQuery(named.id);
      const top = document.querySelector(".so-row");
      ok(top?.dataset.uid === named.uid && top.classList.contains("sel") && !!top.querySelector("mark"), "an exact name is the first result, selected and marked", `${named.uid}: ${top?.dataset.uid}`);
    } else out.push("NOTE no source id is its own: the exact-name order not exercised");
    const rs = expected.resolveStates || [];
    const badResolve = rs.filter((x) => Q.resolve(x.id) !== x.resolves || Q.first(x.id) !== x.first);
    ok(rs.length > 0 && !badResolve.length, `ids resolve as Swift resolves them (${rs.length} ids, shared across kinds and linked)`, badResolve.slice(0, 3).map((x) => `${x.id}: ${Q.resolve(x.id)} want ${x.resolves}`).join("; "));

    // With the field focused, ↑ ↓ move the selection and pane keys stay still underneath.
    Q.setQuery("claim");
    const inp = document.getElementById("so-q");
    inp.focus();
    key("ArrowDown", inp); key("ArrowDown", inp); const s1 = Q.state().selected;
    key("ArrowUp", inp); const s2 = Q.state().selected;
    ok(document.activeElement === inp && s1 === 2 && s2 === 1 && document.querySelector(".so-row.sel")?.dataset.i === "1", "↓ ↓ ↑ move the selection with the field focused", `${s1}, ${s2}`);
    const fb = JSON.stringify(F.state());
    key("j", inp); key("k", inp); key("f", document.body);
    ok(JSON.stringify(F.state()) === fb && Q.state().open, "j, k and f with search open leave the pane underneath alone");

    // Return on a result a page pane carries: the search closes and the pane opens on it.
    const drawn = A.store.get("patterns")?.nodes?.[0]?.id;
    if (drawn) {
      Q.setQuery(drawn); Q.select(0);
      key("Enter", inp);
      await wait(20);
      ok(!Q.state().open && A.pane() === "patterns" && A.lastDive?.selected === drawn && A.lastDive?.visible, "return on a drawn pattern closes the search and opens it in Patterns", JSON.stringify(A.lastDive));
    }
    // Return on an item no pane carries: the card; a link in it follows on; esc steps back along them, then closes.
    // The item: one no pane carries whose links name another such item, so the trail can be walked; else any association.
    const byUid = new Map(idx.entries.map((e) => [e.uid, e]));
    const cardOnly = (e) => !!e && !Q.homeOf(e);
    const assoc = idx.entries.find((e) => cardOnly(e) && (e.related ?? []).some((id) => cardOnly(byUid.get(Q.resolve(id)))))
      ?? idx.entries.find((e) => e.kind === "association");
    out.push(`NOTE card item: ${assoc?.uid ?? "none"}`);
    if (assoc) {
      A.command("pane:flow"); await wait(10);
      S.open({ keepQuery: false }); Q.setQuery(assoc.id);
      const row = document.querySelector(`.so-row[data-uid="${CSS.escape(assoc.uid)}"]`);
      Q.select(+row?.dataset.i);
      key("Enter", document.getElementById("so-q"));
      const card = document.querySelector(".dcard");
      ok(Q.state().detail === assoc.uid && Q.state().open && card?.querySelector(".dc-title")?.textContent === assoc.title.replace(/\s*—\s*/g, ", ") && A.pane() === "flow",
        "return on an item no pane carries opens its card over the pane", assoc.uid);
      const links = [...(card?.querySelectorAll(".dc-link") ?? [])];
      ok(links.length === Math.min(24, (assoc.related ?? []).length) && (assoc.related.length <= 24 || !!card.querySelector(".dc-more")), "the card lists what it points at, 24 at most, with the rest counted", `${links.length} of ${(assoc.related ?? []).length}`);
      let n = mark();
      card?.querySelector('[data-act="oic-copy"]')?.click();
      await until(() => since(n).some((a) => a.action === "copy"));
      ok(since(n).some((a) => a.action === "openInClaude" && a.args.kind === assoc.kind && a.args.id === assoc.id), "the card's Open in Claude asks Swift for the item's command");
      n = mark();
      card?.querySelector(".idchip-open")?.click();
      ok(since(n).some((a) => a.action === "openId" && a.args.id === assoc.id), "the card's id chip sends openId");
      const nohome = links.find((l) => cardOnly(byUid.get(Q.resolve(l.dataset.ref))));
      // Today's index may hold no such link: then a second card-only item stands in, followed through the call a link's click makes.
      const other = nohome ? null : idx.entries.find((e) => cardOnly(e) && e.uid !== assoc.uid && Q.resolve(e.id) === e.uid);
      if (nohome || other) {
        if (nohome) nohome.click(); else { Q.followId(other.id); out.push(`NOTE card trail: stand-in link to ${other.uid}`); }
        const t1 = Q.state();
        key("Escape", document.getElementById("so-q")); const t2 = Q.state();
        key("Escape", document.getElementById("so-q")); const t3 = Q.state();
        key("Escape", document.getElementById("so-q")); const tc = Q.state();
        key("Escape", document.getElementById("so-q")); const t4 = Q.state();
        ok(t1.trail.length === 1 && t1.detail !== assoc.uid && t2.detail === assoc.uid && t3.detail === null && t3.open && t3.query && tc.open && tc.query === "" && !t4.open,
          "a link to another card follows on; esc steps back to the first card, to the results, clears the search, then closes", `${t1.detail} -> ${t2.detail} -> ${t3.detail} -> open ${t4.open}`);
      } else out.push("NOTE no link in the card names another item without a pane: the card trail not exercised");
      // ⌘[ steps out of a card first: with a query behind it, to the results; a card opened from a chip, closed.
      S.open({ keepQuery: false }); Q.setQuery(assoc.id); Q.select(+document.querySelector(`.so-row[data-uid="${CSS.escape(assoc.uid)}"]`)?.dataset.i);
      key("Enter", document.getElementById("so-q"));
      A.command("back"); const b1 = Q.state();
      S.showCard(assoc.kind, assoc.id);
      A.command("back"); const b2 = Q.state();
      ok(b1.open && b1.detail === null && b1.query === assoc.id && !b2.open && A.pane() === "flow",
        "⌘[ steps out of a card first: back to the results, or closed when the card came from a chip; the pane stays", JSON.stringify([b1.open, b1.detail, b2.open, A.pane()]));
    } else out.push("NOTE no association in the index: the card not exercised");

    // Clicking the dimmed area closes the search; clicking the panel does not.
    S.open({ keepQuery: false });
    document.querySelector(".so-head").click();
    const stays = Q.state().open;
    document.querySelector(".so-scrim").click();
    ok(stays && !Q.state().open, "clicking the dimmed area closes the search; clicking the panel does not");
    // The sidebar's search button and ⌘K open it; ⌘K again closes it.
    document.querySelector(".side-search")?.click();
    const bySide = Q.state().open;
    A.command("toggleSearch"); const k1 = Q.state().open;
    A.command("toggleSearch"); const k2 = Q.state().open;
    ok(bySide && !k1 && k2, "the sidebar's search button opens it; ⌘K toggles it");

    // Typing is kept as the last search; clearing forgets it.
    let n = mark();
    const field = document.getElementById("so-q");
    field.value = "hook"; field.dispatchEvent(new Event("input", { bubbles: true }));
    await wait(350);
    ok(since(n).some((a) => a.action === "ui.set" && a.args.key === "ui.search" && a.args.value === "hook"), "typing keeps the query as the last search (ui.search)");
    n = mark();
    document.querySelector(".so-clear").click();
    await wait(350);
    ok(Q.state().query === "" && since(n).some((a) => a.action === "ui.set" && a.args.key === "ui.search" && a.args.value === ""), "the clear button empties the field and forgets the last search");

    // ⌘G and ⇧⌘G step through the last search's results without the panel.
    Q.setQuery("claim"); S.close();
    A.command("next"); await wait(30); const g1 = Q.state().selected;
    A.command("next"); await wait(30); const g2 = Q.state().selected;
    A.command("previous"); await wait(30); const g3 = Q.state().selected;
    const nClaim = (expected.searchStates || []).find((x) => x.query === "claim")?.flat ?? 0;
    ok(nClaim >= 3 && g1 === 1 && g2 === 2 && g3 === 1, `⌘G steps 1, 2, then ⇧⌘G back to 1 of ${nClaim}`, `${g1}, ${g2}, ${g3}`);
    S.close();

    // ⌘[ walks back across the page's panes.
    A.command("pane:flow"); A.command("pane:ledger"); A.command("pane:reader");
    A.command("back"); const p1 = A.pane();
    A.command("back"); const p2 = A.pane();
    ok(p1 === "ledger" && p2 === "flow", "⌘[ steps back across the page's panes: Reader, Ledger, Flow", `${p1}, ${p2}`);
    // ⌘] walks forward again, until a new jump forgets the way.
    A.command("forward"); const f1 = A.pane();
    A.command("forward"); A.command("forward"); const f2 = A.pane();
    A.command("back"); A.command("pane:landing"); A.command("forward"); const f3 = A.pane();
    ok(f1 === "ledger" && f2 === "reader" && f3 === "landing", "⌘] steps forward to Ledger, then Reader, and stops; a new jump forgets it", `${f1}, ${f2}, ${f3}`);

    // ⌘/ lists the pane's keys and closes on a second press; ⌘F goes to the pane's own search; the size keys change the text off the map.
    A.command("keys");
    const sheet = document.querySelector("dialog.keysheet"), listed = sheet?.textContent ?? "";
    const up = !!sheet?.open; A.command("keys");
    ok(up && !sheet.open && ["⌘]", "⌘,", "⌘/", "↑"].every((k) => listed.includes(k)), "⌘/ shows the keys, and again closes them");
    A.command("find");
    ok(document.activeElement?.id === "ln-q" && !Q.state().open, "⌘F puts the keyboard in the pane's search", document.activeElement?.id);
    document.activeElement.blur();

    // The sidebar's foot: the same five sizes, a look by its picture, dark or light.
    const foot = (k, v) => document.querySelector(`.side-foot [data-pref="${k}"]${v ? `[data-value="${v}"]` : ""}`);
    const count = (k) => document.querySelectorAll(`.side-foot [data-pref="${k}"]`).length;
    await wait(200);
    ok(count("ui.theme") === 4 && document.querySelectorAll(".side-foot .look-art svg").length === 4 && count("ui.scale") === 5 && count("ui.appearance") === 3,
      "the foot has a picture for each look, five sizes, and light, dark or system");
    // Text size keeps the row being read where it was on the screen.
    const lscroll = document.querySelector(".pane-landing .pane-scroll"), was = A.store.get("prefs")?.scale ?? "M";
    const rowsNow = [...lscroll.querySelectorAll("[data-id]")], reading = rowsNow[rowsNow.length >> 1];
    reading.scrollIntoView({ block: "start" });
    const place = () => { const b = lscroll.getBoundingClientRect(), r = lscroll.querySelector(`[data-id="${CSS.escape(reading.dataset.id)}"]`)?.getBoundingClientRect(); return r ? (r.top - b.top) / b.height : NaN; };
    const seenAt = place(), other = was === "XL" ? "S" : "XL";
    foot("ui.scale", other).click(); await wait(300);
    ok(lscroll.scrollTop > 0 && Math.abs(place() - seenAt) < 0.1, "a new text size keeps the row being read on screen", `${seenAt.toFixed(2)} -> ${place().toFixed(2)}`);
    foot("ui.scale", was).click(); await wait(200);
    // Typing in the search saves the query, which sends the page fresh data; what is behind the search stays put.
    const behind = place();
    A.command("search");
    const typed = document.getElementById("so-q");
    typed.value = "memory"; typed.dispatchEvent(new Event("input", { bubbles: true })); await wait(500);
    ok(lscroll.scrollTop > 0 && Math.abs(place() - behind) < 0.01, "typing in the search leaves the page behind it in place", `${behind.toFixed(2)} -> ${place().toFixed(2)}`);
    A.command("pane:ledger"); await wait(60); A.command("back"); await wait(60);
    ok(A.pane() === "landing" && Math.abs(place() - behind) < 0.01, "Back returns to the row that was being read", `${behind.toFixed(2)} -> ${place().toFixed(2)}`);
    // The dice never lands on the look already worn.
    const theme0 = document.querySelector('.side-foot [data-pref="ui.theme"].on')?.dataset.value;
    const rolled = mark(); document.querySelector('[data-act="roll-look"]').click(); await wait(400);
    const to = since(rolled).find((a) => a.args?.key === "ui.theme")?.args.value;
    ok(to && to !== theme0, "the dice picks another look", `${theme0} -> ${to}`);
    foot("ui.theme", theme0).click(); await wait(400);
    // ⌥↓ and ⌥↑ walk every page in the sidebar's order.
    A.command("pane:flow"); document.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", altKey: true, bubbles: true })); await wait(60);
    const next = document.querySelector(".nav-item.on")?.dataset.pane;
    document.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowUp", altKey: true, bubbles: true })); await wait(60);
    ok(next === "ledger" && document.querySelector(".nav-item.on")?.dataset.pane === "flow", "⌥↓ and ⌥↑ change page", next);

    A.command("pane:changes"); A.command("find");
    ok(Q.state().open, "⌘F opens search everything where the pane has no search of its own");
    S.close();
    const size = A.store.get("prefs")?.scale ?? "M";
    let z = mark(); A.command("zoomIn");
    const asked = since(z).find((a) => a.action === "ui.set" && a.args.key === "ui.scale")?.args.value;
    ok(asked === { XS: "S", S: "M", M: "L", L: "XL", XL: undefined }[size], "⌘+ makes the text one size bigger", `${size} -> ${asked}`);
    foot("ui.scale", size).click(); await wait(100);
    A.command("pane:flow");

    // A slow answer for an older version never replaces a newer one that landed first (browser lane: the fixture bridge holds each answer).
    if (window.webkit?.messageHandlers?.idream) out.push("NOTE late index answers are driven in the browser lane only (the app's scheme handler answers at once)");
    else {
      const IS = await import("../engine/index-store.js");
      const first = A.store.get("index.state");
      const gates = {};
      window.__indexGate = (v) => (v.startsWith("late-") ? new Promise((res) => { gates[v] = res; }) : null);
      const answer = (title) => ({ ok: true, status: 200, arrayBuffer: async () => new TextEncoder().encode(JSON.stringify({ generated: "g", entries: [{ kind: "hint", id: "late-probe", title, detail: "" }] })).buffer });
      IS.want("late-probe");
      let seq = A.store.seqOf("index.state");
      A.store.apply("index.state", ++seq, { ...first, state: "ready", version: "late-old" });
      A.store.apply("index.state", ++seq, { ...first, state: "ready", version: "late-new" });
      await wait(20);
      gates["late-new"]?.(answer("new"));
      await wait(60);
      const afterNew = IS.get()?.entries?.[0]?.title;
      gates["late-old"]?.(answer("old"));
      await wait(60);
      ok(afterNew === "new" && IS.get()?.entries?.[0]?.title === "new" && IS.versionHeld() === "late-new", "an older index answer that arrives after a newer one is dropped",
        `after the newer ${afterNew}, after the older ${IS.get()?.entries?.[0]?.title} (version ${IS.versionHeld()})`);
      delete window.__indexGate;
      A.store.apply("index.state", ++seq, first);
      IS.want("late-probe", false);
      await IS.fetchCurrent();
    }
  }

  /**
   * The eight lists: rows, "N more" and chips equal Swift's for each list's states; the key map;
   * an opened row past 200 is pinned and in view; every id on a list resolves; links open where
   * the item lives; promote and demote send one flip per burst of clicks and show busy, then the
   * answer; Back restores a list's search, chip and open row.
   */
  async function driveLists() {
    const LISTS = ["proposals", "hints", "intentions", "insights", "sessions", "evidence", "gates", "runs"];
    const idx = await A.search.ready(20000);
    ok(!!idx, "the index is here for the lists");
    if (!idx) return;
    const spec = A.store.get("lists");
    const body = () => document.body;

    // Rows, the "N more" line and the chips equal Swift's for each list's states.
    const states = expected.listStates || [];
    if (!states.length) out.push("FAIL no listStates in the fixture");
    for (const x of states.filter((x) => x.ids)) {
      const L = A.lists[x.pane];
      A.command(`pane:${x.pane}`);
      L.setFilter(x.filter);
      const s = L.state();
      const drawn = s.drawn;
      const chips = L.chips();
      const want = Object.entries(x.chips || {}).map(([value, count]) => ({ value, count }));
      const nShown = Math.min(10, want.length);
      const chipBad = chips.length !== nShown || chips.some((c) => x.chips[c.value] !== c.count)
        || want.some((w) => !chips.some((c) => c.value === w.value) && chips.length && w.count > Math.min(...chips.map((c) => c.count)));
      const more = L.moreText();
      const rowsOk = s.count === x.count && same(drawn, x.ids);
      ok(rowsOk && more === (x.more ?? null) && !chipBad,
        `${x.pane}: rows, "N more" and chips equal Swift's for "${x.name}"`,
        `${s.count} rows (want ${x.count})${rowsOk ? "" : `, first differing at ${drawn.findIndex((d, i) => d !== x.ids[i])}`}; more "${more}"; ${chips.length} chips${chipBad ? ` ${JSON.stringify(chips.slice(0, 3))} want ${JSON.stringify(want.slice(0, 3))}` : ""}`);
    }
    // What an opened row shows can be searched for, and the row says what matched.
    const held = idx.entries.find((e) => e.kind === "evidence" && e.fields?.session && !`${e.id} ${e.title} ${e.detail}`.includes(e.fields.session));
    if (held) {
      A.command("pane:evidence"); A.lists.evidence.setFilter({ search: held.fields.session });
      const why = document.querySelector(".pane-evidence .ls-why")?.textContent ?? "";
      ok(A.lists.evidence.state().drawn.includes(held.id) && why.includes(held.fields.session), "a session id shown in a row finds it, and the row names the match", why);
    }
    for (const id of LISTS) A.lists[id].setFilter({});

    // Each list: its column tooltips are Swift's, and each age carries its clock time.
    for (const id of LISTS) {
      A.command(`pane:${id}`);
      const tips = Object.fromEntries([...document.querySelectorAll(`.pane-${id} .tbl-h`)].map((c) => [c.dataset.col, c.title]));
      const sp = spec?.specs?.[id];
      const bad = (sp?.columns ?? []).filter((c) => tips[c.key] !== c.title).map((c) => c.key);
      const ages = [...document.querySelectorAll(`.pane-${id} .ls-age`)].slice(0, 5);
      ok(!!sp && !bad.length && tips.when === "How long ago it happened" && ages.every((a) => a.title),
        `${id}: column tooltips are today's, and every age has its clock time`, bad.length ? `wrong: ${bad}` : `${ages.length} ages checked`);
    }

    // Today's key map on each list: j j k return esc / f, each moves something (f only where the list has chips).
    for (const id of LISTS) {
      const L = A.lists[id];
      A.command(`pane:${id}`);
      L.setFilter({});
      body().focus();
      const hasChips = !!spec?.specs?.[id]?.chipColumn;
      const empty = L.state().count === 0;
      let moved = false;
      const bad = [];
      for (const k of ["j", "j", "k", "Enter", "Escape", "/", "f"]) {
        const before = JSON.stringify({ ...L.state(), focus: document.activeElement?.id ?? "" });
        key(k, k === "f" ? body() : document.activeElement || body());
        const after = JSON.stringify({ ...L.state(), focus: document.activeElement?.id ?? "" });
        const changed = before !== after;
        if (k === "j" && changed) moved = true;
        // An empty list has nothing to move or open; a list with no chips takes no f.
        const expectChange = !(empty && ["j", "k", "Enter", "Escape"].includes(k)) && !(k === "f" && (!hasChips || empty)) && !(k === "j" && moved && !changed);
        if (expectChange !== changed && !(k === "j" && moved)) bad.push(`${k}: ${changed ? "changed" : "nothing changed"}`);
        if (k === "/") { if (document.activeElement?.id !== `ls-q-${id}`) bad.push("/ did not focus the search"); document.activeElement.blur(); }
      }
      ok(!bad.length, `${id}: j j k return esc / f do what today's key map does${empty ? " (empty list)" : ""}${hasChips ? "" : " (no chips, f does nothing)"}`, bad.join("; "));
      L.setFilter({});
    }

    // Return opens the cursor row; esc closes it, then clears the search and chip, and stays on the list (E15).
    {
      const L = A.lists.proposals;
      A.command("pane:proposals");
      L.setFilter({ search: "hook", chip: "open" });
      body().focus();
      key("j", body()); key("Enter", body());
      const opened = L.state().expanded, second = L.state().drawn[1];
      const det = document.querySelector(`.pane-proposals .ls-entry.open .ls-detail`);
      key("Escape", body()); const e1 = L.state();
      key("Escape", body()); const e2 = L.state();
      ok(!!opened && opened === second && !!det && e1.expanded === null && e1.search === "hook" && e2.search === "" && e2.chip === null && A.pane() === "proposals",
        "return opens the cursor row; esc closes it, then clears the search and chip, and never leaves the list", JSON.stringify([opened, e1.search, e2.chip]));
    }

    // Return on a row button the owner tabbed to is that button's own click: the pane's cursor stays where it was, and nothing opens under it.
    {
      const L = A.lists.proposals;
      A.command("pane:proposals");
      L.setFilter({});
      body().focus();
      const btn = document.querySelector(".pane-proposals .ls-row:not(.cursor)");
      btn?.focus();
      const ev = new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true });
      btn?.dispatchEvent(ev);
      ok(!!btn && !ev.defaultPrevented && L.state().expanded === null, "return on a focused row button is left to that button, and the cursor row does not open", `prevented ${ev.defaultPrevented}, expanded ${L.state().expanded}`);
      btn?.blur();
      L.setFilter({});
    }

    // An opened row past the first 200, reached by a dive, is drawn first and in view.
    for (const x of states.filter((x) => x.expanded)) {
      const r = await A.dive({ pane: x.pane, scope: { kind: "item", value: x.expanded } });
      const L = A.lists[x.pane];
      ok(!!r && r.landed && r.visible && r.selected === x.expanded && L.state().drawn[0] === x.visibleFirst && !!document.querySelector(`.pane-${x.pane} .ls-entry.pinned.open`),
        `${x.pane}: a row past the first 200 opened by a dive is pinned at the top and visible`, `${x.expanded}: ${JSON.stringify(r)}`);
      L.setFilter({});
    }

    // Every id on each list (its rows and everything they point at) resolves to an item: none dangles.
    const homes = { card: 0, pane: 0 };
    const dangling = [];
    for (const id of LISTS) {
      A.command(`pane:${id}`);
      const L = A.lists[id];
      L.setFilter({});
      const rows = idx.entries.filter((e) => spec.specs[id].kinds.includes(e.kind));
      const ids = new Set(rows.flatMap((e) => [e.id, ...(e.related ?? [])]));
      const bad = [...ids].filter((i) => !A.search.resolve(i));
      for (const i of ids) { const u = A.search.resolve(i); if (u) { const h = A.search.home(u); if (h) homes.pane++; else homes.card++; } }
      dangling.push(...bad.map((b) => `${id}:${b}`));
      ok(!bad.length, `${id}: every id on the list opens a home or a card (${ids.size} ids)`, bad.length ? `${bad.length} resolve to nothing, e.g. ${bad.slice(0, 3).join(", ")}` : "");
    }
    out.push(`NOTE ids on the lists: ${homes.pane} open a pane, ${homes.card} the search's card, ${dangling.length} dangle`);

    // A link in an opened row asks Swift where its item lives (openId), as an id chip does.
    {
      const L = A.lists.hints;
      A.command("pane:hints");
      L.setFilter({});
      const hint = L.state().drawn.find((i) => idx.entries.some((e) => e.id === i && e.kind === "hint" && e.related?.length));
      L.expand(hint);
      const n = mark();
      document.querySelector(".pane-hints .ls-entry.open .bl-link")?.click();
      document.querySelector(".pane-hints .ls-entry.open .idchip-open")?.click();
      const sent = since(n).filter((a) => a.action === "openId").map((a) => a.args.id);
      const e = idx.entries.find((x) => x.id === hint && x.kind === "hint");
      ok(sent.length === 2 && sent[0] === e.related[0] && sent[1] === hint, "a row's link and its id chip send openId for the item they name", JSON.stringify(sent));
      // Open in Claude asks Swift for the hint's command.
      const m = mark();
      document.querySelector(".pane-hints .ls-entry.open [data-act=oic-copy]")?.click();
      await until(() => since(m).some((a) => a.action === "copy"));
      ok(since(m).some((a) => a.action === "openInClaude" && a.args.kind === "hint" && a.args.id === hint), "the opened row's Open in Claude asks Swift for the item's command");
      // The detail leaves out what the columns already show, and every field it lists is the item's.
      const dts = [...document.querySelectorAll(".pane-hints .ls-entry.open .fields dt")].map((d) => d.textContent);
      ok(!dts.some((d) => spec.specs.hints.columns.some((c) => c.key === d)), "the opened row does not repeat the columns", JSON.stringify(dts));
    }

    // A run's log: the first eight lines, the rest one click away.
    {
      const run = idx.entries.find((e) => (e.kind === "run" || e.kind === "cycle") && (e.fields?.log ?? "").split("\n").length > 8);
      if (run) {
        await A.dive({ pane: "runs", scope: { kind: "item", value: run.id } });
        const pre = () => document.querySelector(".pane-runs .ls-entry.open .lb-text");
        const n0 = pre()?.textContent.split("\n").length;
        document.querySelector(".pane-runs .ls-entry.open [data-act=log-all]")?.click();
        const n1 = pre()?.textContent.split("\n").length;
        ok(n0 === 8 && n1 === run.fields.log.split("\n").length, "a run's log shows 8 lines, then all of them on show all", `${n0} -> ${n1}`);
      } else out.push("NOTE no run with more than 8 log lines: show all not exercised");
    }

    // Promote and demote: three clicks send one flip; the row is busy until Swift answers, then shows the answer.
    {
      const L = A.lists.hints;
      A.command("pane:hints");
      L.setFilter({});
      const hint = idx.entries.find((e) => e.kind === "hint" && e.fields?.state !== "live");
      if (hint) {
        L.expand(hint.id);
        const n = mark();
        const btn = document.querySelector(".pane-hints .ls-entry.open [data-act=promote]");
        btn?.click(); btn?.click(); btn?.click();
        const busyNow = !!document.querySelector(".pane-hints .ls-entry.open [data-st=flip-busy]");
        const flips = since(n).filter((a) => a.action === "flip");
        ok(flips.length === 1 && flips[0].args.id === hint.id && flips[0].args.promote === true && (busyNow || opts.dry),
          "three promote clicks in a row send one flip with the row's id, and the row shows it is busy", `${flips.length} flips, busy ${busyNow}`);
        // Swift's answers, as its index.flip section carries them: running, then done.
        // Shown through the list itself, not the store, so the page still takes Swift's next real answer.
        L.showFlip({ busy: [hint.id], note: null });
        const b1 = !!document.querySelector(".pane-hints .ls-entry.open [data-st=flip-busy]");
        btn?.click();
        const again = since(n).filter((a) => a.action === "flip").length;
        L.showFlip({ busy: [], note: { id: hint.id, text: "promoted (drive)", failed: false } });
        const note = document.querySelector(".pane-hints .ls-entry.open [data-st=flip-note]")?.textContent;
        const back = !!document.querySelector(".pane-hints .ls-entry.open [data-act=promote]");
        ok(b1 && again === 1 && note === "promoted (drive)" && back, "while Swift runs it the row stays busy and a click sends nothing; then it shows Swift's answer and the buttons return",
          JSON.stringify([b1, again, note, back]));
        L.showFlip(A.store.get("index.flip"));
        // A live hint offers only demote; a shadow one only promote.
        const live = idx.entries.find((e) => e.kind === "hint" && e.fields?.state === "live");
        const shadow = idx.entries.find((e) => (e.kind === "hint" || e.kind === "nudge") && e.fields?.state === "shadow");
        const acts = (e) => { L.expand(e.id); return [...document.querySelectorAll(".pane-hints .ls-entry.open .ls-flip button")].map((b) => b.dataset.act); };
        const la = live ? acts(live) : null, sa = shadow ? acts(shadow) : null;
        ok(same(la, ["demote"]) && same(sa, ["promote"]), "a live hint offers only demote, a shadow one only promote", JSON.stringify([la, sa]));
        // Only hints and nudges can be flipped.
        L.setFilter({});
        A.command("pane:proposals");
        A.lists.proposals.expand(A.lists.proposals.state().drawn[0]);
        ok(!document.querySelector(".pane-proposals .ls-flip"), "a proposal offers no promote or demote");
      } else out.push("NOTE no hint that is not live: promote not exercised");
    }

    // The row the pointer moves over is the only lit one, and the arrows go on from it.
    A.command("pane:sessions"); A.lists.sessions.setFilter({}); await wait(60);
    const third = document.querySelectorAll(".pane-sessions .ls-row")[2];
    third.dispatchEvent(new MouseEvent("mousemove", { bubbles: true, movementX: 2, movementY: 1 }));
    const lit = [...document.querySelectorAll(".pane-sessions .ls-row.cursor")];
    ok(lit.length === 1 && lit[0] === third && A.lists.sessions.state().cursor === +third.dataset.i, "the pointer's row is the one lit row, and the arrows start there", `${lit.length} lit, cursor ${A.lists.sessions.state().cursor}`);

    // Back: a list keeps its search, chip and open row across a jump and ⌘[ restores them.
    {
      const L = A.lists.proposals;
      A.command("pane:proposals");
      L.setFilter({ search: "hook", chip: "open" });
      L.expand(L.state().drawn[2]);
      const before = L.state();
      const ev = idx.entries.find((e) => e.kind === "evidence");
      await A.dive({ pane: "evidence", scope: { kind: "item", value: ev.id } });
      const on = A.pane();
      A.command("back");
      const after = L.state();
      ok(on === "evidence" && A.pane() === "proposals" && after.search === "hook" && after.chip === "open" && after.expanded === before.expanded,
        "⌘[ from a dive returns to the list with its search, chip and open row", JSON.stringify([on, A.pane(), after.search, after.chip, after.expanded === before.expanded]));
      L.setFilter({});
    }

    // Changing lists hands the index around without fetching it again.
    const f0 = A.stats.index.fetches;
    for (const id of LISTS) A.command(`pane:${id}`);
    A.searchOverlay.open({ keepQuery: false }); A.searchOverlay.close();
    ok(A.stats.index.fetches === f0, "search and every list share one copy of the index", `fetches ${f0} -> ${A.stats.index.fetches}`);
    A.command("pane:flow");
  }

  /**
   * Settings: Swift's controls drawn with Swift's values; the tab, Size, Appearance, the look,
   * the palette and the Dock switch applied live with no reload; each control sending the one
   * action its native control ran; a number field that saves on Return and goes back on a bad
   * value or a new revision; and each state Swift can send (busy, failed, pending restart,
   * inactive guard, no scheduler tool, a failed read) drawn as Swift says.
   */
  async function driveSettings() {
    const S = A.settings;
    const st = () => S.state();
    const root = document.documentElement;
    const token = (t) => getComputedStyle(root).getPropertyValue(t).trim();
    const settle = async (ms = 120) => { await wait(ms); await A.looks.ready(); await wait(20); };
    const sets = (n) => since(n).filter((a) => a.action === "ui.set").map((a) => `${a.args.key}=${a.args.value}`);
    const click = (q) => { const e = document.querySelector(q); e?.click(); return !!e; };
    const prefs0 = A.store.get("prefs") ?? {};
    window.__noReload = 1;

    let n = mark();
    click('.nav-item[data-pane="settings"]');
    await settle();
    ok(A.pane() === "settings" && !native(n) && !!document.querySelector(".pane-settings:not([hidden])"), "Settings opens on the page from the sidebar, no native view");
    const sec = A.store.get("settings");
    ok(!!sec?.loaded && st().loaded, "Swift's settings report is on the page", `loaded ${sec?.loaded}`);
    if (!sec?.loaded) return;
    A.settings.openTerms(true);
    ok(document.querySelector(".pane-settings .pkeys")?.textContent.includes("save a number") && !document.querySelector(".status .st-left")?.textContent,
      "Settings' help names its keys and the foot of the window is quiet");
    A.settings.openTerms(false);

    // Every control Swift sends, with its value and whether it can be used.
    const want = sec.groups.flatMap((g) => g.rows);
    ok(same(want.map((r) => r.key), st().rows.map((r) => r.key)), `every control Swift sends is drawn, in order (${want.length})`, JSON.stringify(st().rows.map((r) => r.key)));
    const off = want.filter((r) => { const p = st().rows.find((x) => x.key === r.key); return !p || String(p.value) !== String(r.value) || p.enabled !== r.enabled; });
    ok(!off.length, "each control shows Swift's value and whether it can be used", JSON.stringify(off.map((r) => r.key)));
    const tags = want.filter((r) => r.applies).every((r) => (document.querySelector(`.st-row[data-key="${r.key}"] .st-applies`)?.textContent ?? "") ===
      { live: "", "next-recon": "next daily recon", restart: "after daemon restart" }[r.applies]);
    ok(tags, "each control says when a change takes effect, in the native words");
    ok(document.querySelector('.st-card[data-group="window"]') && document.querySelector(".st-path")?.textContent === sec.window.cli,
      "the Window group carries the refresh note, the CLI path and the open log path", sec.window.cli);

    // The tab, applied live.
    n = mark();
    click('.st-tab[data-tab="all"]');
    await settle();
    ok(same(sets(n), ["ui.settingsTab=all"]) && same(st().columns, [sec.all.left.length, sec.all.right.length]) && st().tab === "all",
      "All settings: one ui.set, then two columns of Swift's sections", `${sets(n)} ${JSON.stringify(st().columns)}`);
    const dd = [...document.querySelectorAll(".pane-settings .st-dl dd")];
    ok(dd.length > 20 && dd.every((d) => d.classList.contains("mono") === !d.textContent.includes(" ")), "a value with no space is set in mono, as today's All settings tab sets it", `${dd.length} values`);
    click('.st-tab[data-tab="controls"]');
    await settle();
    ok(st().tab === "controls", "back on Controls");

    // Size, applied live: the page scales with no reload.
    n = mark();
    click('.st-seg-opt[data-pref="ui.scale"][data-value="L"]');
    await settle();
    ok(same(sets(n), ["ui.scale=L"]) && token("--k") === "1.1518" && token("--t") === "1.0988" && window.__noReload === 1, "Size L applies live: text grows a whole step and spacing less, no reload", `${sets(n)} --k ${token("--k")}`);
    click('.st-seg-opt[data-pref="ui.scale"][data-value="S"]');
    await settle();
    ok(token("--k") === "1.0000", "Size S puts it back", token("--k"));

    // Appearance, applied live: scheme, palette and tokens change together, from whichever scheme the lane starts in.
    const look0 = A.looks.theme();
    const pals = A.looks.palettes();
    const darkP = pals.find((p) => p.scheme === "dark"), lightP = pals.find((p) => p.scheme === "light");
    const ids = (list) => ["system", ...list.filter((p) => p.scheme === "dark").map((p) => p.id), ...list.filter((p) => p.scheme === "light").map((p) => p.id)];
    if (root.dataset.scheme !== "dark") { click('.st-seg-opt[data-pref="ui.appearance"][data-value="dark"]'); await settle(); }
    const bgDark = token("--bg");
    n = mark();
    click('.st-seg-opt[data-pref="ui.appearance"][data-value="light"]');
    await settle();
    const bgLight = token("--bg");
    ok(same(sets(n), ["ui.appearance=light"]) && root.dataset.scheme === "light" && root.dataset.palette === lightP.id && bgLight !== bgDark && window.__noReload === 1,
      "Appearance Light applies live: light scheme, the look's light palette and its tokens, no reload", `${root.dataset.scheme} ${root.dataset.palette} ${bgLight}`);
    n = mark();
    click('.st-seg-opt[data-pref="ui.appearance"][data-value="dark"]');
    await settle();
    ok(same(sets(n), ["ui.appearance=dark"]) && root.dataset.scheme === "dark" && root.dataset.palette === darkP.id && token("--bg") === bgDark && window.__noReload === 1,
      "Appearance Dark applies live: dark scheme, the look's dark palette and its tokens, no reload", `${root.dataset.palette} ${token("--bg")}`);

    // The look: every built one can be picked and the worn one is picked; the rest are named, not hidden.
    const looks = st().looks;
    const worn = looks.filter((l) => l.checked);
    ok(looks.length === 4 && worn.length === 1 && worn[0].id === look0 && worn[0].enabled && looks.filter((l) => !l.enabled).every((l) => !l.checked && l.text.includes("not yet available")),
      "Look lists every built look, the worn one in use, and the rest as not yet available", JSON.stringify(looks.map((l) => [l.id, l.enabled, l.checked])));
    const coming = looks.find((l) => !l.enabled);
    n = mark();
    if (coming) click(`[data-theme="${coming.id}"]`);
    await wait(20);
    ok(!sets(n).length, "a coming look cannot be picked: nothing is sent");

    // The palette: following the system, or one of the look's palettes, which also picks its scheme.
    ok(same(st().palettes.map((p) => p.id), ids(pals)), "Palette lists Follow the system and the look's palettes, dark first", JSON.stringify(st().palettes));
    n = mark();
    click(`[data-palette="${lightP.id}"]`);
    await settle();
    ok(same(sets(n), [`ui.palette.${look0}.light=${lightP.id}`, "ui.appearance=light"]) && root.dataset.palette === lightP.id && st().palettes.find((p) => p.checked)?.id === lightP.id,
      "picking the light palette stores it and sets Appearance light, live", `${sets(n)} ${root.dataset.palette}`);
    n = mark();
    click('[data-palette="system"]');
    await settle();
    ok(same(sets(n), ["ui.appearance=system"]) && st().palettes.find((p) => p.checked)?.id === "system", "Follow the system sets Appearance to system", `${sets(n)}`);
    click(`[data-palette="${darkP.id}"]`);
    await settle();
    ok(root.dataset.palette === darkP.id && root.dataset.scheme === "dark", "picking the dark palette is dark and that palette", `${root.dataset.scheme} ${root.dataset.palette}`);

    // A second dark palette (test only): Palette lists it, a switch recolours, and Patterns keeps its selection and camera.
    // The test palette carries Librarium's tokens only, so it is a palette of that look alone.
    if (look0 !== "librarium") out.push(`NOTE the test palette is Librarium's: its switch is not run under ${look0}`);
    else {
      A.command("pane:patterns");
      const P = A.patterns;
      await P.whenLaid();
      const rank1 = A.store.get("patterns")?.nodes?.[0]?.id;
      P.select(rank1);
      P.settle?.();
      P.camera?.(40, -30, 1.4);
      const before = P.state();
      A.addPalette({ id: "night-alt", name: "Night, slate", scheme: "dark", href: "test/palettes/night-alt.css" });
      A.command("pane:settings");
      await settle();
      ok(same(st().palettes.map((p) => p.id), ids(A.looks.palettes())) && st().palettes.some((p) => p.id === "night-alt"), "with a second dark palette, Palette lists it beside the first", JSON.stringify(st().palettes.map((p) => p.id)));
      const night = token("--bg");
      n = mark();
      click('[data-palette="night-alt"]');
      await settle(200);
      const sent = since(n).find((a) => a.action === "ui.set" && a.args.key === `ui.palette.${look0}.dark`);
      if (A.store.get("prefs")?.palettes?.dark === "night-alt") {
        ok(root.dataset.palette === "night-alt" && token("--bg") !== night && token("--bg") === "#0f1418", "the switch changes data-palette and the sampled --bg, live", `${root.dataset.palette} ${night} -> ${token("--bg")}`);
        A.command("pane:patterns");
        await wait(30);
        const after = P.state();
        ok(after.sel === before.sel && after.sel === rank1 && Math.abs(after.cam.x - before.cam.x) < 0.01 && Math.abs(after.cam.k - before.cam.k) < 0.001,
          "Patterns keeps its selection and camera across the palette switch", JSON.stringify([before.sel, after.sel, before.cam, after.cam]));
        A.command("pane:settings");
        click(`[data-palette="${darkP.id}"]`);
        await settle();
      } else {
        out.push(`NOTE the test palette is not in Swift's catalog, so Swift refuses it here (${sent ? "sent, refused" : "not sent"}); its switch is checked in the browser lane`);
      }
      A.command("pane:patterns"); P.select?.(null); P.clear?.(); A.command("pane:settings");

    }

    // The Dock switch: ui.set appSwitcher, and the switch follows Swift's answer.
    n = mark();
    click('.st-switch[data-key="appSwitcher"]');
    await settle();
    ok(same(sets(n), ["appSwitcher=true"]) && st().dock === true, "the Dock switch sends appSwitcher true and shows on", `${sets(n)} ${st().dock}`);
    click('.st-switch[data-key="appSwitcher"]');
    await settle();
    ok(st().dock === false, "and off again");

    // Each control sends the action its native control ran.
    const acts = (n2, name) => since(n2).filter((a) => a.action === name).map((a) => a.args);
    const idle = want.find((r) => r.key === "idle.threshold_hours");
    if (idle) {
      const other = idle.choices.find((c) => c.value !== idle.value);
      const sel = document.querySelector('select[data-key="idle.threshold_hours"]');
      n = mark();
      sel.value = other.value;
      sel.dispatchEvent(new Event("change", { bubbles: true }));
      await wait(20);
      ok(same(acts(n, "settings.set"), [{ key: "idle.threshold_hours", value: other.value }]), "the idle picker sends one settings.set with the picked hours", JSON.stringify(acts(n, "settings.set")));
      sel.value = idle.value;
    }
    const mod = want.find((r) => r.kind === "switch" && r.enabled);
    if (mod) {
      n = mark();
      click(`.st-switch[data-key="${mod.key}"]`);
      await wait(20);
      ok(same(acts(n, "settings.set"), [{ key: mod.key, value: mod.value ? "false" : "true" }]), `a module switch sends settings.set ${mod.key}`, JSON.stringify(acts(n, "settings.set")));
    }
    const guard = want.find((r) => r.kind === "usageGuard");
    if (guard?.enabled) {
      n = mark();
      click('.st-row[data-kind="usageGuard"] .st-switch');
      await wait(20);
      ok(same(acts(n, "settings.usageGuard"), [{ on: !guard.value }]) && !acts(n, "settings.set").length, "the usage guard switch sends one settings.usageGuard, not two writes", JSON.stringify(since(n)));
    }
    const sch = want.find((r) => r.kind === "schedule" && r.enabled);
    if (sch) {
      n = mark();
      click(`.st-row[data-key="${sch.key}"] .st-switch`);
      await wait(20);
      ok(same(acts(n, "settings.schedule"), [{ name: sch.key, on: !sch.value }]), "a schedule switch sends settings.schedule", JSON.stringify(acts(n, "settings.schedule")));
    } else out.push("NOTE no schedule can be switched in this report");

    // A number field: Return saves a whole number, a bad entry snaps back, Esc leaves it with the text, a new revision resets it.
    const num = want.find((r) => r.kind === "number" && r.enabled);
    if (num) {
      const f = () => S.field(num.key);
      const enter = () => f().dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
      f().focus(); f().value = "50,000";
      n = mark(); enter(); await wait(20);
      ok(same(acts(n, "settings.set"), [{ key: num.key, value: "50000" }]), "a number field saves 50,000 on Return as 50000", JSON.stringify(acts(n, "settings.set")));
      f().value = "lots";
      n = mark(); enter(); await wait(20);
      ok(!acts(n, "settings.set").length && f().value === num.value, "a value that is not a whole number is not sent and the field goes back", f().value);
      f().focus(); f().value = "123";
      key("Escape", f());
      ok(document.activeElement !== f() && f().value === "123", "Esc leaves the field and keeps the text", f().value);
      f().focus(); A.settings.demo(A.store.get("settings"));
      ok(document.activeElement === f() && f().value === "123", "a refresh while typing keeps the keyboard in the field", f().value);
      f().blur();
      S.demo({ ...sec, revision: sec.revision + 1 });
      ok(S.field(num.key).value === num.value, "a new revision from Swift puts the field back to the saved value", S.field(num.key).value);
      S.demo(A.store.get("settings"));
      // Swift moves the revision before its reread of the config ends: the page sees the revision with the old value, then the new value under the same revision.
      const withValue = (v, revision) => ({ ...sec, revision, groups: sec.groups.map((g) => ({ ...g, rows: g.rows.map((r) => (r.key === num.key ? { ...r, value: v } : r)) })) });
      const rev = sec.revision + 2;
      S.demo(withValue(num.value, rev));
      S.demo(withValue("77777", rev));
      ok(S.field(num.key).value === "77777" && S.field(num.key).dataset.saved === "77777", "a saved number shows on screen once the reread lands, not the old value", S.field(num.key).value);
      S.field(num.key).value = "123";
      S.demo(withValue("88888", rev));
      ok(S.field(num.key).value === "123" && S.field(num.key).dataset.saved === "88888", "text the owner is typing is kept when the reread lands", S.field(num.key).value);
      S.demo(A.store.get("settings"));
    } else out.push("NOTE no number field in this report (the usage guard is off)");

    n = mark();
    click('.pane-settings [data-act="forget"]');
    await wait(20);
    ok(since(n).some((a) => a.action === "lastLook.forget"), "Forget my last look sends lastLook.forget");

    // Each state Swift can send.
    const demo = expected?.settingsDemo ?? window.__FIXTURE__?.demo?.settings;
    if (!demo) { out.push("NOTE no demo settings sections: Swift's states not drawn"); }
    else {
      const rowsOf = (s) => s.groups.flatMap((g) => g.rows);
      S.demo(demo.busy);
      const b = st().rows;
      ok(document.querySelector('.pane-settings [data-st="busy"]')?.textContent === demo.busy.busy && b.every((r) => !r.enabled && r.reason === "Waiting for the last change to save")
        && !document.querySelector('.st-card[data-group="window"] button:disabled:not(.soon)'), "busy: the line says what runs, every config control waits with the reason, the Window group stays usable");
      S.demo(demo.failed);
      ok(document.querySelector('.pane-settings [data-st="failed"]')?.textContent === demo.failed.error && !document.querySelector('[data-act="settings-retry"]'), "failed: the error is said, the controls stay");
      S.demo(demo.pending);
      n = mark();
      const pend = document.querySelector('.pane-settings [data-st="pending"]');
      click('.pane-settings [data-act="restart"]');
      ok(pend?.textContent.includes(demo.pending.pending.text) && since(n).some((a) => a.action === "settings.restartDaemon") && document.querySelector('[data-st="notice"]')?.textContent === "✓ saved",
        "pending: the card says what waits and Restart daemon sends settings.restartDaemon", pend?.textContent);
      S.demo(demo.inactive);
      const gr = st().rows.filter((r) => r.key.startsWith("limits."));
      ok(!!document.querySelector('[data-st="inactive"]') && gr.length > 0 && gr.every((r) => !r.enabled && r.reason === "The account-wide gate is in charge"),
        "inactive: the guard says the account-wide gate is in charge and its controls are off with that reason", `${gr.length} controls`);
      S.demo(demo.noTool);
      const sc = st().rows.filter((r) => r.kind === "schedule");
      // With the gcc daily run in charge there are no schedule switches: its card holds the times.
      const daily = st().rows.some((r) => r.key.startsWith("daily_run."));
      ok((daily ? !sc.length : sc.length > 0) && sc.every((r) => !r.enabled && r.reason === "The gcc-schedule tool was not found")
        && [...document.querySelectorAll('.st-row[data-kind="schedule"] [data-st="reason"]')].every((e) => e.textContent === "The gcc-schedule tool was not found"),
        "no scheduler tool: each schedule is off and says why in words, or the daily run's card stands in", `${sc.length} schedules, daily run ${daily}`);
      S.demo(demo.loadFailed);
      n = mark();
      ok(document.querySelector('[data-st="failed"]')?.textContent.startsWith(demo.loadFailed.error) && !st().rows.length && click('[data-act="settings-retry"]') && since(n).some((a) => a.action === "settings.load"),
        "a failed read says why, shows no controls, and Try again asks Swift to read again");
      S.demo(A.store.get("settings"));
      ok(same(rowsOf(A.store.get("settings")).map((r) => r.key), st().rows.map((r) => r.key)), "back to Swift's own section");
    }

    // Put the window back as it was.
    click(`.st-seg-opt[data-pref="ui.appearance"][data-value="${prefs0.appearance ?? "system"}"]`);
    click(`.st-seg-opt[data-pref="ui.scale"][data-value="${prefs0.scale ?? "M"}"]`);
    await settle();
    A.command("pane:flow");
  }

  /** Changes: every kept change is a row with its seen state and clock time, and each row opens where it happened. */
  async function driveChanges() {
    const sec = A.store.get("changes");
    const ported = A.store.get("meta")?.ported ?? [];
    A.command("pane:changes");
    await wait(30);
    const rows = [...document.querySelectorAll(".pane-changes .ch-row")];
    ok(!!sec && rows.length > 0 && rows.length === sec.rows.length, "every kept change is a row", `${rows.length} of ${sec?.rows.length}`);
    ok(document.querySelector(".pane-changes .ch-line")?.textContent === sec.line, "the count line is Swift's", sec.line);
    // How many are unseen depends on the last look (a close marks everything seen), so the count is reported, not required.
    ok(sec.rows.every((c, i) => rows[i].querySelector(".ch-dot").title === (c.unseen ? "Not seen yet" : "Seen") && rows[i].classList.contains("unseen") === c.unseen),
      "each row's dot says seen or not seen yet", `${sec.rows.filter((c) => c.unseen).length} unseen of ${sec.rows.length}`);
    ok(sec.rows.every((c, i) => rows[i].querySelector(".ch-age").title === c.ageTip && rows[i].title === "Open where it happened"), "each age has its clock time as a tooltip, each row says it opens where it happened");
    // Each row dives where it happened: a page pane lands with its target in view; a native pane is asked of Swift, scoped.
    const seen = new Map();
    const bad = [];
    for (const [i, c] of sec.rows.entries()) {
      A.command("pane:changes");
      await wait(5);
      const n = mark();
      document.querySelectorAll(".pane-changes .ch-row")[i].click();
      await wait(15);
      const d = c.dive;
      const k = `${d.pane} ${d.scope.kind}`;
      let good;
      if (ported.includes(d.pane)) { const r = A.lastDive; good = !!r && r.pane === d.pane && r.landed && r.visible; }
      else { const nn = since(n).find((a) => a.action === "nav.native"); good = !!nn && nn.args.pane === d.pane && canon(nn.args.scope) === canon(d.scope); }
      if (!good) bad.push(`${c.kind} -> ${k}`);
      seen.set(k, (seen.get(k) ?? 0) + 1);
    }
    for (const [k, n] of seen) ok(!bad.some((b) => b.endsWith(`-> ${k}`)), `change rows dive to ${k} and land${ported.includes(k.split(" ")[0]) ? " visible" : " (native, scoped)"}`, `${n} rows`);
    if (bad.length) out.push(`FAIL change rows that did not land: ${bad.slice(0, 5).join("; ")}`);
    // ↑ ↓ walk the rows.
    A.command("pane:changes");
    const at = () => [...document.querySelectorAll(".pane-changes .ch-row")].indexOf(document.activeElement);
    document.activeElement?.blur();
    key("ArrowDown", document.body); const w1 = at();
    key("ArrowDown", document.activeElement); const w2 = at();
    key("ArrowUp", document.activeElement); const w3 = at();
    ok(w1 === 0 && w2 === Math.min(1, sec.rows.length - 1) && w3 === 0, "down and up move between the changes", `${w1}, ${w2}, ${w3}`);
    // The place is kept when the page is left and opened again, and ⌘ commands put the key list away first.
    key("ArrowDown", document.activeElement); const kept = at();
    A.command("keys"); const sheet = !!document.querySelector("dialog[open]");
    A.command("pane:flow"); await wait(20);
    ok(sheet && !document.querySelector("dialog[open]"), "a command closes the key list before it runs");
    A.command("pane:changes"); await wait(20);
    document.activeElement?.blur(); key("ArrowUp", document.body);
    ok(kept === 1 && at() === 0, "Changes keeps its row when it is left and opened again", `${kept}, then up: ${at()}`);
  }

  async function driveReader() {
    const R = A.reader;
    A.command("pane:reader");
    await wait(30);
    const sec = A.store.get("reader");

    // Cards and chip counts equal Swift's for twelve filter states.
    for (const x of expected.readerStates || []) {
      R.setFilter({ ...x.filter, run: x.filter.run ?? null });
      const s = R.state(), cc = R.chipCounts();
      ok(same(s.rows, x.ids) && same(sortObj(cc.kinds), sortObj(x.kinds)) && same(sortObj(cc.domains), sortObj(x.domains)),
        `cards and chip counts equal Swift's for "${x.name}"`, `${s.rows.length} cards, want ${x.ids.length}; kinds ${JSON.stringify(sortObj(cc.kinds))} want ${JSON.stringify(sortObj(x.kinds))}`);
    }
    if (!(expected.readerStates || []).length) out.push("FAIL no readerStates in the fixture");
    R.clear();

    keyMap(R, "Reader", "rd-q");
    R.clear(); document.body.focus();

    // Return opens the cursor card; esc closes it, then clears the filters, and never leaves the pane.
    key("j", document.body); key("Enter", document.body);
    const s1 = R.state();
    ok(s1.expanded === s1.cursorId && !!document.querySelector(`.rd-card.open .rd-detail[data-detail="${CSS.escape(s1.expanded ?? "")}"]`), "return opens the cursor card's detail", s1.expanded);
    R.setFilter({ kinds: [sec.findings.find((f) => f.week === sec.latest)?.kind] }); R.expand(R.state().rows.length ? sec.findings.find((f) => f.id === R.state().rows[0]).cluster : null);
    key("Escape", document.body); const e1 = R.state();
    key("Escape", document.body); const e2 = R.state();
    ok(e1.expanded === null && e1.kinds.length === 1 && e2.kinds.length === 0 && !document.querySelector(".pane-reader").hidden,
      "esc closes the open card, then clears the filters, and never leaves the pane", JSON.stringify([e1.expanded, e1.kinds, e2.kinds]));

    // Typing in search keeps focus; esc in the field leaves it with the text kept.
    key("/", document.body);
    const q = document.activeElement;
    q.value = "a"; q.dispatchEvent(new Event("input", { bubbles: true }));
    ok(document.activeElement === q && R.state().search === "a", "typing in search keeps the field focused", `${R.state().rows.length} cards for "a"`);
    key("Escape", q); const c1 = R.state().search === "" && document.activeElement === q;
    key("Escape", q);
    ok(c1 && document.activeElement !== q, "esc in the search clears it, and a second esc leaves it");
    R.clear();

    // An open card: its evidence rows, the join line, Open in Claude for the finding, id chips that send openId.
    const f = sec.findings.find((x) => x.week === sec.latest && x.evidence.length) ?? sec.findings[0];
    if (f) {
      R.expand(f.cluster);
      const c = document.querySelector(`.rd-card[data-id="${CSS.escape(`cluster:${f.cluster}`)}"]`);
      const rows = c?.querySelectorAll(".rd-ev-row") ?? [];
      ok(rows.length === f.evidence.length && (!f.joinLine || c.querySelector(".rd-join")?.textContent === f.joinLine.replace(/\s*—\s*/g, ", ")),
        "the open card lists every evidence row and the join key", `${rows.length} of ${f.evidence.length} rows`);
      let n = mark();
      c?.querySelector(".rd-foot .idchip-open")?.click();
      ok(since(n).some((a) => a.action === "openId" && a.args.id === f.cluster), "the card's id chip sends openId with the cluster", f.cluster);
      n = mark();
      rows[0]?.querySelector(".idchip-open")?.click();
      ok(!f.evidence.length || since(n).some((a) => a.action === "openId" && a.args.id === f.evidence[0].id), "an evidence id chip sends openId with the evidence id", f.evidence[0]?.id);
      n = mark();
      c?.querySelector('[data-act="oic-copy"]')?.click();
      await until(() => since(n).some((a) => a.action === "copy"));
      const asked = since(n).find((a) => a.action === "openInClaude");
      ok(asked?.args.kind === "finding" && asked?.args.id === f.cluster && since(n).some((a) => a.action === "copy"), "Open in Claude asks Swift for the finding's command and copies it", JSON.stringify(asked?.args ?? null));
    } else out.push("FAIL no finding in the record");
    R.clear();

    // "Its effect" follows to the slug in Landing, on the page.
    const withEffect = sec.findings.find((x) => x.effect);
    if (withEffect) {
      R.setFilter({ run: withEffect.week === sec.latest ? null : withEffect.week });
      R.expand(withEffect.cluster);
      const n = mark();
      document.querySelector(`.rd-card[data-id="${CSS.escape(`cluster:${withEffect.cluster}`)}"] [data-act="its-effect"]`)?.click();
      await wait(20);
      ok(since(n).some((a) => a.action === "nav.pane" && a.args.pane === "landing") && A.landing.state().focus === withEffect.key,
        "Its effect opens the slug's row in Landing on the page", `${withEffect.key} -> focus ${A.landing.state().focus}`);
      A.command("pane:reader");
    } else out.push("NOTE no finding with a measured slug: Its effect not exercised");
    R.clear();

    // Rule on it and the awaiting highlight open the decision page. Today's record may await nothing,
    // so a stand-in section marks the latest run's first finding as awaiting, and the real one goes back after.
    const seq = A.store.seqOf("reader");
    const run0 = sec.runs.find((r) => r.week === sec.latest);
    const url = run0?.pageURL ?? sec.runs.find((r) => r.pageURL)?.pageURL;
    const real = sec.findings.find((x) => x.awaiting && x.pageURL);
    const stand = real || !url || !run0 ? sec : {
      ...sec, runs: sec.runs.map((r) => (r === run0 ? { ...r, awaiting: 1, pageURL: url } : r)),
      findings: sec.findings.map((x, i) => (i === sec.findings.findIndex((y) => y.week === sec.latest)
        ? { ...x, awaiting: true, pageURL: url, landing: { word: "waiting on you", tone: "wait" } } : x)),
    };
    if (stand !== sec) A.store.apply("reader", seq + 1, stand);
    const aw = stand.findings.find((x) => x.awaiting && x.pageURL);
    if (aw) {
      R.setFilter({ run: aw.week === stand.latest ? null : aw.week });
      let n = mark();
      document.querySelector(`.rd-card[data-id="${CSS.escape(`cluster:${aw.cluster}`)}"] [data-act="rule-on-it"]`)?.click();
      ok(since(n).some((a) => a.action === "openURL" && a.args.url === aw.pageURL), `Rule on it opens the decision page${stand === sec ? "" : " (stand-in)"}`, aw.pageURL);
      n = mark();
      document.querySelector('.rd-high [data-act="awaiting-page"]')?.click();
      ok(since(n).some((a) => a.action === "openURL" && /^https?:/.test(a.args.url)), `the awaiting highlight opens the page${stand === sec ? "" : " (stand-in)"}`);
    } else out.push("NOTE no run with a decision page: Rule on it not exercised");
    if (stand !== sec) A.store.apply("reader", seq + 2, sec);
    R.clear();

    // Run chips pick the week; dives: .run shows that week, .cluster opens the card, both land visible.
    const older = sec.runs[1];
    if (older) {
      document.querySelector(`.rd-run[data-run="${CSS.escape(older.week)}"]`)?.click();
      ok(R.state().run === older.week, "a run chip shows that week", R.state().run);
      R.clear();
      const rep = await A.dive({ pane: "reader", scope: { kind: "run", value: older.week } });
      ok(rep.landed && rep.visible && R.state().run === older.week, "a .run dive shows that week and lands visible", JSON.stringify(rep));
    } else out.push("NOTE one weekly run only: the run chip and an older .run dive not exercised");
    const last = sec.findings[sec.findings.length - 1];
    R.setFilter({ search: "zzzz" });
    const rep2 = await A.dive({ pane: "reader", scope: { kind: "cluster", value: last.cluster } });
    ok(rep2.landed && rep2.visible && rep2.selected === last.cluster && R.state().search === "" && R.state().run === last.week,
      "a .cluster dive clears the filters, shows its week, opens the card and lands visible", JSON.stringify(rep2));

    // The owner's place survives a capture and restore.
    R.clear(); R.expand(R.state().rows.length ? sec.findings.find((x) => x.id === R.state().rows[0]).cluster : last.cluster);
    const want = R.state(), snap = A.snapshot();
    R.clear();
    const restored = A.restore(snap);
    ok(restored && R.state().expanded === want.expanded && R.state().run === want.run, "capture and restore keep the open card and the run", `${want.expanded} -> ${R.state().expanded}`);
    R.clear();
  }

  async function driveLanding() {
    const L = A.landing;
    A.command("pane:landing");
    await wait(30);
    const sec = A.store.get("landing");

    // Rows, in order, and group chip counts equal Swift's for twelve filter states.
    for (const x of expected.landingStates || []) {
      L.setFilter(x.filter);
      const s = L.state(), cc = L.chipCounts();
      ok(same(s.rows, x.ids) && same(sortObj(cc), sortObj(x.groups)), `effects and chip counts equal Swift's for "${x.name}"`,
        `${s.rows.length} rows, want ${x.ids.length}; groups ${JSON.stringify(sortObj(cc))} want ${JSON.stringify(sortObj(x.groups))}`);
    }
    if (!(expected.landingStates || []).length) out.push("FAIL no landingStates in the fixture");
    L.clear();

    keyMap(L, "Landing", "ln-q");
    L.clear(); document.body.focus();

    // Return opens the cursor row (it sets, never toggles); esc closes it, then clears the filters.
    key("j", document.body); key("Enter", document.body); key("Enter", document.body);
    const s1 = L.state();
    ok(s1.focus === s1.cursorId && !!document.querySelector(`.ln-detail[data-detail="${CSS.escape(s1.focus ?? "")}"]`), "return opens the cursor row's detail, and again keeps it open", s1.focus);
    L.setFilter({ groups: ["flat", "worsening", "easing"] }); L.focus(L.state().rows[0]);
    key("Escape", document.body); const e1 = L.state();
    key("Escape", document.body); const e2 = L.state();
    ok(e1.focus === null && e1.groups.length === 3 && e2.groups.length === 0 && !document.querySelector(".pane-landing").hidden,
      "esc closes the open row, then clears the filters, and never leaves the pane", JSON.stringify([e1.focus, e1.groups, e2.groups]));

    // Column tooltips, today's words; the gate lock and last-event tooltips.
    const tips = Object.fromEntries([...document.querySelectorAll(".ln-book .tbl-h")].map((c) => [c.dataset.col, c.title]));
    ok(tips.weeks === "Times recorded, the week before and this week" && tips.move === "Change from the week before to this week"
      && tips.total === "Times recorded in all" && tips.last === "Time since the last one" && tips.credit === "The fix that explains the move",
      "column tooltips match today's", JSON.stringify(tips));
    const lock = document.querySelector(".ln-gate");
    if (sec.effects.some((e) => e.gate)) ok(lock?.title === "Gate candidate: needs a hook", "the gate lock carries its tooltip", lock?.title);
    else out.push("NOTE no gate candidate in this record: the lock tooltip not exercised");
    const age = document.querySelector(".ln-age[title]");
    ok(/^Last event \w{3} \d{1,2} \w{3} \d\d:\d\d$/.test(age?.title ?? ""), "the last-event time carries its absolute time", age?.title);

    // The gate candidates highlight filters to them and back.
    const gate = document.querySelector('.ln-high [data-act="gate-candidates"]');
    gate?.click(); const g1 = L.state().groups; document.querySelector('.ln-high [data-act="gate-candidates"]')?.click(); const g2 = L.state().groups;
    ok(same(g1, ["gate candidate"]) && g2.length === 0, "the gate candidates highlight filters to them, then back", `${g1} then ${g2}`);

    // An open row: the summary, the reader's finding with its chain row, Open in Claude for the slug.
    const named = sec.effects.find((e) => e.chain) ?? sec.effects[0];
    if (named) {
      L.focus(named.slug);
      const d = document.querySelector(`.ln-detail[data-detail="${CSS.escape(named.slug)}"]`);
      ok(!!d?.querySelector(".ln-sum") && (!named.chain || !!d.querySelector(".crow")), "the open row shows its counts and the finding's chain row", named.slug);
      const n = mark();
      d?.querySelector('[data-act="oic-copy"]')?.click();
      await until(() => since(n).some((a) => a.action === "copy"));
      const asked = since(n).find((a) => a.action === "openInClaude");
      ok(asked?.args.kind === "slug" && asked?.args.id === named.slug, "Open in Claude asks Swift for the slug's command", JSON.stringify(asked?.args ?? null));
    }
    L.clear();

    // The whole chain draws every landing state. Today's record may not hold each one, so the
    // demo rows (one finding per state) go in front for this check, and the real chain goes back after.
    const demo = expected.demoChain ?? window.__FIXTURE__?.demo?.chain ?? [];
    const seq = A.store.seqOf("landing");
    const hasDemo = sec.chain.some((r) => String(r.id).startsWith("c-demo-"));
    if (!hasDemo && demo.length) A.store.apply("landing", seq + 1, { ...sec, chain: [...demo, ...sec.chain] });
    const host = ".pane-landing .ln-chain";
    const states = ["answered", "awaiting", "page-closed", "never-paged"];
    const drawn = states.filter((st) => document.querySelector(`${host} .chole.st-${st}`));
    ok(drawn.length === 4 && !!document.querySelector(`${host} .ceff.none`) && !!document.querySelector(`${host} button.ceff`) && document.querySelectorAll(`${host} .crow`).length === A.store.get("landing").chain.length,
      "the whole chain draws every finding and every landing and effect state", `${drawn.join(", ")}; ${document.querySelectorAll(`${host} .crow`).length} rows`);
    const rows = A.store.get("landing").chain;
    const want = {
      answered: (a) => a?.action === "nav.pane" ? a.args.pane === "landing" : !a && A.landing && !document.querySelector(".pane-landing").hidden,
      awaiting: (a, r) => a?.action === "openURL" && a.args.url === r.landing.dest.url,
      "page-closed": (a, r) => a?.action === "nav.pane" && a.args.pane === "reader" && A.reader.state().expanded === r.landing.dest.dive.scope.value,
      "never-paged": (a, r) => a?.action === "nav.pane" && a.args.pane === "reader" && A.reader.state().expanded === r.landing.dest.dive.scope.value,
    };
    for (const [st, test] of Object.entries(want)) {
      A.command("pane:landing");
      const cell = document.querySelector(`${host} .chole.st-${st}`);
      if (!cell) continue;
      const r = rows[+cell.dataset.row];
      cell.focus();
      const n = mark();
      key("Enter", cell);
      await wait(10);
      const a = since(n).find((x) => x.action === "nav.pane" || x.action === "openURL" || x.action === "nav.native");
      ok(test(a, r), `return on the ${st} landing cell in Landing follows its destination`, JSON.stringify(a ?? null));
    }
    A.command("pane:landing");
    const eff = document.querySelector(`${host} button.ceff`);
    if (eff) {
      const r = rows[+eff.dataset.row];
      eff.focus(); key("Enter", eff);
      ok(L.state().focus === r.effect.dest.dive.scope.value, "return on a measured effect cell opens that slug's row", `${r.effect.dest.dive.scope.value} -> ${L.state().focus}`);
    }
    const loose = [...document.querySelectorAll(`${host} .ceff.none`)];
    ok(loose.length > 0 && loose.every((c) => !c.hasAttribute("tabindex") && c.tagName !== "BUTTON"), "a cell with nothing to count is not focusable", `${loose.length} such cells`);
    if (!hasDemo && demo.length) A.store.apply("landing", seq + 2, sec);
    L.clear();

    // Dives: .slug clears the filters and opens the row; .landingGroup shows one group; both land visible.
    const lastE = sec.effects[sec.effects.length - 1];
    if (lastE) {
      L.setFilter({ search: "zzzz" });
      const rep = await A.dive({ pane: "landing", scope: { kind: "slug", value: lastE.slug } });
      ok(rep.landed && rep.visible && rep.selected === lastE.slug && L.state().search === "", "a .slug dive clears the filters, opens the row and lands visible", JSON.stringify(rep));
    }
    for (const g of sec.groups) {
      const rep = await A.dive({ pane: "landing", scope: { kind: "landingGroup", value: g } });
      const empty = !L.state().rows.length;
      ok(rep.landed && (rep.visible || empty) && same(L.state().groups, [g]), `a .landingGroup ${g} dive shows only that group${empty ? " (no rows: lands on the pane)" : " and lands visible"}`, JSON.stringify(rep));
    }

    // The owner's place survives a capture and restore.
    L.clear(); L.setFilter({ groups: ["worsening", "flat"] }); if (L.state().rows[0]) L.focus(L.state().rows[0]);
    const before = L.state(), snap = A.snapshot();
    L.clear();
    const restored = A.restore(snap);
    ok(restored && L.state().focus === before.focus && same(L.state().groups, before.groups), "capture and restore keep the open row and the groups", `${before.focus} -> ${L.state().focus}`);
    L.clear();
  }

  async function driveLedger() {
    const L = A.ledger;
    A.command("pane:ledger");
    await wait(30);
    const sec = A.store.get("ledger");
    const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);
    const sortObj = (o) => Object.fromEntries(Object.entries(o).sort());
    const body = () => document.body;
    const entry = (id) => document.querySelector(`.ldg-entry[data-id="${CSS.escape(id)}"]`);

    // Rows and chip counts equal Swift's for twelve filter states.
    for (const x of expected.ledgerStates || []) {
      L.setFilter(x.filter);
      const s = L.state(), cc = L.chipCounts();
      ok(same(s.rows, x.ids) && same(sortObj(cc.states), sortObj(x.states)) && same(sortObj(cc.kinds), sortObj(x.kinds)),
        `rows and chip counts equal Swift's for "${x.name}"`, `${s.rows.length} rows, want ${x.ids.length}; states ${JSON.stringify(sortObj(cc.states))} want ${JSON.stringify(sortObj(x.states))}`);
    }
    if (!(expected.ledgerStates || []).length) out.push("FAIL no ledgerStates in the fixture");
    L.clear();

    // Today's key map (Probe.swift's): j j k return esc / f, each one moves something.
    body().focus();
    let moved = false;
    for (const k of ["j", "j", "k", "Enter", "Escape", "/", "f"]) {
      const before = JSON.stringify({ ...L.state(), focus: document.activeElement?.id ?? "" });
      key(k, k === "f" ? body() : document.activeElement || body());
      const after = JSON.stringify({ ...L.state(), focus: document.activeElement?.id ?? "" });
      const changed = before !== after;
      const atEnd = k === "j" && moved && !changed;
      if (k === "j" && changed) moved = true;
      ok(changed || atEnd, `key ${k === "Enter" ? "return" : k === "Escape" ? "esc" : k} on Ledger`, `${before} -> ${after}`);
      if (k === "/") document.activeElement.blur();
    }
    L.clear(); body().focus();

    // Return opens the cursor row and esc closes it; a second esc clears the filters and stays on Ledger (E15).
    key("j", body()); key("Enter", body());
    const opened = L.state().expanded;
    ok(opened === L.state().rows[1] && !!document.querySelector(`.ldg-entry[data-id="${CSS.escape(opened)}"] .ldg-detail`), "return opens the cursor row's detail", opened);
    L.setFilter({ states: ["fresh"] }); L.expand(L.state().rows[0]);
    key("Escape", body()); const e1 = L.state();
    key("Escape", body()); const e2 = L.state();
    ok(e1.expanded === null && e1.states.length === 1 && e2.states.length === 0 && !document.querySelector(".pane-ledger").hidden,
      "esc closes the open row, then clears the filters, and never leaves the pane", JSON.stringify([e1.expanded, e1.states, e2.states]));

    // Typing in search keeps focus; esc in the field leaves it with the text kept.
    key("/", body());
    const q = document.activeElement;
    ok(q?.id === "ldg-q", "/ focuses the Ledger search");
    q.value = "re"; q.dispatchEvent(new Event("input", { bubbles: true }));
    ok(document.activeElement === q && L.state().search === "re", "typing in search keeps the field focused", `${L.state().rows.length} rows for "re"`);
    key("Escape", q); const c1 = L.state().search === "" && document.activeElement === q;
    key("Escape", q);
    ok(c1 && document.activeElement !== q, "esc in the search clears it, and a second esc leaves it");
    L.clear();

    // Column, state, age-bar and age tooltips, as today's table carries them.
    const tips = Object.fromEntries([...document.querySelectorAll(".ldg-book .tbl-h")].map((c) => [c.dataset.col, c.title]));
    ok(tips.state === "Fresh, stale, dead, idle or retired" && tips.written === "When the source last wrote" && tips.read === "When its consumer last read it"
      && tips.events === "Events in the 28-day window" && tips.consumer === "What reads the source", "column tooltips match today's", JSON.stringify(tips));
    // A source that has never written has no time to show, so the first row that has one.
    const firstRow = [...document.querySelectorAll(".ldg-row")].find((r) => r.querySelector(".col-written .ldg-age")?.title);
    const stamp = firstRow?.querySelector(".ldg-stamp"), bar = firstRow?.querySelector(".ldg-bar"), age = firstRow?.querySelector(".col-written .ldg-age");
    ok(/^(fresh|stale|dead|idle|retired): ./.test(stamp?.title ?? "") && bar?.title === "Age of the last write, log scale" && /^Written \w{3} \d{1,2} \w{3} \d\d:\d\d$/.test(age?.title ?? ""),
      "state, age-bar and written-time tooltips present", `${stamp?.title} | ${bar?.title} | ${age?.title}`);

    // The open row's detail: its facts, the stream path with copy, the id chip, Open in Claude.
    const withPath = sec.sources.find((s) => s.path) ?? sec.sources[0];
    L.expand(withPath.id);
    const det = entry(withPath.id)?.querySelector(".ldg-detail");
    const labels = [...(det?.querySelectorAll(".fields dt") ?? [])].map((d) => d.textContent);
    ok(["reason", "consumer", "cadence", "written"].every((l) => labels.includes(l)) && (!withPath.path || labels.includes("stream")),
      "the open row shows reason, consumer, cadence, written and stream", labels.join(", "));
    let n = mark();
    det?.querySelector('[data-act="copy-stream"]')?.click();
    if (withPath.path) ok(since(n).some((a) => a.action === "copy" && a.args.text === withPath.path), "the stream path copies", withPath.path);
    n = mark();
    det?.querySelector(".idchip-open")?.click();
    ok(since(n).some((a) => a.action === "openId" && a.args.id === withPath.id), "the id chip sends openId with the source id", JSON.stringify(since(n)[0] ?? null));
    n = mark();
    det?.querySelector('[data-act="oic-copy"]')?.click();
    await until(() => since(n).some((a) => a.action === "copy"));
    const asked = since(n).find((a) => a.action === "openInClaude"), copied = since(n).find((a) => a.action === "copy");
    ok(asked?.args.kind === "source" && asked?.args.id === withPath.id && !!copied?.args.text, "Open in Claude asks Swift for the source's command and copies it", JSON.stringify(asked?.args ?? null));
    L.clear();

    // Highlights open a row; a .source dive to a row a filter hides clears the filters and lands visible; .sourceState sets one chip.
    if (sec.busiest) {
      document.querySelector('.ldg-high [data-act="busiest"]').click();
      ok(L.state().expanded === sec.busiest.id, "the busiest highlight opens its row", sec.busiest.id);
    }
    const last = sec.sources[sec.sources.length - 1];
    L.setFilter({ states: [last.health === "fresh" ? "dead" : "fresh"], search: "zzz" });
    const rep = await A.dive({ pane: "ledger", scope: { kind: "source", value: last.id } });
    ok(rep.landed && rep.visible && rep.selected === last.id && L.state().states.length === 0 && L.state().search === "",
      "a .source dive clears the filters, opens the row and lands visible", JSON.stringify(rep));
    for (const hh of sec.healths) {
      const r2 = await A.dive({ pane: "ledger", scope: { kind: "sourceState", value: hh } });
      ok(r2.landed && r2.visible && same(L.state().states, [hh]) && L.state().expanded === null, `a .sourceState ${hh} dive shows only ${hh} and lands visible`, JSON.stringify(r2));
    }
    if (sec.retired.length) {
      const rr = await A.dive({ pane: "ledger", scope: { kind: "source", value: sec.retired[0].id } });
      ok(rr.visible && L.state().states.includes("retired"), "a .source dive to a retired source shows the retired rows", JSON.stringify(rr));
    }
    L.clear();

    // The retired line shows them, dimmed. Today's record may retire nothing, so a stand-in
    // section retires its last source for this check, and the real one goes back after.
    if (!sec.retired.length) ok(!document.querySelector('[data-act="show-retired"]'), "no retired line when nothing is retired");
    const seq = A.store.seqOf("ledger");
    const gone = sec.sources[sec.sources.length - 1];
    const stand = sec.retired.length ? sec : { ...sec, sources: sec.sources.slice(0, -1), retired: [{ ...gone, health: "retired", dim: true }],
      retiredNote: `1 retired source collapsed: ${gone.id}` };
    if (stand !== sec) A.store.apply("ledger", seq + 1, stand);
    L.clear();
    const ret = document.querySelector('[data-act="show-retired"]');
    const hiddenBefore = stand.retired.every((s) => !entry(s.id));
    ret?.click();
    const dimmed = stand.retired.every((s) => entry(s.id)?.querySelector(".ldg-row.dim"));
    ok(!!ret && hiddenBefore && L.state().states.includes("retired") && dimmed, "retired sources stay collapsed until the retired line shows them, dimmed",
      `${stand.retired.map((s) => s.id).join(", ")}${stand === sec ? "" : " (stand-in)"}`);
    if (stand !== sec) A.store.apply("ledger", seq + 2, sec);
    L.clear();

    // The owner's place survives a capture and restore (close and reopen, without the window).
    L.setFilter({ kinds: ["lane"] }); L.expand(L.state().rows[0]);
    const want = L.state();
    const snap = A.snapshot();
    L.clear();
    // Restored through the same path a reopen takes.
    const restored = A.restore(snap);
    const got = L.state();
    ok(restored && got.expanded === want.expanded && same(got.kinds, want.kinds), "capture and restore keep the open row and the filters", `${want.expanded} ${JSON.stringify(want.kinds)} -> ${got.expanded} ${JSON.stringify(got.kinds)}`);

    // A pane left behind keeps its place too, and draws nothing until it is shown again.
    L.clear(); L.setFilter({ kinds: want.kinds });
    A.command("pane:flow");
    const away = A.snapshot();
    let drawn = 0;
    const seen = new MutationObserver((m) => { drawn += m.length; });
    seen.observe(document.querySelector(".pane-ledger"), { childList: true, subtree: true, characterData: true });
    A.store.apply("ledger", A.store.seqOf("ledger") + 1, structuredClone(sec));
    await wait(30);
    seen.disconnect();
    ok(drawn === 0, "a hidden pane draws nothing when its data arrives", `${drawn} changes`);
    A.command("pane:ledger"); L.clear(); A.command("pane:flow");
    A.restore(away);
    ok(A.pane() === "flow", "a reopen lands on the pane that was open", A.pane());
    A.command("pane:ledger");
    ok(same(L.state().kinds, want.kinds), "a pane visited before the last one keeps its filters through a reopen", `${JSON.stringify(want.kinds)} -> ${JSON.stringify(L.state().kinds)}`);
    L.clear();
  }
  /**
   * A live look change. The Flow and Patterns journeys run under the look the page starts in, again
   * after Settings switches to another built look, and again after it switches back: each run must
   * pass the same checks, the owner's place must survive each switch, the old look's parts must be
   * gone (one pane of each kind, the same number of size watches as before, no animation running).
   * The other look is `#to=<id>`, else the first other look Settings offers.
   */
  async function driveSwitch() {
    const H = new URLSearchParams(location.hash.slice(1));
    const start = A.looks.theme();
    A.command("pane:settings");
    await wait(60);
    const offered = () => A.settings.state().looks.filter((l) => l.enabled).map((l) => l.id);
    const to = H.get("to") || offered().find((id) => id !== start);
    if (!to) { out.push("FAIL no second built look to switch to"); return; }
    const running = () => Object.values(A.stats.animations).reduce((a, b) => a + b, 0);
    const kinds = () => ["flow", "patterns", "landing"].map((id) => document.querySelectorAll(`.pane-${id}`).length);

    /** The journeys, from Flow, with the verdict and name of every check. */
    const journey = async () => {
      A.command("pane:flow");
      const names = [];
      const lines = [...await window.__drive("flow", expected, { names }), ...await window.__drive("patterns", expected, { names })];
      return { names, fails: lines.filter((l) => l.startsWith("FAIL")), lines };
    };
    /** Settings' look tile, the way the owner switches; resolves once the new look is mounted. */
    const pick = async (id) => {
      A.command("pane:settings");
      await wait(30);
      document.querySelector(`.st-picks [data-theme="${id}"]`)?.click();
      for (let i = 0; i < 100 && A.looks.theme() !== id; i++) await wait(25);
      await A.looks.settled();
      await A.looks.ready();
      await wait(120);
    };
    /** Puts a card open on a pattern under a category filter and a cycle picked, to see them survive. */
    const place = async () => {
      const sec = A.store.get("patterns");
      const cat = sec.categories[0];
      const id = sec.nodes.find((x) => x.category === cat).id;
      A.command("pane:patterns");
      await A.patterns.whenLaid();
      A.patterns.setFilter({ cats: [cat] });
      A.patterns.select(id);
      A.patterns.settle();
      A.command("pane:flow");
      A.flow.pick(expected.ordinaryCycle);
      A.command("pane:settings");
      return { id, cat, picked: expected.ordinaryCycle };
    };

    const runs = [];
    const steps = [{ look: start }, { look: to }, { look: start }];
    for (const [i, step] of steps.entries()) {
      if (i > 0) {
        const kept = await place();
        await pick(step.look);
        const P = A.patterns.state();
        ok(A.looks.theme() === step.look && document.documentElement.dataset.theme === step.look && document.getElementById("skin").getAttribute("href").includes(`themes/${step.look}/`),
          `Settings switches to ${step.look}: look, data-theme and skin follow`, `${A.looks.theme()} ${document.getElementById("skin").getAttribute("href")}`);
        ok(P.sel === kept.id && same(P.cats, [kept.cat]) && A.flow.state().picked === kept.picked,
          `after the switch to ${step.look} the open pattern, its filter and the picked cycle are kept`, JSON.stringify([P.sel, P.cats, A.flow.state().picked]));
        ok(same(kinds(), [1, 1, 1]), "one Flow, one Patterns and one Landing pane stand: the old look's panes are gone", JSON.stringify(kinds()));
        ok(running() === 0, "no animation is running after the switch", JSON.stringify(A.stats.animations));
        steps[i].watches = A.watches();
      } else {
        A.command("pane:settings");
        await wait(60);
        steps[0].watches = A.watches();
      }
      const r = await journey();
      A.command("pane:settings");
      await wait(60);
      runs.push({ look: step.look, ...r });
      ok(!r.fails.length, `the Flow and Patterns journeys pass under ${step.look}: ${r.names.length} checks`, r.fails.slice(0, 3).join(" | "));
    }
    const pass = (r) => r.names.filter((x) => x.startsWith("PASS"));
    ok(same(pass(runs[0]), pass(runs[1])) && same(pass(runs[0]), pass(runs[2])),
      `the journeys print the same ${pass(runs[0]).length} PASS lines under ${start}, ${to} and ${start} again`,
      `${pass(runs[0]).length} / ${pass(runs[1]).length} / ${pass(runs[2]).length}`);
    ok(steps[2].watches === steps[0].watches, `the same number of size watches before and after the round trip (${start} ${steps[0].watches}, ${to} ${steps[1].watches}, ${start} ${steps[2].watches})`,
      `${steps.map((x) => x.watches)}`);
    await wait(3200);
    ok(running() === 0, "no animation is left running after the last journey", JSON.stringify(A.stats.animations));
    A.command("pane:flow");
  }
  /**
   * A look change that lands while Patterns, then Flow, is the pane in view (Swift pushing the
   * preference, not the owner standing in Settings): nothing throws or logs an error, the pane in
   * view stays in view with its place, one pane of each kind stands, and a section that arrives
   * while the panes are being rebuilt reaches the new Flow pane. The look to change to is
   * `#to=<id>`, else the first other look Settings offers; each pane is changed there and back.
   */
  async function driveSwitchShown() {
    const H = new URLSearchParams(location.hash.slice(1));
    const start = A.looks.theme();
    A.command("pane:settings");
    await wait(60);
    const to = H.get("to") || A.settings.state().looks.filter((l) => l.enabled).map((l) => l.id).find((id) => id !== start);
    if (!to) { out.push("FAIL no second built look to switch to"); return; }
    const errors = [];
    const onErr = (e) => errors.push(String(e.message || e.reason || e));
    const consoleError = console.error;
    window.addEventListener("error", onErr);
    window.addEventListener("unhandledrejection", onErr);
    console.error = (...a) => { errors.push(a.map(String).join(" ")); consoleError.apply(console, a); };
    const kinds = () => ["flow", "patterns", "landing"].map((id) => document.querySelectorAll(`.pane-${id}`).length);
    const panes = document.getElementById("panes");
    let marker = 4000;

    /** Puts the pane in view and gives it a place worth keeping. */
    const place = async (shown) => {
      if (shown === "patterns") {
        A.command("pane:patterns");
        await A.patterns.whenLaid();
        const sec = A.store.get("patterns");
        const cat = sec.categories[0];
        const id = sec.nodes.find((x) => x.category === cat).id;
        A.patterns.setFilter({ cats: [cat] });
        A.patterns.select(id);
        A.patterns.settle();
        await wait(60);
        return { id, cat };
      }
      A.command("pane:flow");
      await wait(60);
      A.flow.pick(expected.ordinaryCycle);
      return { picked: expected.ordinaryCycle };
    };

    for (const shown of ["patterns", "flow"]) {
      for (const id of [to, start]) {
        const kept = await place(shown);
        const before = errors.length;
        // The map's canvases as they stand now: the look change must give their pixels back, not leave them to the garbage collector.
        const oldCanvases = shown === "patterns" ? [...document.querySelectorAll(".pane-patterns canvas")] : [];
        // A Flow section that lands as soon as the new Flow pane stands: the store's answer to a fetch that finished mid-change.
        let sent = 0;
        const watch = new MutationObserver((list) => {
          if (sent || !list.some((m) => [...m.addedNodes].some((n) => n.classList?.contains("pane-flow")))) return;
          sent = ++marker;
          const f = A.store.get("flow");
          A.store.apply("flow", A.store.seqOf("flow") + 1, { ...f, stages: f.stages.map((s, i) => (i ? s : { ...s, n: sent })) });
        });
        watch.observe(panes, { childList: true });
        // The tile is chosen in Settings (it draws its tiles on show), and the pane goes back in view before the preference's answer arrives.
        A.command("pane:settings");
        await wait(40);
        const tile = document.querySelector(`.st-picks [data-theme="${id}"]`);
        if (!tile) { out.push(`FAIL no Settings tile for ${id}`); watch.disconnect(); break; }
        tile.click();
        A.command(`pane:${shown}`);
        for (let i = 0; i < 100 && A.looks.theme() !== id; i++) await wait(25);
        await A.looks.settled();
        await A.looks.ready();
        await wait(150);
        watch.disconnect();
        const label = `${shown} in view, look changed to ${id}`;
        ok(A.looks.theme() === id && document.documentElement.dataset.theme === id, `${label}: the page wears the new look`, `${A.looks.theme()} ${document.documentElement.dataset.theme}`);
        ok(errors.length === before, `${label}: no error is thrown or logged`, errors.slice(before, before + 2).join(" | "));
        if (shown === "patterns") ok(oldCanvases.length === 2 && oldCanvases.every((c) => !c.isConnected && c.width === 0 && c.height === 0), `${label}: the old map's canvases are gone and hold no pixels`, oldCanvases.map((c) => `${c.width}x${c.height}${c.isConnected ? " attached" : ""}`).join(" "));
        const view = document.querySelector(`.pane-${shown}`);
        ok(A.pane() === shown && !!view && !view.hidden, `${label}: ${shown} is still the pane in view`, `${A.pane()} hidden ${view?.hidden}`);
        ok(same(kinds(), [1, 1, 1]), `${label}: one Flow, one Patterns and one Landing pane stand`, JSON.stringify(kinds()));
        if (shown === "patterns") {
          const P = A.patterns.state();
          ok(P.sel === kept.id && same(P.cats, [kept.cat]), `${label}: the open pattern and its filter are kept`, JSON.stringify([P.sel, P.cats]));
        } else {
          ok(A.flow.state().picked === kept.picked, `${label}: the picked cycle is kept`, String(A.flow.state().picked));
          const first = document.querySelector(".pane-flow .stage")?.getAttribute("aria-label") ?? "";
          ok(sent > 0 && first.includes(`: ${sent} `), `${label}: a section that lands while the panes are rebuilt reaches the new Flow pane`, `${sent} ${first}`);
        }
      }
    }
    window.removeEventListener("error", onErr);
    window.removeEventListener("unhandledrejection", onErr);
    console.error = consoleError;
    A.command("pane:flow");
  }
  /**
   * The landing chain, emptied and filled again (a record with no named findings, then one with
   * some): the rows come back in place of the "no named findings yet" line, under every look.
   */
  async function driveChainEmpty() {
    A.command("pane:flow");
    await wait(80);
    const full = A.store.get("flow");
    const rows = () => document.querySelectorAll('.pane-flow [data-id^="chain:"]').length;
    const note = () => /no named findings yet/.test(document.querySelector(".pane-flow .chain")?.textContent ?? "");
    const want = rows(), least = Math.min(6, full.chain.length);
    ok(want >= least && want > 0 && !note(), `${A.looks.theme()}: the chain shows at least ${least} rows to begin with`, `${want} rows, note ${note()}`);
    A.store.apply("flow", A.store.seqOf("flow") + 1, { ...full, chain: [] });
    await wait(60);
    ok(rows() === 0 && note(), "an empty chain shows the line in place of the rows", `${rows()} rows, note ${note()}`);
    A.store.apply("flow", A.store.seqOf("flow") + 1, full);
    await wait(60);
    ok(rows() === want && !note(), "the rows are back, and the line is gone, once findings return", `${rows()} rows, note ${note()}`);
    A.store.apply("flow", A.store.seqOf("flow") + 1, { ...full, chain: [] });
    A.store.apply("flow", A.store.seqOf("flow") + 1, full);
    await wait(60);
    ok(rows() === want && !note(), "emptied and filled again in one beat, the rows stand", `${rows()} rows, note ${note()}`);
    // The list grows with the window until every row sent is drawn, and shrinks back.
    // Virtual time holds back the resize watcher, so each size is followed by a fresh record.
    const pane = document.querySelector(".pane-flow .pane-scroll");
    const size = (px) => { pane.style.height = px; A.store.apply("flow", A.store.seqOf("flow") + 1, { ...full }); };
    size("4000px");
    await until(() => rows() === full.chain.length, 2000);
    ok(rows() === full.chain.length && pane.scrollHeight <= pane.clientHeight, "a tall window lists every finding it was sent", `${rows()} of ${full.chain.length}, ${pane.scrollHeight} px of rows in ${pane.clientHeight}`);
    size("400px");
    await until(() => rows() === least, 2000);
    ok(rows() === least, `a short one goes back to ${least}`, `${rows()} rows`);
    size("");
    await until(() => rows() === want, 2000);
    ok(rows() === want, "and the window's own size brings its own number back", `${rows()} rows, was ${want}`);
  }
  /**
   * The controls a look lays over the Patterns map (Survey's compass, Culture's objective turret):
   * each does what it says on the real map, and none is left behind when the look is changed.
   */
  async function driveControls() {
    const P = A.patterns;
    const look = A.looks.theme();
    const mount = { survey: ".survey-compass", culture: ".culture-turret" }[look];
    if (!mount) { out.push(`NOTE ${look} lays no controls over the map`); return; }
    A.command("pane:patterns");
    await P.whenLaid();
    await wait(80);
    ok(document.querySelectorAll(mount).length === 1, `one ${mount} stands on the map`, String(document.querySelectorAll(mount).length));
    const cam = () => P.state().cam;
    if (look === "survey") {
      const compass = document.querySelector(mount);
      // The newest summit by the compass's own rule: strength .7 or more, latest first sighting, strongest on a tie.
      let want = null;
      for (const n of P.graph().nodes) {
        if (n.strength < 0.7) continue;
        const seen = n.firstSeen ?? "", cur = want?.firstSeen ?? "";
        if (!want || seen > cur || (seen === cur && n.strength > want.strength)) want = n;
      }
      ok(!compass.hidden && !!want, "the compass shows once a summit exists", want?.id ?? "no summit");
      const needle = () => compass.querySelector("svg > g").getAttribute("transform");
      const n0 = needle();
      P.camera(cam().x + 400, cam().y, cam().k);
      A.command("zoomIn");
      await wait(40);
      ok(needle() !== n0, "the needle turns when the map moves", `${n0} -> ${needle()}`);
      compass.click();
      P.settle();
      await wait(40);
      ok(P.state().sel === want.id, "a click opens the newest summit", `${P.state().sel} want ${want.id}`);
    } else {
      const btn = [...document.querySelectorAll(`${mount} button`)];
      ok(btn.length === 3, "the turret has three objectives", String(btn.length));
      A.command("fit");
      P.settle();
      await wait(40);
      const fit = cam().k;
      const pressed = () => btn.map((b) => b.getAttribute("aria-pressed") === "true");
      ok(same(pressed(), [true, false, false]), "at the fit the 4x objective is the one in use", JSON.stringify(pressed()));
      for (const [i, power] of [[1, 2.5], [2, 8], [0, 1]]) {
        btn[i].click();
        await wait(40);
        const want = Math.min(6, fit * power);
        ok(Math.abs(cam().k - want) < 1e-3 * want, `${btn[i].textContent} sets the zoom to ${power} times the fit`, `${cam().k.toFixed(3)} want ${want.toFixed(3)}`);
      }
      ok(same(pressed(), [true, false, false]), "going back to 4x marks 4x again", JSON.stringify(pressed()));
    }
    P.clear();
    // Change the look the way Settings does: the old look's controls are gone.
    const to = new URLSearchParams(location.hash.slice(1)).get("to") || "librarium";
    A.command("pane:settings");
    await wait(60);
    document.querySelector(`.st-picks [data-theme="${to}"]`)?.click();
    for (let i = 0; i < 100 && A.looks.theme() !== to; i++) await wait(25);
    await A.looks.settled();
    await A.looks.ready();
    await wait(120);
    ok(A.looks.theme() === to && document.querySelectorAll(mount).length === 0, `after the switch to ${to} no ${mount} is left`, `${A.looks.theme()} ${document.querySelectorAll(mount).length}`);
  }
  /**
   * The selection camera: opening any pattern leaves its whole category on screen, whatever the
   * category's size, as measured in the page after the camera has landed.
   */
  async function driveCamera() {
    const P = A.patterns;
    A.command("pane:patterns");
    await P.whenLaid();
    await wait(50);
    const g = P.graph();
    let clipped = 0, example = "";
    for (const n of g.nodes) {
      P.select(n.id);
      P.settle();
      const { cam } = P.state();
      const region = g.nodes.filter((m) => m.category === n.category);
      const seen = region.filter((m) => { const x = (m.x - cam.x) * cam.k + cam.W / 2, y = (m.y - cam.y) * cam.k + cam.H / 2; return x >= 0 && x <= cam.W && y >= 0 && y <= cam.H; }).length;
      if (seen < region.length) { clipped++; example ||= `${n.id} (${seen}/${region.length} visible)`; }
    }
    const { cam } = P.state();
    ok(clipped === 0, `opening any of ${g.nodes.length} patterns keeps its whole category in view, ${cam.W}x${cam.H} map`, clipped ? `${clipped} clip, e.g. ${example}` : "");
    P.select(null);
    P.clear();
  }

  /** At every text size, the pointer on a mark lights that mark. */
  async function driveMapPointer() {
    const P = A.patterns, was = A.store.get("prefs")?.scale ?? "M", bad = [];
    A.command("pane:patterns"); await P.whenLaid();
    const ids = A.store.get("patterns").nodes.slice(0, 12).map((n) => n.id);
    for (const size of ["XS", "XL", was]) {
      document.querySelector(`.side-foot [data-pref="ui.scale"][data-value="${size}"]`)?.click(); await wait(400); P.clear(); P.settle();
      for (const id of ids) { P.hoverAt(...P.nodeAt(id)); if (P.hovered() !== id) bad.push(`${size} ${id} lit ${P.hovered()}`); }
    }
    ok(!bad.length, "the pointer on a pattern lights that pattern at the smallest, largest and usual size", bad.slice(0, 3).join("; "));
  }

  async function drivePatterns() {
    await driveMapPointer();
    const P = A.patterns;
    A.command("pane:patterns");
    await P.whenLaid();
    await wait(50);
    const sec = A.store.get("patterns");
    const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);
    const sortObj = (o) => Object.fromEntries(Object.entries(o).sort());
    const body = () => document.body;

    // Rows and chip counts equal Swift's for twelve filter states.
    for (const x of expected.patternStates || []) {
      P.setFilter(x.filter);
      const st = P.state(), cc = P.chipCounts();
      ok(same(st.rows, x.ids) && same(sortObj(cc.cats), sortObj(x.cats)) && same(sortObj(cc.trends), sortObj(x.trends)),
        `rows and chip counts equal Swift's for "${x.name}"`, `${st.rows.length} rows, want ${x.ids.length}`);
    }
    if (!(expected.patternStates || []).length) out.push("FAIL no patternStates in the fixture");
    P.clear();

    // The third member of a real group of three or more: its card lists the whole group and its hypothesis.
    const group = sec.associations.find((a) => a.members.length >= 3);
    if (group) {
      const third = group.members[2];
      document.querySelector(`.desk-list .prow[data-id="${CSS.escape(third)}"]`).click();
      await wait(20);
      const card = document.querySelector(`.desk-card .icard[data-id="${CSS.escape(third)}"]`);
      const x = document.querySelector(`.desk-card .xref[data-assoc="${CSS.escape(group.id)}"]`);
      const listed = x ? [...x.querySelectorAll(".mem")].map((m) => m.dataset.id) : [];
      const others = group.members.filter((m) => m !== third);
      ok(!!card && !!x && x.querySelector(".hy").textContent === group.hypothesis.replace(/\s*—\s*/g, ", ") && others.every((m) => listed.includes(m)),
        "the third member's card lists the whole group and its hypothesis", `${group.id}: ${group.members.length} members, listed ${listed.length} others`);
      const nb = P.state().neighbours;
      ok(others.every((m) => nb.includes(m)), "its neighbours include every other member of the group", `${others.filter((m) => !nb.includes(m)).length} missing of ${others.length}`);
    } else out.push("FAIL no association with three or more members in the record");

    // In the search box: return alone opens the best match; down, down, return opens the second.
    {
      P.clear(); body().focus(); key("/", body());
      const box = document.activeElement, type = (v) => { box.value = v; box.dispatchEvent(new Event("input", { bubbles: true })); };
      type("e"); const best = P.state().rows[0]; key("Enter", box); const one = P.state().sel;
      P.clear(); box.focus(); type("e"); const second = P.state().rows[1];
      key("ArrowDown", box); key("ArrowDown", box); key("Enter", box); const two = P.state().sel;
      ok(!!best && one === best && !!second && two === second, "return in the Patterns search opens the best match, and after down, down the second", `${one}, ${two}`);
      P.clear(); box.blur();
    }

    // With a filter on, rank 8, Return, then j: the card shows rank 9 of the filtered list.
    const big = (expected.patternStates || []).find((x) => x.ids.length >= 9 && x.filter.cats.length);
    if (big) {
      P.clear(); P.setFilter(big.filter); P.setCursor(-1); body().focus();
      for (let i = 0; i < 8; i++) key("j", body());
      key("Enter", body());
      const s8 = P.state().sel;
      key("j", body());
      const s9 = P.state();
      const cardId = document.querySelector(".desk-card .icard")?.dataset.id;
      ok(s8 === big.ids[7] && s9.sel === big.ids[8] && cardId === big.ids[8] && s9.cursorId === big.ids[8],
        `with "${big.name}" on, rank 8, return, j: the card shows rank 9 of the filtered list`, `${s8 === big.ids[7]} then ${cardId}`);

      // Arrows walk the open card's neighbours and leave the list cursor where it was.
      if (group && !P.state().neighbours.length) { P.select(group.members[2]); P.setCursor(8); }
      const before = P.state();
      let moved = null;
      for (const k of ["ArrowRight", "ArrowDown", "ArrowLeft", "ArrowUp"]) { key(k, body()); if (P.state().sel !== before.sel) { moved = P.state(); break; } }
      if (moved) ok(before.neighbours.includes(moved.sel) && moved.cursor === before.cursor, "arrows walk to a neighbour without moving the list cursor",
        `${before.sel} -> ${moved.sel}, cursor ${before.cursor} -> ${moved.cursor}`);
      else out.push(`NOTE rank 9 has no neighbour in any direction; arrow walk not exercised`);
    } else out.push("FAIL no filter state with nine rows");

    // A dimmed mark, filtered out, still opens its card on click.
    P.clear(); P.setFilter({ cats: [sec.categories[0]] });
    const dim = sec.nodes.find((n) => n.category !== sec.categories[0]);
    const gn = P.graph().nodes[P.graph().byId.get(dim.id)];
    P.camera(gn.x, gn.y, 1.6);
    await wait(20);
    const [cx, cy] = P.nodeAt(dim.id);
    const over = document.querySelector(".pt-over");
    ptr("pointerdown", over, cx, cy); ptr("pointerup", over, cx, cy);
    await wait(20);
    ok(P.state().sel === dim.id && !P.state().rows.includes(dim.id) && !!document.querySelector(`.desk-card .icard[data-id="${CSS.escape(dim.id)}"]`),
      "a dimmed mark is clickable and opens its card", `${P.state().sel} (${dim.category} under ${sec.categories[0]})`);

    // Keys: / focuses search; the esc ladder; f.
    P.clear(); body().focus();
    key("/", body());
    ok(document.activeElement?.id === "pt-q", "/ focuses the search field");
    const q = document.activeElement;
    q.value = "verif"; q.dispatchEvent(new Event("input", { bubbles: true }));
    q.value = "verify"; q.dispatchEvent(new Event("input", { bubbles: true }));
    ok(document.activeElement === q && q.isConnected && P.state().search === "verify" && P.state().rows.length > 0,
      "typing in search keeps the field focused and filters the list", `${P.state().rows.length} rows for "verify"`);
    key("Escape", q); const c1 = P.state().search === "" && document.activeElement === q;
    key("Escape", q);
    ok(c1 && document.activeElement !== q, "esc in the search clears it, and a second esc leaves it");
    P.clear();
    document.activeElement.blur();
    P.setFilter({ search: "a", cats: [sec.categories[0]] });
    P.select(P.state().rows[0]);
    key("Escape", body()); const e1 = P.state();
    key("Escape", body()); const e2 = P.state();
    key("Escape", body()); const e3 = P.state();
    ok(e1.search === "" && e1.sel && e2.sel === null && e2.cats.length === 1 && e3.cats.length === 0,
      "esc clears the search, then the open card, then the filters", `${JSON.stringify([e1.search, !!e1.sel, e2.sel, e2.cats, e3.cats])}`);
    key("f", body()); const f1 = P.state().cats; key("f", body()); const f2 = P.state().cats;
    ok(same(f1, [sec.categories[0]]) && f2.length === 0, "f toggles the first category", `${f1} then ${f2}`);

    // Zoom commands move the camera.
    A.command("fit"); P.settle();
    const k0 = P.state().cam.k; A.command("zoomIn"); const k1 = P.state().cam.k; A.command("zoomOut"); A.command("zoomOut"); const k2 = P.state().cam.k;
    A.command("fit"); P.settle(); const k3 = P.state().cam.k;
    ok(k1 > k0 && k2 < k1 && Math.abs(k3 - k0) < 1e-6, "zoom in, zoom out and fit change the camera", `${k0.toFixed(3)} -> ${k1.toFixed(3)} -> ${k2.toFixed(3)} -> fit ${k3.toFixed(3)}`);

    // Layout: stored by id, keyed on what decides it.
    const k = P.layoutKey(sec);
    const rev = { ...sec, nodes: sec.nodes.slice().reverse() };
    const posA = P.layoutOf(sec), posB = P.layoutOf(rev);
    ok(P.layoutKey(rev) === k && sec.nodes.every((n) => same(posA[n.id], posB[n.id])), "reordering the record's pattern rows keeps the key and every id's position");
    const moved1 = { ...sec, nodes: sec.nodes.map((n, i) => (i === 0 ? { ...n, category: n.category === "domain" ? "approach" : "domain" } : n)) };
    ok(P.layoutKey(moved1) !== k, "changing one node's category changes the layout key", `${k} -> ${P.layoutKey(moved1)}`);
    ok(/^[0-9a-f]{12}$/.test(k) && A.stats.layout?.key === k, "the map's layout is stored under its key", JSON.stringify(A.stats.layout));

    // A hover sweep repaints the overlay only.
    P.clear(); A.command("fit"); P.settle();
    const r = over.getBoundingClientRect();
    const m0 = A.stats.draws.patterns?.main ?? 0, o0 = A.stats.draws.patterns?.over ?? 0;
    let moves = 0;
    for (let y = r.top + 10; y < r.bottom - 10; y += 23) for (let x = r.left + 10; x < r.right - 10; x += 9) {
      over.dispatchEvent(new PointerEvent("pointermove", { bubbles: true, clientX: x, clientY: y, buttons: 0, pointerId: 1 })); moves++;
    }
    const m1 = A.stats.draws.patterns?.main ?? 0, o1 = A.stats.draws.patterns?.over ?? 0;
    ok(m1 === m0 && o1 - o0 <= moves && o1 > o0, "a hover sweep leaves the main layer alone and draws the overlay at most once per move",
      `${moves} moves: main ${m0} -> ${m1}, overlay ${o0} -> ${o1}`);
    over.dispatchEvent(new PointerEvent("pointerleave", { bubbles: true }));
    // A resize queued by the last filter change may take one frame; let it land, then watch.
    await wait(500);
    const f0 = A.stats.frames; await wait(2000);
    ok(A.stats.frames === f0, "no frames run while the map is still", `${f0} -> ${A.stats.frames} over 2 s`);

    // A dive to a pattern a filter hides clears the filter, opens it and brings it into view.
    const target = sec.nodes.find((n) => n.category !== sec.categories[0]);
    P.setFilter({ cats: [sec.categories[0]] });
    const rep = await A.dive({ pane: "patterns", scope: { kind: "pattern", value: target.id } });
    ok(rep.landed && rep.visible && rep.selected === target.id && P.state().cats.length === 0, "a .pattern dive to a filtered-out pattern clears filters and lands visible", JSON.stringify(rep));
    const keep = sec.nodes.find((n) => n.category === sec.categories[0]);
    P.setFilter({ cats: [sec.categories[0]] });
    const rep2 = await A.dive({ pane: "patterns", scope: { kind: "pattern", value: keep.id } });
    ok(rep2.visible && P.state().cats.length === 1, "a .pattern dive keeps filters that still show the pattern", JSON.stringify(rep2));
    P.clear();
  }

  try {
    // Headlines are the record's stage numbers, for no range, a range and an empty one.
    for (const r of expected.flowRanges) {
      if (r.range) await F.setRange(r.range.from, r.range.to); else F.clear();
      await wait(30);
      const want = r.stages.map((s) => s.n), got = heads();
      ok(JSON.stringify(want) === JSON.stringify(got), `headlines equal flow.stages for ${r.name}`, `want ${want.join(",")} got ${got.join(",")}`);
    }
    F.clear();
    document.body.focus();

    let n = mark();
    key("j", document.body); const p1 = F.state().picked;
    key("j", document.body); const p2 = F.state().picked;
    key("k", document.body); const p3 = F.state().picked;
    ok(p1 && p2 && p1 !== p2 && p3 === p1, "j k move the picked cycle", `${p1} -> ${p2} -> ${p3}`);

    F.clear(); F.pick(expected.ordinaryCycle); n = mark();
    key("Enter", document.body);
    ok(F.state().picked === expected.ordinaryCycle && !native(n), "return on an ordinary cycle loads it without diving", `picked ${F.state().picked}, dive ${JSON.stringify(native(n)?.args ?? null)}`);

    if (expected.readerRun) {
      F.pick(expected.readerRun); n = mark();
      key("Enter", document.body);
      const a = since(n).find((x) => (x.action === "nav.pane" || x.action === "nav.native") && x.args.pane === "reader");
      const rs = A.reader?.state();
      ok(a?.action === "nav.pane" && !!rs?.run, "return on a reader run dives to the page's Reader, on that run", `${a ? `${a.action} ${a.args.pane}` : "nothing"}, run ${rs?.run}`);
      A.command("pane:flow");
    } else out.push("NOTE no reader run in the track's week: Return on a reader run not exercised");

    F.pick(expected.ordinaryCycle); key("Escape", document.body);
    let s = F.state();
    ok(!s.picked && s.cursor === -1 && !s.range, "esc after a selection clears range, cycle and cursor");

    const lines = document.querySelectorAll(".track .slip-row .line");
    const a0 = lines[1].getBoundingClientRect(), a1 = lines[3].getBoundingClientRect();
    const track = document.querySelector(".track");
    n = mark();
    ptr("pointerdown", track, a0.left + 6, a0.top + 6);
    ptr("pointermove", track, a0.left + 40, a0.top + 6);
    ptr("pointermove", track, a1.left + a1.width / 2, a1.top + 6);
    ptr("pointerup", track, a1.left + a1.width / 2, a1.top + 6);
    await wait(30);
    s = F.state();
    ok(!!s.range && since(n).some((x) => x.action === "setFlowRange"), "a drag across the week picks a range and asks Swift to re-count it",
      s.range ? `${new Date(s.range.from).toISOString()} to ${new Date(s.range.to).toISOString()}` : "no range");
    key("Escape", document.body);
    s = F.state();
    ok(!s.range && !s.picked && s.cursor === -1, "esc after a drag clears range, cycle and cursor");

    // Tab order: one stop per group, so Tab reaches the stages, then the chain.
    const stageStops = [...document.querySelectorAll(".flow-hero .stage")].filter((b) => b.tabIndex === 0);
    const chainStops = [...document.querySelectorAll(".pane-flow .chain [data-cell]")].filter((c) => c.getAttribute("tabindex") === "0");
    ok(stageStops.length === 1 && chainStops.length === 1, "tab reaches the stages and the chain, one stop each", `${stageStops.length} stage stop, ${chainStops.length} chain stop`);

    F.focusStages();
    let st = document.activeElement;
    n = mark();
    key("Enter", st);
    // Signals opens Ledger: on the page once Ledger is drawn here, natively before.
    const sa = since(n).find((a) => (a.action === "nav.native" || a.action === "nav.pane") && a.args.pane === "ledger");
    ok(st?.dataset.stage === "signals" && !!sa, "a focused stage dives on return", `${st?.dataset.stage} -> ${sa ? `${sa.action} ${sa.args.pane}` : "nothing"}`);
    if (sa?.action === "nav.pane") { A.command("pane:flow"); F.focusStages(); st = document.activeElement; }
    key("ArrowRight", st);
    ok(document.activeElement?.dataset.stage === "patterns", "arrows move between stages", document.activeElement?.dataset.stage);

    F.focusChain();
    const r0 = document.activeElement?.closest("[data-row]")?.dataset.row;
    key("ArrowDown");
    const r1 = document.activeElement?.closest("[data-row]")?.dataset.row;
    key("ArrowUp");
    const r2 = document.activeElement?.closest("[data-row]")?.dataset.row;
    ok(r0 === "0" && r1 === "1" && r2 === "0", "down and up move between chain rows", `${r0} -> ${r1} -> ${r2}`);

    // Reader and Landing are drawn on the page now, so every chain cell lands here (nav.pane), and the
    // destination pane shows what the cell named; an awaiting cell opens its page outside.
    const want = {
      answered: (a) => a?.action === "nav.pane" && a.args.pane === "landing",
      awaiting: (a) => a?.action === "openURL" && /^https?:/.test(a.args.url),
      "page-closed": (a, row) => a?.action === "nav.pane" && a.args.pane === "reader" && A.reader.state().expanded === row?.dataset.cluster,
      "never-paged": (a, row) => a?.action === "nav.pane" && a.args.pane === "reader" && A.reader.state().expanded === row?.dataset.cluster,
    };
    const flowRows = A.store.get("flow")?.chain ?? [];
    for (const [state, test] of Object.entries(want)) {
      A.command("pane:flow");
      const cell = document.querySelector(`.pane-flow .chain .chole.st-${state}`);
      if (!cell) { out.push(`NOTE no ${state} row in this record: its destination not exercised`); continue; }
      const row = flowRows[+cell.dataset.row];
      const holder = { dataset: { cluster: row?.landing?.dest?.dive?.scope?.value } };
      cell.focus();
      n = mark();
      key("Enter", cell);
      const a = since(n).find((x) => x.action === "nav.pane" || x.action === "nav.native" || x.action === "openURL");
      ok(test(a, holder), `return on the ${state} landing cell follows its destination`, JSON.stringify(a ?? null));
    }
    A.command("pane:flow");
    const loose = [...document.querySelectorAll(".pane-flow .chain .ceff.none")];
    if (loose.length) {
      loose[0].focus?.();
      ok(loose.every((c) => !c.hasAttribute("tabindex") && c.tagName !== "BUTTON") && document.activeElement !== loose[0],
        "a cell with nothing to count is not focusable", `${loose.length} such cells`);
    } else out.push("NOTE no row without a slug in this record");

    // Tooltips the native status line and sidebar carry.
    const fresh = document.querySelector('[data-st="fresh"]');
    ok(!!fresh && /^Read from the CLI at \w{3} \d{1,2} \w{3} \d\d:\d\d$/.test(fresh.title), "the freshness tooltip shows the absolute read time", fresh?.title);
    const meta = A.store.get("meta"), seq = A.store.seqOf("meta");
    A.store.apply("meta", seq + 1, { ...meta, verifying: false, verifyError: "the outcome check did not finish in 25 s" });
    const vf = document.querySelector('[data-st="verify-failed"]');
    ok(vf?.title === "the outcome check did not finish in 25 s" && /try again/.test(vf?.textContent), "the verify-failure tooltip shows the error text", vf?.title);
    n = mark(); vf?.click();
    ok(since(n).some((x) => x.action === "verifyRetry"), "clicking it asks for the outcome checks again");
    A.store.apply("meta", seq + 2, meta);
    const dots = [...document.querySelectorAll(".side .dot")];
    if (!dots.length) out.push("NOTE nothing needs attention in this record: no dot to check");
    else ok(dots.every((d) => d.getAttribute("aria-label") && d.getAttribute("aria-label") === d.title),
      "attention dots expose their phrase as aria-label", dots.map((d) => d.getAttribute("aria-label")).join(" | "));
  } catch (e) {
    out.push(`FAIL drive threw: ${e && e.stack || e}`);
  }
  if (opts.dry) A.setDry(false);
  return out;
};
