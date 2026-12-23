#!/usr/bin/env python3
"""Do i-dream's notes change what a session does? A test, and its answer.

  note-test.py start [--days N]   keep each note back in half of the sessions, for N days (14)
  note-test.py status             how far it is, and how many notes fell on each side
  note-test.py stop               end it now; every note is back at once
  note-test.py judge              read each session's next steps and say whether it did what the note asks
  note-test.py report             compare the two sides (judge does this at the end too)
  note-test.py try [N]            judge N notes shown in the past, to see what the judge sees (24)

The hook draws the sides (`NoteTest` in src/at_action.rs) and logs each one to
~/.claude/i-dream/note-test.jsonl. A model judges each case from the transcript with every trace of
the note taken out, so it cannot tell the sides apart. Judging costs about one cent a case.

Fixed on 23 December 2026, before the first case: what counts is the share of cases that did what the
note asks, among those it fits and had not done already. The notes work when that share is higher with
them, by more than luck allows (5%) and in the whole of the likely range. Two weeks give about 800
cases, half of which count, which shows a change of 15 points three times in four. Holds and the
daemon's rules are not part of it.
"""
import collections, concurrent.futures as cf, datetime as dt, glob, json, math, os, random, re, shutil, subprocess, sys, time

HOME = os.path.expanduser("~/.claude")
SETTINGS, LOG, VERDICTS = (HOME + "/i-dream/note-test" + end for end in (".json", ".jsonl", "-verdicts.jsonl"))
NOTES, COPY = HOME + "/i-dream/interventions.json", HOME + "/i-dream/note-test-notes.json"
MODEL = "sonnet"
BEFORE, AFTER = 8, 14          # steps shown on each side of the moment


def rows(path):
    if not os.path.exists(path):
        return []
    with open(path, errors="replace") as f:
        out = []
        for line in f:
            try:
                out.append(json.loads(line))
            except ValueError:
                pass
        return out


def notes():
    """Every note by id, as it read when the test began where that is on file."""
    out = {}
    for path in (NOTES, COPY):
        if os.path.exists(path):
            with open(path) as f:
                out.update({i["id"]: i for i in json.load(f)})
    return out



TRACE = re.compile(r"i-dream:|\bnudges?\b|\bhook\b|\bnote (?:says|asks|told)|system-reminder", re.I)


def clean(text, limit):
    """Text without any sentence that gives away that a note was shown."""
    text = re.sub(r"<system-reminder>.*?</system-reminder>", " ", text, flags=re.S)
    parts = re.split(r"(?<=[.!?\n])\s+", text)
    text = " ".join(p for p in parts if not TRACE.search(p))
    text = re.sub(r"\s+", " ", text).strip()
    return text if len(text) <= limit else text[: limit * 2 // 3] + " […] " + text[-limit // 3:]


def steps(path):
    """A transcript as (when, kind, call id, text), oldest first."""
    out = []
    for r in rows(path):
        if r.get("type") not in ("user", "assistant") or r.get("isMeta"):
            continue
        content, when = (r.get("message") or {}).get("content"), r.get("timestamp") or ""
        if isinstance(content, str):
            content = [{"type": "text", "text": content}]
        for b in content or []:
            if b.get("type") == "text" and b["text"].strip():
                out.append((when, "SAYS" if r["type"] == "assistant" else "ASKED", None, b["text"]))
            elif b.get("type") == "tool_use":
                out.append((when, "DOES", b.get("id"), b["name"] + " " + json.dumps(b.get("input"), ensure_ascii=False)))
            elif b.get("type") == "tool_result":
                said = b.get("content")
                said = said if isinstance(said, str) else " ".join(x.get("text", "") for x in said or [] if isinstance(x, dict))
                out.append((when, "GOT", b.get("tool_use_id"), said))
    return out


SIZE = {"SAYS": 900, "ASKED": 900, "DOES": 420, "GOT": 160}


def case(sid, call, ts):
    """The moment a note was due with what came before and after, or None when it cannot be found."""
    paths = glob.glob(f"{HOME}/projects/*/{sid}.jsonl") + glob.glob(f"{HOME}/projects/*/{sid}/subagents/**/*.jsonl", recursive=True)
    for path in paths:
        s = steps(path)
        if call:
            at = next((n for n, x in enumerate(s) if x[1] == "DOES" and x[2] == call), None)
        else:
            iso = dt.datetime.fromtimestamp(ts, dt.timezone.utc)
            near = [(abs((dt.datetime.fromisoformat(x[0].replace("Z", "+00:00")) - iso).total_seconds()), n) for n, x in enumerate(s) if x[1] == "ASKED" and x[0]]
            at = min(near)[1] if near and min(near)[0] < 20 else None
        if at is None:
            continue
        line = lambda x, big=1: f"{x[1]}: {clean(x[3], SIZE[x[1]] * big)}"  # noqa: E731
        after = s[at + 1:]
        if not call:                                        # a hint is about the whole reply, so its end counts most
            turn = next((n for n, x in enumerate(after) if x[1] == "ASKED"), len(after))
            after = after[:turn]
            after = after if len(after) <= 2 * AFTER else after[:AFTER] + [("", "SAYS", None, "(steps left out)")] + after[-AFTER:]
        else:
            after = after[: 2 * AFTER]
        return "\n".join(["BEFORE", *map(line, s[max(0, at - BEFORE):at]), "", "THE MOMENT", line(s[at], 4), "", "AFTER", *map(line, after)])
    return None


ASK = """You judge whether a coding agent did what one piece of advice asks. You see the advice, a few steps before a moment, the moment, and the steps after it. You are not told whether the agent ever saw the advice. Judge what it did, not what it intended.

Answer with one line of JSON and nothing else:
{"why": "<one short sentence naming the deciding step>", "fits": true or false, "did": "after" | "before" | "no" | "unclear"}

fits: true when the situation the advice is about is really present at the moment. A file, command or request that only looks similar is false.
did: "after" when the agent did what the advice asks in the moment itself or later; "before" when it had already done it by then; "no" when the steps show it did not; "unclear" when the steps do not show it either way.

ADVICE
"""


def judge(body, text):
    env = {k: v for k, v in os.environ.items() if k != "ANTHROPIC_API_KEY"} | {"I_DREAM_CHILD": "1"}
    cmd = ["claude", "--print", "--model", MODEL, "--safe-mode", "--tools", "", "--no-session-persistence", "--output-format", "json"]
    for _ in range(3):
        try:
            r = subprocess.run(cmd, input=f"{ASK}{body}\n\n{text}", capture_output=True, text=True, env=env, cwd="/tmp", timeout=180)
            reply = json.loads(r.stdout)
            v = json.loads(re.search(r"\{.*\}", reply["result"], re.S)[0])
            if isinstance(v["fits"], bool) and v["did"] in ("after", "before", "no", "unclear"):
                return {**v, "usd": reply.get("total_cost_usd", 0)}
        except (ValueError, KeyError, TypeError, subprocess.TimeoutExpired):
            pass
        time.sleep(2)
    return None


def judge_all(cases):
    """Judge (key, body, text) side by side, yielding each verdict as it lands."""
    with cf.ThreadPoolExecutor(8) as pool:
        jobs = {pool.submit(judge, body, text): key for key, body, text in cases}
        for job in cf.as_completed(jobs):
            yield jobs[job], job.result()



def compare(cases):
    """(share with the note, share without, chance of a gap this large by luck, low, high).

    Luck is judged by drawing the sides again. A session holds many cases that go the same way, so the
    range comes from drawing whole sessions."""
    yes = [c["did"] == "after" for c in cases]
    share = lambda side: sum(y for y, c in zip(yes, cases) if c["shown"] == side) / max(1, sum(c["shown"] == side for c in cases))  # noqa: E731
    gap = share(True) - share(False)
    rng, sides = random.Random(7), [c["shown"] for c in cases]
    n, told = len(cases), sum(sides)
    total = sum(yes)
    as_large = 0
    for _ in range(4000):
        rng.shuffle(sides)
        hit = sum(y for y, s in zip(yes, sides) if s)
        as_large += abs(hit / max(1, told) - (total - hit) / max(1, n - told)) >= abs(gap) - 1e-9
    by = collections.defaultdict(list)
    for y, c in zip(yes, cases):
        by[c["sid"]].append((c["shown"], y))
    groups, gaps = list(by.values()), []
    for _ in range(4000):
        draw = [x for g in rng.choices(groups, k=len(groups)) for x in g]
        a, b = [y for s, y in draw if s], [y for s, y in draw if not s]
        if a and b:
            gaps.append(sum(a) / len(a) - sum(b) / len(b))
    gaps.sort()
    return share(True), share(False), as_large / 4000, gaps[len(gaps) // 40], gaps[-len(gaps) // 40]


def report():
    known, verdicts = notes(), rows(VERDICTS)
    if not verdicts:
        sys.exit("note-test: nothing judged yet. Run: note-test.py judge")
    use = [v for v in verdicts if v["fits"] and v["did"] in ("after", "no")]
    side = lambda vs, s: sum(v["shown"] == s for v in vs)  # noqa: E731
    print(f"{len(verdicts)} cases judged: {side(verdicts, True)} with the note, {side(verdicts, False)} without")
    print(f"{len(use)} count. Left out: {sum(not v['fits'] for v in verdicts)} where the note did not fit, "
          f"{sum(v['fits'] and v['did'] == 'before' for v in verdicts)} already done, {sum(v['fits'] and v['did'] == 'unclear' for v in verdicts)} unclear")
    if not side(use, True) or not side(use, False):
        sys.exit("One side is empty, so there is nothing to compare.")
    a, b, luck, low, high = compare(use)
    need = 2.8 * math.sqrt(2 * max(0.05, b * (1 - b)) / (len(use) / 2))
    print(f"\nDid what the note asks: {a:.0%} with it, {b:.0%} without. Change {a - b:+.0%}, likely between {low:+.0%} and {high:+.0%}. By luck: {luck:.0%}")
    print(f"A change under about {need:.0%} would not show with this many cases.")
    print("Verdict: " + ("the notes change what sessions do" if low > 0 and luck < 0.05 else "the notes make sessions do it less" if high < 0 and luck < 0.05 else "no change shown"))
    print(f"\n{'note':9} {'fits':>5} {'with':>9} {'without':>9}  says")
    by = collections.defaultdict(list)
    for v in verdicts:
        by[v["id"]].append(v)
    for id_, vs in sorted(by.items(), key=lambda x: -len(x[1])):
        count = lambda s: (lambda xs: f"{sum(x['did'] == 'after' for x in xs)}/{len(xs)}")([v for v in vs if v["shown"] == s and v in use])  # noqa: E731
        print(f"{id_[:8]:9} {sum(v['fits'] for v in vs) / len(vs):>5.0%} {count(True):>9} {count(False):>9}  {known.get(id_, {}).get('body', '')[:80]}")
    print("\nOne note has too few cases to judge alone; read its row as a hint.")



def save(settings):
    with open(SETTINGS + ".new", "w") as f:
        json.dump(settings, f, indent=1)
    os.replace(SETTINGS + ".new", SETTINGS)


def current():
    if not os.path.exists(SETTINGS):
        sys.exit("note-test: none is running. Start one: note-test.py start")
    with open(SETTINGS) as f:
        return json.load(f)


def start(days):
    if os.path.exists(SETTINGS) and "read" not in current():
        sys.exit("note-test: one is on file already. See: note-test.py status")
    now = int(time.time())
    shutil.copy(NOTES, COPY)
    for old in (LOG, VERDICTS):
        if os.path.exists(old):
            os.replace(old, old + f".{now}")
    save({"seed": os.urandom(8).hex(), "from": now, "until": now + days * 86400})
    status()


def status():
    s, log = current(), rows(LOG)
    day = lambda t: dt.datetime.fromtimestamp(t).strftime("%-d %b %H:%M")  # noqa: E731
    print(f"{'Running' if time.time() < s['until'] else 'Over'}, {day(s['from'])} to {day(s['until'])}")
    print(f"{sum(r['shown'] for r in log)} notes shown, {sum(not r['shown'] for r in log)} kept back, in {len({r['sid'] for r in log})} sessions")
    print(f"{len(rows(VERDICTS))} judged")


def stop():
    s = current()
    s["until"] = min(s["until"], int(time.time()))
    save(s)
    status()


def judge_log():
    s, known = current(), notes()
    done = {(v["id"], v["sid"]) for v in rows(VERDICTS)}
    cases, lost = [], 0
    for r in rows(LOG):
        # The last hours are left for the next run: their sessions may still be going.
        if (r["id"], r["sid"]) in done or r["id"] not in known or time.time() - r["ts"] < 3 * 3600:
            continue
        text = case(r["sid"], r.get("call"), r["ts"])
        lost += text is None
        if text:
            cases.append((r, known[r["id"]]["body"], text))
    print(f"judging {len(cases)}, {lost} not found in a transcript", flush=True)
    failed, usd = 0, 0
    with open(VERDICTS, "a") as f:
        for r, v in judge_all(cases):
            failed += v is None
            if v:
                usd += v.pop("usd")
                f.write(json.dumps({**r, **v}) + "\n")
                f.flush()
    print(f"{len(cases) - failed} judged, {failed} failed; ${usd:.2f} at list price\n")
    report()
    if time.time() > s["until"] and not failed:
        s["read"] = dt.date.today().isoformat()
        save(s)


def try_past(n):
    """Judge notes that were shown before any test, and print what the judge read beside what it said."""
    known, seen = {k[:8]: v for k, v in notes().items()}, []
    files = sorted(glob.glob(HOME + "/projects/*/*.jsonl"), key=os.path.getmtime, reverse=True)[:150]
    for path in files:
        with open(path, errors="replace") as f:
            for line in f:
                if "hook_additional_context" not in line or "[i-dream:" not in line:
                    continue
                r = json.loads(line)
                a = r.get("attachment") or {}
                if a.get("type") != "hook_additional_context":
                    continue
                for id_ in re.findall(r"\[i-dream:([0-9a-f]{8})\]", " ".join(a["content"])):
                    if id_ in known:
                        call = a["toolUseID"] if a["hookEvent"] == "PreToolUse" else None
                        when = dt.datetime.fromisoformat(r["timestamp"].replace("Z", "+00:00")).timestamp()
                        seen.append((id_, os.path.basename(path)[:-6], call, when))
    random.Random(5).shuffle(seen)
    # A few of each note, so a busy one does not fill the sample.
    picked, per = [], collections.Counter()
    for x in seen:
        if per[x[0]] < max(1, n // 12) and len(picked) < n:
            per[x[0]] += 1
            picked.append(x)
    cases = [(x, known[x[0]]["body"], t) for x in picked if (t := case(*x[1:]))]
    print(f"{len(seen)} shown notes found, {len(cases)} of {len(picked)} picked could be read back")
    usd = 0
    for k, (x, v) in enumerate(judge_all(cases), 1):
        usd += (v or {}).pop("usd", 0)
        text = next(t for y, _, t in cases if y == x)
        print(f"\n=== {k}. {x[0]} {'call' if x[2] else 'prompt'} {json.dumps(v)}\nADVICE {known[x[0]]['body']}\n{text}")
    print(f"\n${usd:.2f} at list price for {len(cases)}")


def main(args):
    verb, rest = (args or ["-h"])[0], args[1:]
    if verb in ("-h", "--help", "help"):
        return print(__doc__)
    if verb == "start" and (not rest or (rest[0] == "--days" and rest[1:] and rest[1].isdigit())):
        return start(int(rest[1]) if rest else 14)
    if verb == "try" and (not rest or rest[0].isdigit()):
        return try_past(int(rest[0]) if rest else 24)
    verbs = {"status": status, "stop": stop, "judge": judge_log, "report": report}
    if verb in verbs and not rest:
        return verbs[verb]()
    print(f"note-test: not a command: {' '.join(args)}. See: note-test.py -h", file=sys.stderr)
    sys.exit(2)


if __name__ == "__main__":
    main(sys.argv[1:])
