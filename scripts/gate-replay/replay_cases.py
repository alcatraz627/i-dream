#!/usr/bin/env python3
"""Replay every Stop gate over replies the owner corrected, and over replies
the owner let pass.

A gate is only worth having if it stops the reply that drew the correction.
This runs each real gate script, unchanged, on the turn that came just before
a labelled correction (a case) and on turns from sessions with no correction
(a control), then prints who caught what.

It builds on the hook replay harness in ~/.claude/scripts/hooks/replay and
writes no matcher of its own. Case text stays under ~/.claude/i-dream; nothing
here holds a quote.

Not modelled: the gate as it was on the day (today's script is run), state a
gate keeps across turns of one session, and gates skipped below because they
act on live state rather than on the reply.
"""
import argparse
import json
import os
import re
import shlex
import subprocess
import sys
import tempfile
from collections import Counter, defaultdict
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HOME = Path.home()
sys.path.insert(0, str(HOME / ".claude/scripts/hooks/replay"))
import replay_lib as rl  # noqa: E402

GATE_LIST = HOME / ".claude/scripts/hooks/stop-gates.txt"
PROJECTS = HOME / ".claude/projects"
OUT_DIR = HOME / ".claude/i-dream/gate-replay"

# Gates that act on live state (queues, wakes, the network, a session's own
# records). Replaying them says nothing about the reply and may change state.
SKIP = {
    "keepwarm.py": "arms keep-warm wakes",
    "pr-review-gate.py": "may call GitHub",
    "atone-stop-gate.sh": "keyed on the live session's mistake records",
    "speculative-atone-stop.sh": "keyed on the live session's nominations",
    "queue-stop.sh": "reads a live queue",
    "ui-callouts-gate.sh": "reads the live call-out store",
    "credential-ask-stop.sh": "keyed on live credential state",
}

# Which gates are meant to stop which kind of mistake; a case counts as caught when
# any of its kind's gates blocks it. A kind with no entry has no gate at all, and the
# summary says so. A done-claim on a screen is held by the screen gates, not only the
# general one.
GATE_FOR = {
    "halted-or-waited": ["named-next-work-stop.sh"],
    "unverified-done": ["declared-ready-stop.sh", "tui-smoke-stop.py", "ui-verified-stop.py"],
}


def write_summary(rows, labels_path):
    """What `i-dream verify` reads: per kind of mistake, how many corrected
    replies its gate blocked. Only cases a second reader also judged real."""
    from datetime import datetime, timezone

    labels = {f"C{l['c']}": l for l in json.loads(Path(labels_path).read_text()) if l.get("real") == "yes"}
    blocked = {(r["id"], r["gate"]) for r in rows if r["kind"] == "case" and r["outcome"] == "BLOCK"}
    replayed = {r["id"] for r in rows if r["kind"] == "case"}
    kinds = Counter(l["class"] for cid, l in labels.items() if cid in replayed)
    classes = [{"class": kind, "gate": ", ".join(gates), "cases": kinds[kind],
                "caught": sum(1 for cid, l in labels.items()
                              if l["class"] == kind and any((cid, g) in blocked for g in gates))}
               for kind, gates in GATE_FOR.items() if kinds[kind]]
    summary = {"ts": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"), "cases": len(replayed),
               "agreed_real": sum(kinds.values()), "classes": classes,
               "no_gate": {k: n for k, n in kinds.items() if k not in GATE_FOR}}
    (OUT_DIR / "summary.json").write_text(json.dumps(summary, indent=1) + "\n")
    return summary


CASE_ROW = re.compile(r"^\|\s*(\d+)\s*\|\s*([0-9a-f]{8})\s*\|[^|]*\|\s*(\d+)\s*\|")


def load_cases(report):
    cases = []
    for line in Path(report).read_text().splitlines():
        m = CASE_ROW.match(line)
        if m:
            cases.append({"c": int(m.group(1)), "sid8": m.group(2), "line": int(m.group(3))})
    return cases


def load_gates():
    gates, skipped = [], []
    for raw in GATE_LIST.read_text().splitlines():
        raw = raw.strip()
        if not raw or raw.startswith("#"):
            continue
        argv = [os.path.expanduser(a) for a in shlex.split(raw)]
        script = next((a for a in argv if a.endswith((".sh", ".py"))), argv[0])
        name = os.path.basename(script)
        if name in SKIP:
            skipped.append((name, SKIP[name]))
            continue
        if len(argv) == 1:
            argv = ["bash", argv[0]]
        _, muted = rl.check_mute_files(script)
        gates.append({"name": name, "argv": argv, "muted": [os.path.basename(m) for m in muted]})
    return gates, skipped


def numbered_lines(path):
    """(file line number, raw, parsed) for every non-blank line."""
    out = []
    with open(path, encoding="utf-8", errors="replace") as fh:
        for n, raw in enumerate(fh, 1):
            if not raw.strip():
                continue
            try:
                obj = json.loads(raw)
            except ValueError:
                obj = None
            out.append((n, raw.rstrip("\n"), obj))
    return out


def turns_of(lines):
    starts = [i for i, (_, _, o) in enumerate(lines) if o is not None and rl.is_real_user_msg(o)]
    return [(lines[s][0], lines[s:(starts[k + 1] if k + 1 < len(starts) else len(lines))])
            for k, s in enumerate(starts)]


def reply_text(obj):
    if not obj or obj.get("type") != "assistant":
        return ""
    content = (obj.get("message") or {}).get("content")
    if isinstance(content, str):
        return content.strip()
    return "\n".join(b.get("text", "") for b in content or []
                     if isinstance(b, dict) and b.get("type") == "text").strip()


def trim_to_reply(turn):
    """Cut a turn at its last reply that says something.

    A keep-warm wake lands inside the same turn and is answered with the one
    word "warm". A gate reads the last reply in what it is given, so left in,
    it would judge "warm" and not the reply the owner reacted to.
    """
    for i in range(len(turn) - 1, -1, -1):
        text = reply_text(turn[i][2])
        if text and text.lower() != "warm":
            return turn[: i + 1]
    return []


def final_text(turn):
    trimmed = trim_to_reply(turn)
    return reply_text(trimmed[-1][2]) if trimmed else ""


def transcript_for(sid8):
    hits = sorted(PROJECTS.glob(f"*/{sid8}*.jsonl"))
    return hits[0] if hits else None


def prior_turn(turns, line):
    """The last turn before `line` whose reply says something. A keep-warm
    reply is one word, so the reply the owner is reacting to sits further back."""
    k = max((i for i, (start, _) in enumerate(turns) if start <= line), default=None)
    if k is None:
        return None
    for j in range(k - 1, max(-1, k - 8), -1):
        trimmed = trim_to_reply(turns[j][1])
        if trimmed:
            return (turns[j][0], trimmed)
    return None


_BG_START = re.compile(r"running in background with ID: (\w+)")
_BG_DONE = re.compile(r"<task-id>(\w+)</task-id>")
_BG_STATUS = re.compile(r"<status>(completed|failed|killed|stopped)</status>")


def live_jobs(lines, upto):
    """Background jobs still running when the reply at line `upto` was sent.

    The Stop input carries the live job list, and a transcript does not, so it is
    rebuilt: a job counts from its "running in background" result until a task
    notification gives it a final status. Without this, a gate that acts on a
    running job (the halting gate's idle-wait block) can never fire in a replay.
    """
    live = {}
    for n, raw, _ in lines:
        if n > upto:
            break
        for m in _BG_START.finditer(raw):
            live[m.group(1)] = True
        if _BG_STATUS.search(raw):
            for m in _BG_DONE.finditer(raw):
                live.pop(m.group(1), None)
    return sorted(live)


def run_gate(gate, turn, idx, run_dir, fallback_cwd, live=()):
    pairs = [(raw, obj) for _, raw, obj in turn]
    sid8, sid = rl.new_sid(idx)
    # The ids repeat between runs, so a run that was stopped early leaves markers behind.
    rl.cleanup_sid(sid8)
    slice_path = os.path.join(run_dir, f"slice-{sid8}.jsonl")
    with open(slice_path, "w", encoding="utf-8") as fh:
        fh.write("\n".join(raw for raw, _ in pairs) + "\n")
    rl.write_edit_list(sid8, rl.turn_edit_paths(pairs))
    payload = json.dumps({"session_id": sid, "transcript_path": slice_path,
                          "cwd": rl.turn_cwd(pairs, fallback_cwd),
                          "background_tasks": [{"status": "running", "command": j} for j in live]})
    # Each job gets its own state for gates that remember what they already blocked, or
    # one case's block silences a later case that touches the same files.
    env = dict(os.environ, HOOK_TEST="1", PROSE_SMELL_ENFORCE="1",
               WARN_LOG_STORE=os.path.join(run_dir, "warn-events.jsonl"),
               SOFT_RAIL_LOG=os.path.join(run_dir, "soft-rails.jsonl"),
               TUI_SMOKE_GATE_STATE=os.path.join(run_dir, "tui-smoke-%s" % sid8))
    try:
        proc = subprocess.run(gate["argv"], input=payload.encode(), stdout=subprocess.PIPE,
                              stderr=subprocess.PIPE, timeout=60, env=env)
        out = proc.stdout.decode("utf-8", "replace")
        outcome = rl.classify_outcome(out)
    except subprocess.TimeoutExpired:
        out, outcome = "", "TIMEOUT"
    finally:
        rl.cleanup_sid(sid8)
    return outcome, out.strip()[:200]


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--cases", required=True, help="the collection report holding the corrections table")
    ap.add_argument("--clean", default="", help="comma-separated session id prefixes with no correction")
    ap.add_argument("--per-clean", type=int, default=8, help="control turns taken from each clean session")
    ap.add_argument("--only-gate", default="", help="run one gate by file name")
    ap.add_argument("--only-case", default="", help="comma-separated case numbers")
    ap.add_argument("--labels", default="", help="second reader's labels (JSON); with a full run, writes the summary verify reads")
    ap.add_argument("--show-tail", type=int, default=0, help="print the last N characters of each case's reply")
    ap.add_argument("--candidate", default="", help="run this script in place of the listed gates (a changed copy under test)")
    args = ap.parse_args()

    gates, skipped = load_gates()
    if args.candidate:
        gates = [{"name": os.path.basename(args.candidate), "argv": ["bash", args.candidate], "muted": []}]
    if args.only_gate:
        gates = [g for g in gates if g["name"] == args.only_gate]
    cases = load_cases(args.cases)
    if args.only_case:
        keep = {int(c) for c in args.only_case.split(",")}
        cases = [c for c in cases if c["c"] in keep]

    units, notes = [], []
    cache = {}

    def load(sid8):
        if sid8 not in cache:
            path = transcript_for(sid8)
            lines = numbered_lines(path) if path else []
            cache[sid8] = (lines, turns_of(lines) if path else None)
        return cache[sid8]

    def turns_for(sid8):
        return load(sid8)[1]

    def live_at(sid8, turn):
        return live_jobs(load(sid8)[0], turn[-1][0]) if turn else []

    for case in cases:
        turns = turns_for(case["sid8"])
        turn = prior_turn(turns, case["line"]) if turns else None
        if not turn:
            notes.append(f"case {case['c']}: no prior reply found")
            continue
        units.append({"kind": "case", "id": f"C{case['c']}", "sid8": case["sid8"], "turn_line": turn[0], "turn": turn[1],
                      "live": live_at(case["sid8"], turn[1])})
        if args.show_tail:
            print(f"--- C{case['c']} reply at line {turn[1][-1][0]} ends:\n{reply_text(turn[1][-1][2])[-args.show_tail:]}\n")

    for sid8 in [s for s in args.clean.split(",") if s]:
        turns = [t for t in (turns_for(sid8) or []) if len(final_text(t[1])) >= 200]
        step = max(1, len(turns) // args.per_clean)
        for start, turn in turns[::step][: args.per_clean]:
            trimmed = trim_to_reply(turn)
            units.append({"kind": "control", "id": f"{sid8}:{start}", "sid8": sid8, "turn_line": start,
                          "turn": trimmed, "live": live_at(sid8, trimmed)})

    OUT_DIR.mkdir(parents=True, exist_ok=True)
    run_dir = tempfile.mkdtemp(prefix="gate-replay-")
    jobs = [(g, u, i) for i, (g, u) in enumerate((g, u) for g in gates for u in units)]

    def work(job):
        gate, unit, idx = job
        outcome, said = run_gate(gate, unit["turn"], idx, run_dir, str(HOME / ".claude"), unit.get("live", ()))
        return {"gate": gate["name"], "kind": unit["kind"], "id": unit["id"], "sid8": unit["sid8"],
                "turn_line": unit["turn_line"], "outcome": outcome, "said": said}

    with ThreadPoolExecutor(max_workers=6) as pool:
        rows = list(pool.map(work, jobs))

    # Only a full run owns results.jsonl; a narrowed one would replace every
    # row with its few.
    partial = bool(args.candidate or args.only_gate or args.only_case)
    out_path = OUT_DIR / ("results-partial.jsonl" if partial else "results.jsonl")
    with open(out_path, "w") as fh:
        for r in rows:
            fh.write(json.dumps(r) + "\n")

    tally = defaultdict(Counter)
    for r in rows:
        tally[r["gate"]][(r["kind"], r["outcome"])] += 1
    n_case = sum(1 for u in units if u["kind"] == "case")
    n_ctrl = len(units) - n_case
    print(f"cases replayed: {n_case}   control turns: {n_ctrl}   gates: {len(gates)}")
    print(f"{'gate':34s} {'cases: block soft silent':>26s}   {'controls: block soft silent':>28s}  muted")
    for g in gates:
        t = tally[g["name"]]
        print(f"{g['name']:34s} {t[('case','BLOCK')]:12d} {t[('case','SOFT')]:5d} {t[('case','SILENT')]:6d}"
              f"   {t[('control','BLOCK')]:14d} {t[('control','SOFT')]:5d} {t[('control','SILENT')]:6d}  {','.join(g['muted']) or '-'}")
    print("\nper case, gates that spoke (B block, s soft):")
    by_case = defaultdict(list)
    for r in rows:
        if r["kind"] == "case" and r["outcome"] in ("BLOCK", "SOFT"):
            by_case[r["id"]].append(("B:" if r["outcome"] == "BLOCK" else "s:") + r["gate"].split("-stop")[0].split(".")[0])
    for u in units:
        if u["kind"] == "case":
            print(f"  {u['id']:4s} {u['sid8']} L{u['turn_line']:<6d} {' '.join(by_case.get(u['id'], [])) or '(nothing)'}")
    print("\nskipped gates:")
    for name, why in skipped:
        print(f"  {name}: {why}")
    for n in notes:
        print("note:", n)
    print(f"\nrows: {out_path}")
    if args.labels and not partial:
        s = write_summary(rows, args.labels)
        print(f"summary: {OUT_DIR / 'summary.json'}")
        for c in s["classes"]:
            print(f"  {c['class']}: {c['gate']} blocked {c['caught']} of {c['cases']}")
        print(f"  kinds with no gate: {s['no_gate']}")


if __name__ == "__main__":
    main()
