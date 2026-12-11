// The Flow journey, driven with real key and pointer events. Runs in both
// lanes: in the browser from #drive=flow, and in the app's WebKit lane
// through callAsyncJavaScript, where `dry` keeps navigation from switching
// the window to a native pane mid-drive. Returns PASS, FAIL and NOTE lines.

window.__drive = async function (name, expected, opts = {}) {
  const out = [];
  const ok = (c, n, d = "") => out.push(`${c ? "PASS" : "FAIL"} ${n}${d ? `: ${d}` : ""}`);
  const A = window.app;
  const F = A.flow;
  if (opts.dry) A.setDry(true);
  const wait = (ms) => new Promise((r) => setTimeout(r, ms));
  const key = (k, target) => (target || document.activeElement || document.body)
    .dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true, cancelable: true }));
  const mark = () => A.actions.length;
  const since = (n) => A.actions.slice(n);
  const native = (n) => since(n).find((a) => a.action === "nav.native");
  const heads = () => F.state().headlines.map(Number);
  const ptr = (type, el, x, y) => el.dispatchEvent(new PointerEvent(type, { bubbles: true, clientX: x, clientY: y, button: 0, buttons: type === "pointerup" ? 0 : 1, pointerId: 1, isPrimary: true }));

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
  if (name !== "flow") return [`FAIL unknown drive ${name}`];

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
    key("Escape", q);
    ok(document.activeElement !== q && L.state().search === "re", "esc in the field leaves it and keeps the text");
    L.clear();

    // Column, state, age-bar and age tooltips, as today's table carries them.
    const tips = Object.fromEntries([...document.querySelectorAll(".ldg-book .tbl-h")].map((c) => [c.dataset.col, c.title]));
    ok(tips.state === "Fresh, stale, dead, idle or retired" && tips.written === "When the source last wrote" && tips.read === "When its consumer last read it"
      && tips.events === "Events in the 28-day window" && tips.consumer === "What reads the source", "column tooltips match today's", JSON.stringify(tips));
    const firstRow = document.querySelector(".ldg-row");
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
    await wait(20);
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
    L.clear();
  }
  async function drivePatterns() {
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
    key("Escape", q);
    ok(document.activeElement !== q && P.state().search === "verify", "esc in the field leaves it and keeps the text");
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
      const a = native(n);
      ok(a?.args.pane === "reader" && a?.args.scope?.kind === "run", "return on a reader run dives to Reader (native)", JSON.stringify(a?.args ?? null));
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
    const chainStops = [...document.querySelectorAll(".chain [data-cell]")].filter((c) => c.getAttribute("tabindex") === "0");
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

    const want = {
      answered: (a) => a?.action === "nav.native" && a.args.pane === "landing",
      awaiting: (a) => a?.action === "openURL" && /^https?:/.test(a.args.url),
      "page-closed": (a) => a?.action === "nav.native" && a.args.pane === "reader" && a.args.scope.kind === "cluster",
      "never-paged": (a) => a?.action === "nav.native" && a.args.pane === "reader" && a.args.scope.kind === "cluster",
    };
    for (const [state, test] of Object.entries(want)) {
      const cell = document.querySelector(`.chain .chole.st-${state}`);
      if (!cell) { out.push(`NOTE no ${state} row in this record: its destination not exercised`); continue; }
      cell.focus();
      n = mark();
      key("Enter", cell);
      const a = since(n).find((x) => x.action === "nav.native" || x.action === "openURL");
      ok(test(a), `return on the ${state} landing cell follows its destination`, JSON.stringify(a ?? null));
    }
    const loose = [...document.querySelectorAll(".chain .ceff.none")];
    if (loose.length) {
      loose[0].focus?.();
      ok(loose.every((c) => !c.hasAttribute("tabindex") && c.tagName !== "BUTTON") && document.activeElement !== loose[0],
        "a no-slug-to-measure cell is not focusable", `${loose.length} such cells`);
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
    ok(dots.length > 0 && dots.every((d) => d.getAttribute("aria-label") && d.getAttribute("aria-label") === d.title),
      "attention dots expose their phrase as aria-label", dots.map((d) => d.getAttribute("aria-label")).join(" | "));
  } catch (e) {
    out.push(`FAIL drive threw: ${e && e.stack || e}`);
  }
  if (opts.dry) A.setDry(false);
  return out;
};
