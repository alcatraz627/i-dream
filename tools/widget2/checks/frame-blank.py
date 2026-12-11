#!/usr/bin/env python3
"""Says whether a screenshot is blank: a page that drew nothing but its background.

    tools/widget2/checks/frame-blank.py <png> [png ...]

A frame is blank when one colour covers almost all of it or it holds only a
handful of colours. A page whose script failed to load paints its background
and nothing else; text, rules and marks on a drawn page break both measures.

A frame is also blank when its main column, right of the sidebar, holds no
ink: a capture taken before the pane drew shows the sidebar's colours beside
an empty pane, and passes the whole-frame measures. Ink is a sharp step
between neighbouring pixels (text, rules, marks); a lamp-light gradient or
paper tone changes too slowly to count.
Prints one line per file and exits with the number of blank frames.

The PNG is turned into an uncompressed BMP with macOS `sips`, so no image
library is needed.
"""
import collections
import os
import struct
import subprocess
import sys
import tempfile

# Measured 2026-12-11: a page with a syntax error in app.js is 1 colour at 100%.
# Drawn frames run from 800 colours upward; the sparsest real frame, the native
# "did not load. Retry" cover, is 99.8% one colour with about 100 colours.
MAX_DOMINANT = 0.999
MIN_COLOURS = 24
STEP = 3  # sample every third pixel on every third row
# The main column: right of the sidebar (224 px of a 1240 px window, 280 at
# size L in a 1000 px one), above the status line.
MAIN_LEFT = 0.30
MAIN_BOTTOM = 0.94
INK_STEP = 60  # summed RGB difference between neighbours that counts as an edge
# Measured 2026-12-12 (slice f): an empty pane beside a drawn sidebar is 0.00%
# ink; the sparsest drawn frame, the failed-load page (a title, one line and a
# button), is about 0.3%.
MIN_MAIN_INK = 0.0005


def measure(png):
    with tempfile.TemporaryDirectory() as tmp:
        bmp = os.path.join(tmp, "f.bmp")
        subprocess.run(["sips", "-s", "format", "bmp", png, "--out", bmp],
                       check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        data = open(bmp, "rb").read()
    offset = struct.unpack_from("<I", data, 10)[0]
    width, height = struct.unpack_from("<ii", data, 18)
    bpp = struct.unpack_from("<H", data, 28)[0]
    if bpp not in (24, 32):
        raise ValueError(f"unexpected {bpp}-bit BMP")
    px = bpp // 8
    stride = (width * px + 3) & ~3
    counts = collections.Counter()
    h = abs(height)
    x0, y_end = int(width * MAIN_LEFT), int(h * MAIN_BOTTOM)
    ink = main = 0
    for y in range(0, h, STEP):
        # A BMP is stored bottom row first unless its height is negative.
        top_y = y if height < 0 else h - 1 - y
        row = offset + y * stride
        prev = None
        for x in range(0, width, STEP):
            i = row + x * px
            p = data[i:i + 3]
            counts[p] += 1
            if x >= x0 and top_y < y_end:
                main += 1
                if prev is not None and abs(p[0] - prev[0]) + abs(p[1] - prev[1]) + abs(p[2] - prev[2]) >= INK_STEP:
                    ink += 1
                prev = p
    total = sum(counts.values())
    dominant = counts.most_common(1)[0][1] / total if total else 1.0
    return width, h, len(counts), dominant, (ink / main if main else 0.0)


def main(paths):
    blank = 0
    for p in paths:
        try:
            w, h, colours, dominant, ink = measure(p)
        except Exception as e:  # a missing or unreadable file counts as blank
            print(f"BLANK {p}: unreadable ({e})")
            blank += 1
            continue
        empty_main = ink < MIN_MAIN_INK
        verdict = "BLANK" if dominant >= MAX_DOMINANT or colours < MIN_COLOURS or empty_main else "drawn"
        if verdict == "BLANK":
            blank += 1
        why = ", main column empty" if empty_main else ""
        print(f"{verdict} {os.path.basename(p)}: {w}x{h}, {colours} colours, top colour {dominant:.1%}, main column ink {ink:.2%}{why}")
    return blank


if __name__ == "__main__":
    if len(sys.argv) < 2:
        sys.exit("usage: frame-blank.py <png> [png ...]")
    sys.exit(min(main(sys.argv[1:]), 125))
