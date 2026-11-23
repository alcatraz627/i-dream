#!/usr/bin/env python3
"""Replay the document check over the files the owner complained about.

A Stop gate reads the reply. Most length and tone complaints were about a
file Claude had written, which only the document check sees, and that check
runs when a file is written. For each named correction this finds the
documents written in the session before the owner's message, says whether the
check would have looked at each one at all, and runs the check on the text as
it was written.

Usage:
  replay_doc_check.py --cases <collection report> --only-case 18,21,27

Reads transcripts under ~/.claude/projects. Writes nothing outside a temp
folder. A document that was only edited, never written whole, is judged from
the file on disk today and marked so, since its text at the time is not kept.
"""
import argparse
import json
import re
import subprocess
import tempfile
from pathlib import Path

HOME = Path.home()
PROJECTS = HOME / ".claude/projects"
CHECK = HOME / ".claude/scripts/hooks/doc-voice-gate.py"
CASE_ROW = re.compile(r"^\|\s*(\d+)\s*\|\s*([0-9a-f]{8})\s*\|[^|]*\|\s*(\d+)\s*\|\s*([^|]*)\|")
DOC_EXT = (".md", ".html", ".txt")


def load_cases(report, keep):
    cases = []
    for line in Path(report).read_text().splitlines():
        m = CASE_ROW.match(line)
        if m and int(m.group(1)) in keep:
            cases.append({"c": int(m.group(1)), "sid8": m.group(2), "line": int(m.group(3)), "said": m.group(4).strip()})
    return cases


def docs_written(path, upto):
    """Every document written or edited before line `upto`, latest text last.

    Returns {file path: (whole text or None, line of the last touch)}.
    """
    out = {}
    with open(path, errors="replace") as fh:
        for n, raw in enumerate(fh, 1):
            if n >= upto:
                break
            try:
                obj = json.loads(raw)
            except ValueError:
                continue
            if obj.get("type") != "assistant" or obj.get("isSidechain"):
                continue
            for block in (obj.get("message") or {}).get("content") or []:
                if not isinstance(block, dict) or block.get("type") != "tool_use":
                    continue
                args = block.get("input") or {}
                target = args.get("file_path") or ""
                if block.get("name") not in ("Write", "Edit", "MultiEdit") or not target.endswith(DOC_EXT):
                    continue
                whole = args.get("content") if block.get("name") == "Write" else None
                # An edit after a whole write means the written text is stale.
                out[target] = (whole, n)
    return out


def in_scope(target):
    """Would the check look at this file at all, by its own stated scope?"""
    if not target.endswith(".md"):
        return "no: not a .md file"
    parts = Path(target).parts
    if "archive" in parts:
        return "no: under archive/"
    if "docs" in parts:
        return "yes"
    return "only with a reader: line (not under docs/)"


def run_check(target, whole):
    """Judge the text as a new file under a docs/ folder, so scope is not the
    reason for a pass."""
    text, source = whole, "as written"
    if text is None:
        if not Path(target).exists():
            return "gone", "edited only, and the file no longer exists"
        text, source = Path(target).read_text(errors="replace"), "file on disk today"
    with tempfile.TemporaryDirectory() as tmp:
        copy = Path(tmp) / "docs" / Path(target).name
        copy.parent.mkdir()
        copy.write_text(text)
        res = subprocess.run(["python3", str(CHECK), "--check", str(copy)], capture_output=True, text=True, timeout=120)
    said = " ".join((res.stdout + res.stderr).split())
    return ("FAILS" if res.returncode else "passes") + f" ({source})", said[:300]


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--cases", required=True, help="the collection report holding the corrections table")
    ap.add_argument("--only-case", required=True, help="comma-separated case numbers whose complaint was about a document")
    ap.add_argument("--window", type=int, default=600, help="how many transcript lines before the complaint to look in")
    args = ap.parse_args()

    for case in load_cases(args.cases, {int(c) for c in args.only_case.split(",")}):
        print(f"\nC{case['c']}  {case['sid8']}  \"{case['said'][:110]}\"")
        paths = sorted(PROJECTS.glob(f"*/{case['sid8']}*.jsonl"))
        if not paths:
            print("  transcript not found")
            continue
        docs = {t: v for t, v in docs_written(paths[0], case["line"]).items() if v[1] >= case["line"] - args.window}
        if not docs:
            print(f"  no document written in the {args.window} lines before the complaint")
            continue
        for target, (whole, line) in sorted(docs.items(), key=lambda kv: kv[1][1]):
            verdict, said = run_check(target, whole)
            print(f"  L{line}  {target}")
            print(f"    in scope: {in_scope(target)}  ·  check: {verdict}")
            if said and not verdict.startswith("passes"):
                print(f"    {said}")


if __name__ == "__main__":
    main()
