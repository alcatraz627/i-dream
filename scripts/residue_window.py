#!/usr/bin/env python3
"""Picks the part of a session worth reading for mistakes: what the owner said, and what it answered.

  residue_window.py TRANSCRIPT START_EPOCH MAX_CHARS

Prints one block per owner message, oldest first: the end of the reply before it, the message, and the
start of the reply after it. When they do not all fit, corrections are kept first, then the newest.
Room left over goes to the end of the session, where a mistake nobody answered yet would be.
Who counts as the owner, and what reads as a correction, come from ~/.claude/sessions-domain/count-days.py
"""
import importlib.util
import json
import os
import sys

BEFORE, OWNER, AFTER = 700, 1500, 300
COUNTS = os.path.expanduser("~/.claude/sessions-domain/count-days.py")


def load_counts():
    spec = importlib.util.spec_from_file_location("count_days", COUNTS)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod, mod._load_hookpop()


def said_by_agent(msg):
    """(the words of an assistant row, its tool calls as short lines)."""
    c = msg.get("content")
    if isinstance(c, str):
        return c, []
    words, calls = [], []
    for b in c if isinstance(c, list) else []:
        if isinstance(b, dict) and b.get("type") == "text":
            words.append(b.get("text") or "")
        elif isinstance(b, dict) and b.get("type") == "tool_use":
            calls.append("[tool:%s] %s" % (b.get("name"), json.dumps(b.get("input", {}))[:300]))
    return "\n".join(words).strip(), calls


def read_rows(path, start, counts, hookpop):
    """[(who, time, text)] in order, with who one of owner, assistant, tool."""
    rows, seen = [], set()
    for line in open(path, errors="replace"):
        try:
            e = json.loads(line)
        except ValueError:
            continue
        if not isinstance(e, dict) or e.get("isSidechain"):
            continue
        ts = e.get("timestamp")
        at = counts.parse_ts(ts)
        if at is None or at < start or (e.get("uuid") and e["uuid"] in seen):
            continue
        seen.add(e.get("uuid"))
        msg = e.get("message") if isinstance(e.get("message"), dict) else {}
        if e.get("type") == "user":
            got = counts.owner_text(e, hookpop)
            if got:
                rows.append(("owner", ts, got[1]))
        elif e.get("type") == "attachment":
            # A message typed while the agent was working arrives here, not as a user row.
            att = e.get("attachment")
            text = counts.queued_human_text(att) if isinstance(att, dict) and att.get("type") == "queued_command" else None
            if text and not hookpop.is_automated_prompt(text):
                rows.append(("owner", ts, text))
        elif e.get("type") == "assistant":
            words, calls = said_by_agent(msg)
            if words:
                rows.append(("assistant", ts, words))
            rows += [("tool", ts, c) for c in calls]
    return rows


def is_correction(text, counts):
    statements = " ".join(s for s in counts.SENTENCE_SPLIT.split(text) if not s.rstrip().endswith("?"))
    return bool(counts.CORRECTION_RE.search(statements))


def window(rows, cap, counts):
    talk = [r for r in rows if r[0] != "tool"]
    blocks = []
    for i, (who, ts, text) in enumerate(talk):
        if who != "owner":
            continue
        out = []
        if i and talk[i - 1][0] == "assistant":
            out.append("--- assistant @ %s\n%s" % (talk[i - 1][1], talk[i - 1][2][-BEFORE:]))
        out.append("--- owner @ %s\n%s" % (ts, text[:OWNER]))
        if i + 1 < len(talk) and talk[i + 1][0] == "assistant":
            out.append("--- assistant @ %s\n%s" % (talk[i + 1][1], talk[i + 1][2][:AFTER]))
        blocks.append((i, is_correction(text, counts), "\n".join(out)))
    kept, left = [], cap
    for i, _, body in sorted(blocks, key=lambda b: (not b[1], -b[0])):
        if len(body) + 1 <= left:
            kept.append((i, body))
            left -= len(body) + 1
    parts = [body for _, body in sorted(kept)]
    tail = "\n".join("--- %s @ %s\n%s" % r for r in rows[-200:])
    if left > 500 and tail:
        parts.append("=== THE END OF THE SESSION ===\n" + tail[-(left - 40):])
    return "\n".join(parts), len(kept), len(blocks)


def main():
    path, start, cap = sys.argv[1], int(sys.argv[2]), int(sys.argv[3])
    counts, hookpop = load_counts()
    text, kept, total = window(read_rows(path, start, counts, hookpop), cap, counts)
    print("%d of %d owner messages" % (kept, total), file=sys.stderr)
    print(text)


if __name__ == "__main__":
    main()
