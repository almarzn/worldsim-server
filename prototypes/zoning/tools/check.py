"""Recount a recording without the simulator's code, then plant faults that the recount must catch.

usage: check.py RECORDING_DIR MARGIN
"""
import sys
from pathlib import Path

import numpy as np

PLAYERS, LAYOUTS, SIDE, WEST, SOUTH = 10_000, 5, 25, -14_000, -14_000
NAMES = ("Grid", "Quadtree", "Cells", "Voronoi", "Kd")
d, margin = Path(sys.argv[1]), int(sys.argv[2])
places = np.memmap(d / "places.bin", "<i2").reshape(-1, PLAYERS, 3)
states = np.memmap(d / "states.bin", "u1").reshape(-1, LAYOUTS, PLAYERS)
maps = np.memmap(d / "maps.bin", "u1").reshape(-1, 8 + 960 * 1280)
series = np.loadtxt(d / "series.tsv").reshape(-1, LAYOUTS, 5)
first = int(series[0, 0, 0])
heads = np.array(maps[:, :8]).view("<u4")

reach = 300 // SIDE
dy, dx = np.mgrid[-reach:reach + 1, -reach:reach + 1]
disc = np.hypot(dx, dy) * SIDE <= 300
dy, dx = dy[disc], dx[disc]
# An owner may linger up to the margin. A map pixel is 25 m wide, hence the rounding.
close = np.hypot(dx, dy) * SIDE <= (margin + SIDE * 1.5 if margin else 0)


def map_at(layout, frame):
    rows = np.where((heads[:, 1] == layout) & (heads[:, 0] <= frame))[0]
    return np.array(maps[rows[-1], 8:]).reshape(960, 1280)


def recount(layout, t, owners):
    raster = map_at(layout, first + t)
    x = np.clip((places[t, :, 0] - WEST) // SIDE, 0, 1279).astype(int)
    y = np.clip((places[t, :, 1] - SOUTH) // SIDE, 0, 959).astype(int)
    around = raster[np.clip(y[:, None] + dy, 0, 959), np.clip(x[:, None] + dx, 0, 1279)]
    wrong = (around[:, close] != owners[:, None]).all(1).mean()
    ghosts = sum(((around == z).any(1) & (owners != z)).sum() for z in range(16))
    return wrong, ghosts


ok = True
print("layout    wrong owner  ghosts: simulator, recount, gap   handovers: simulator, seen twice per second")
for layout, name in enumerate(NAMES):
    ghosts, counted, wrongs = 0, 0, []
    for t in range(1, len(states), len(states) // 8):
        t += t % 2 == 0
        owners = states[t, layout] & 15
        wrong, found = recount(layout, t, owners)
        wrongs.append(wrong)
        ghosts += series[t, layout, 2]
        counted += found
    seen = (np.diff(states[:, layout] & 15, axis=0) != 0).sum()
    told = series[-1, layout, 3] - series[0, layout, 3]
    gap = counted / ghosts - 1
    print(f"{name:9} {np.mean(wrongs):10.3%} {ghosts:18.0f} {counted:8.0f} {gap:7.1%} {told:21.0f} {seen:8.0f}")
    ok &= np.mean(wrongs) < 0.02 and abs(gap) < 0.05 and 0.85 < seen / told <= 1.0

t = 101
owners = (states[t, 3] & 15).copy()
clean = recount(3, t, owners)
owners[:500] = (owners[:500] + 1) % 16
planted = recount(3, t, owners)
print(f"planted fault, 5% of owners changed: wrong owner {clean[0]:.3%} then {planted[0]:.3%}, ghosts {clean[1]} then {planted[1]}")
ok &= planted[0] > 0.04
print("PASS" if ok else "FAIL")
sys.exit(not ok)
