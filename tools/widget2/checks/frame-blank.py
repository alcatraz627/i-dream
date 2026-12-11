#!/usr/bin/env python3
"""Says whether a screenshot is blank: a page that drew nothing but its background.

    tools/widget2/checks/frame-blank.py <png> [png ...]

A frame is blank when one colour covers almost all of it or it holds only a
handful of colours. A page whose script failed to load paints its background
and nothing else; text, rules and marks on a drawn page break both measures.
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
    for y in range(0, abs(height), STEP):
        row = offset + y * stride
        for x in range(0, width, STEP):
            i = row + x * px
            counts[data[i:i + 3]] += 1
    total = sum(counts.values())
    dominant = counts.most_common(1)[0][1] / total if total else 1.0
    return width, abs(height), len(counts), dominant


def main(paths):
    blank = 0
    for p in paths:
        try:
            w, h, colours, dominant = measure(p)
        except Exception as e:  # a missing or unreadable file counts as blank
            print(f"BLANK {p}: unreadable ({e})")
            blank += 1
            continue
        verdict = "BLANK" if dominant >= MAX_DOMINANT or colours < MIN_COLOURS else "drawn"
        if verdict == "BLANK":
            blank += 1
        print(f"{verdict} {os.path.basename(p)}: {w}x{h}, {colours} colours, top colour {dominant:.1%}")
    return blank


if __name__ == "__main__":
    if len(sys.argv) < 2:
        sys.exit("usage: frame-blank.py <png> [png ...]")
    sys.exit(min(main(sys.argv[1:]), 125))
