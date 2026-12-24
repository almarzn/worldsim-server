"""Recount a recording without the simulator's code, then plant faults that the recount must catch.

usage: check.py RECORDING_DIR MARGIN
"""
import sys
from pathlib import Path

import numpy as np

PLAYERS, SIDE, WEST, SOUTH, ALONE = 10_000, 25, -14_000, -14_000, 2**32 - 1
RULES, NAMES = ("Alone", "Together"), ("Grid", "Quadtree", "Cells", "Voronoi", "Kd")
LAYOUTS = len(RULES) * len(NAMES)
d, margin = Path(sys.argv[1]), int(sys.argv[2])
places = np.memmap(d / "places.bin", "<i2").reshape(-1, PLAYERS, 3)
states = np.memmap(d / "states.bin", "u1").reshape(-1, LAYOUTS, PLAYERS)
groups = np.memmap(d / "groups.bin", "<u4").reshape(-1, PLAYERS)
maps = np.memmap(d / "maps.bin", "u1").reshape(-1, 8 + 960 * 1280)
links = np.fromfile(d / "links.bin", "<u4").reshape(-1, 4)
grounds = np.loadtxt(d / "grounds.tsv", ndmin=2)
series = np.loadtxt(d / "series.tsv").reshape(-1, LAYOUTS, 5)
first = int(series[0, 0, 0])
heads = np.array(maps[:, :8]).view("<u4")
seconds = range(first + first % 2, first + len(states), 2)
rows, columns = np.mgrid[0:960, 0:1280]
centers = WEST + (columns + 0.5) * SIDE, SOUTH + (rows + 0.5) * SIDE

reach = 300 // SIDE
dy, dx = np.mgrid[-reach:reach + 1, -reach:reach + 1]
disc = np.hypot(dx, dy) * SIDE <= 300
dy, dx = dy[disc], dx[disc]
# An owner may linger up to the margin. A map pixel is 25 m wide, hence the rounding.
close = np.hypot(dx, dy) * SIDE <= margin + SIDE * 1.5


def map_at(layout, frame):
    """The map, with the ground that each fight keeps."""
    last = np.where((heads[:, 1] == layout) & (heads[:, 0] <= frame))[0][-1]
    raster = np.array(maps[last, 8:]).reshape(960, 1280)
    kept = grounds[(grounds[:, 0] == frame) & (grounds[:, 1] == layout)]
    for _, _, x, y, server in kept[::-1]:
        raster[np.hypot(centers[0] - x, centers[1] - y) < 100] = server
    return raster


def recount(layout, frame, owners):
    raster, at = map_at(layout, frame), places[frame - first, :, :2].astype(float)
    x = np.clip((at[:, 0] - WEST) // SIDE, 0, 1279).astype(int)
    y = np.clip((at[:, 1] - SOUTH) // SIDE, 0, 959).astype(int)
    around = raster[np.clip(y[:, None] + dy, 0, 959), np.clip(x[:, None] + dx, 0, 1279)]
    held = (around[:, close] == owners[:, None]).any(1)
    if layout >= len(NAMES):
        # A group may stay while one member is still inside.
        group = groups[(frame - seconds[0]) // 2]
        kept = np.isin(group, group[held & (group != ALONE)])
        held |= kept
    seen = np.stack([(around == z).any(1) for z in range(16)], 1)
    for i in np.where(raster[y, x] != owners)[0]:
        seen[np.hypot(*(at - at[i]).T) < 300, owners[i]] = True
    seen[np.arange(PLAYERS), owners] = False
    return (~held).mean(), seen.sum()


def cut(layout, sample):
    owners = states[:, layout] & 15
    pairs = links[np.isin(links[:, 0], sample)]
    t = pairs[:, 0] - first
    split = owners[t, pairs[:, 1]] != owners[t, pairs[:, 2]]
    return [int(split[pairs[:, 3] == kind].sum()) for kind in range(3)]


ok = True
totals = [line.split("\t") for line in (d / "totals.tsv").read_text().split("\n")[1:-1]]
print("rule      layout    wrong server  ghosts: simulator, recount, gap   cut friends, chases, shots: recount  simulator")
for layout in range(LAYOUTS):
    ghosts, counted, wrongs = 0, 0, []
    for frame in list(seconds)[1::len(seconds) // 6]:
        wrong, found = recount(layout, frame, states[frame - first, layout] & 15)
        wrongs.append(wrong)
        ghosts += series[frame - first, layout, 2]
        counted += found
    gap = counted / ghosts - 1
    found, told = cut(layout, seconds), [int(v) for v in totals[layout][-5::2]]
    print(f"{RULES[layout // 5]:9} {NAMES[layout % 5]:9} {np.mean(wrongs):10.3%} {ghosts:14.0f} {counted:8.0f} {gap:7.1%}   {found}  {told}")
    ok &= np.mean(wrongs) < 0.02 and abs(gap) < 0.05 and found == told

frame = seconds[50]
owners = (states[frame - first, 0] & 15).copy()
clean = recount(0, frame, owners)
owners[:] = np.where(np.arange(PLAYERS) % 20 == 0, (owners + 1) % 16, owners)
planted = recount(0, frame, owners)
print(f"planted fault, 5% of owners changed: wrong server {clean[0]:.3%} then {planted[0]:.3%}, ghosts {clean[1]} then {planted[1]}")
ok &= planted[0] > 0.04
print("PASS" if ok else "FAIL")
sys.exit(not ok)
