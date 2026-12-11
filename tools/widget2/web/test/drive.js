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
  if (name !== "flow") return [`FAIL unknown drive ${name}`];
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
    const st = document.activeElement;
    n = mark();
    key("Enter", st);
    const sa = native(n);
    ok(st?.dataset.stage === "signals" && sa?.args.pane === "ledger", "a focused stage dives on return", `${st?.dataset.stage} -> ${JSON.stringify(sa?.args ?? null)}`);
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
