"""How big do groups get, and how many players does a fighter see?

usage: group_size.py RECORDING...

Reads recordings made by `zoning-study record`, one second out of ten. Compares three rules:
  interacting  only players who fight, chase or travel together
  close fights fights less than 200 m apart also share one group, as the prototype does
  bystanders   whoever is within 100 m of a fight joins too, with their friends
"""
import sys
import numpy as np

PLAYERS, FIRST, GROUND, SIGHT = 10_000, 120, 100.0, 300.0
ALONE = 2**32 - 1
KBITS = 40 * 8 * 20 / 1000  # one visible entity, from docs/architecture.md


def sizes_of(labels, fighters):
    """Sizes of the groups that hold a fighter."""
    names, counts = np.unique(labels, return_counts=True)
    fighting = np.unique(labels[fighters])
    return counts[np.isin(names, fighting)]


def merge(labels, old, new):
    labels[np.isin(labels, old)] = new


for path in sys.argv[1:]:
    places = np.fromfile(f"{path}/places.bin", "<i2").reshape(-1, PLAYERS, 3)
    groups = np.fromfile(f"{path}/groups.bin", "<u4").reshape(-1, PLAYERS)
    roles = np.fromfile(f"{path}/roles.bin", "u1")
    grounds = {}
    for line in open(f"{path}/grounds.tsv"):
        frame, _, x, y, _ = line.split("\t")
        grounds.setdefault(int(frame), set()).add((float(x), float(y)))
    found = {"interacting": [], "close fights": [], "bystanders": []}
    seen, strangers, near = [], [], []
    for second in range(0, len(groups), 10):
        at = places[2 * second, :, :2].astype(float)
        group = groups[second].astype(np.int64)
        alone = group == ALONE
        group[alone] = 2**33 + np.flatnonzero(alone)
        sites = np.array(sorted(grounds.get(FIRST + 2 * second, ())))
        if not len(sites):
            continue
        gap = np.hypot(at[:, None, 0] - sites[None, :, 0], at[:, None, 1] - sites[None, :, 1])
        gang = roles >= 7
        fighters = gang & (group % 3 == 0) & (gap.min(1) < GROUND)
        if not fighters.any():
            continue
        found["interacting"].append(sizes_of(group, fighters))
        apart = np.hypot(*(sites[:, None] - sites[None]).transpose(2, 0, 1))
        cluster = np.arange(len(sites))
        for i, j in np.argwhere(apart < 2 * GROUND):
            cluster[cluster == cluster[j]] = cluster[i]
        for name, inside in (("close fights", fighters), ("bystanders", np.ones(PLAYERS, bool))):
            labels = group.copy()
            for c in np.unique(cluster):
                members = inside & (gap[:, cluster == c].min(1) < GROUND)
                if members.any():
                    merge(labels, np.unique(labels[members]), 2**34 + c)
            found[name].append(sizes_of(labels, fighters))
        for i in np.flatnonzero(fighters):
            close = np.hypot(*(at - at[i]).T) < SIGHT
            seen.append(close.sum() - 1)
            strangers.append((close & (group != group[i])).sum())
    print(path)
    for name, sizes in found.items():
        s = np.concatenate(sizes)
        print(f"  {name:<13} median {np.median(s):4.0f}   95% {np.percentile(s, 95):4.0f}   99% {np.percentile(s, 99):4.0f}   largest {s.max()}")
    for name, v in (("players in sight of a fighter", seen), ("of which strangers", strangers)):
        print(f"  {name:<30} median {np.median(v):4.0f}   95% {np.percentile(v, 95):4.0f}   largest {max(v)}")
    print(f"  1 Mbit/s shows {1000 / KBITS:.0f} entities")
