#!/usr/bin/env python3
"""compare.py a.ppm b.ppm: say which tiles of two sheets of varyings.c differ by more than the edges of a shape."""
import sys

SIDE, COLUMNS, ROWS = 64, 6, 5


def read(path):
    data = open(path, "rb").read()
    return data.split(b"\n", 3)[3]


a, b = read(sys.argv[1]), read(sys.argv[2])
bad = 0
for tile in range(COLUMNS * ROWS):
    wrong = 0
    for y in range(SIDE):
        at = ((tile // COLUMNS * SIDE + y) * COLUMNS * SIDE + tile % COLUMNS * SIDE) * 3
        for x in range(SIDE):
            p = slice(at + x * 3, at + x * 3 + 3)
            wrong += max(abs(m - n) for m, n in zip(a[p], b[p])) > 6
    # two rasterisers put an edge a pixel apart
    if wrong > 2 * SIDE:
        print(f"tile {tile}: {wrong} pixels differ")
        bad += 1
print(f"{bad} tiles differ")
sys.exit(bad != 0)
