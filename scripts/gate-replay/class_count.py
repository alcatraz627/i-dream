#!/usr/bin/env python3
"""Count the owner's corrections by kind, per 100 of the owner's turns.

One named mistake comes up too rarely to show a change in under a year. A
broad kind (halting, length and tone, a wrong premise) has the numbers. This
writes the count `i-dream verify` reads, from cases two readers both judged
to be real corrections.

Compare months by `per_100_read`, the rate over the messages the readers
opened. `per_100_turns` divides by every message of the window, read or not, so
it moves with how much was sampled.
"""
import argparse
import json
from collections import Counter
from datetime import datetime, timedelta, timezone
from pathlib import Path

HOME = Path.home()
OUT = HOME / ".claude/i-dream/class-count"


def owner_turns(start, end):
    turns = 0
    for line in open(HOME / ".claude/sessions-domain/events.jsonl"):
        try:
            v = json.loads(line)
            ts = datetime.fromisoformat(v["ts"].replace("Z", "+00:00"))
        except (ValueError, KeyError):
            continue
        if start <= ts < end and v.get("provenance") == "human":
            turns += v.get("user_turns", 0)
    return turns


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--labels", required=True, help="second reader's labels (JSON)")
    ap.add_argument("--start", required=True, help="first day of the window, YYYY-MM-DD")
    ap.add_argument("--end", required=True, help="day after the last day of the window")
    ap.add_argument("--sessions", type=int, required=True, help="how many sessions the readers opened")
    ap.add_argument("--read", type=int, help="how many of the owner's messages the readers read")
    args = ap.parse_args()

    start = datetime.fromisoformat(args.start).replace(tzinfo=timezone.utc)
    end = datetime.fromisoformat(args.end).replace(tzinfo=timezone.utc)
    labels = json.loads(Path(args.labels).read_text())
    real = [l for l in labels if l.get("real") == "yes"]
    turns = owner_turns(start, end)
    kinds = Counter(l["class"] for l in real)
    out = {
        "ts": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "window": [args.start, args.end],
        "sessions_read": args.sessions,
        "cases_first_reader": len(labels),
        "cases_both_readers": len(real),
        "agreement": round(len(real) / len(labels), 2) if labels else None,
        "owner_turns": turns,
        "messages_read": args.read,
        "per_100_read": round(100 * len(real) / args.read, 1) if args.read else None,
        "kinds": {k: {"count": n, "per_100_turns": round(100 * n / turns, 2) if turns else None,
                      "per_100_read": round(100 * n / args.read, 1) if args.read else None}
                  for k, n in kinds.most_common()},
    }
    OUT.mkdir(parents=True, exist_ok=True)
    body = json.dumps(out, indent=1) + "\n"
    (OUT / f"{end - timedelta(days=1):%Y-%m}.json").write_text(body)
    (OUT / "latest.json").write_text(body)
    print(body)


if __name__ == "__main__":
    main()
