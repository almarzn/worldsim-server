"""Score the layouts with the rule of README.md.

usage: report.py tune  TUNE.tsv[,MORE.tsv] TUNED.tsv     pick each layout's best settings
       report.py score RUN.tsv                rank the layouts
       report.py video RUN.tsv RESULTS.json   write the numbers that the video shows
"""
import csv
import json
import math
import statistics
import sys
from collections import defaultdict

METRICS = ("ghosts", "handovers", "peak_25")
QUALIFY = 2.0


def geomean(values):
    return math.exp(statistics.fmean(math.log(v) for v in values))


def load(path):
    rows = []
    for name in path.split(","):
        with open(name) as f:
            rows += csv.DictReader(f, delimiter="\t")
    return rows


def score(rows, base, weights=(1, 1, 1), metrics=METRICS):
    """Geometric mean of each metric over the fixed grid, across all cases."""
    logs = []
    for r in rows:
        b = base[r["scenario"], r["mix"], r["seed"]]
        logs.append(sum(w * math.log(float(r[m]) / float(b[m])) for w, m in zip(weights, metrics)) / sum(weights))
    return math.exp(statistics.fmean(logs))


def grid_of(rows):
    return {(r["scenario"], r["mix"], r["seed"]): r for r in rows if r["layout"] == "Grid"}


def cross_share(rows):
    """Mean share of shots whose target is on another server, over the runs with fights."""
    fights = [int(r["crossed"]) / int(r["shots"]) for r in rows if int(r.get("shots") or 0)]
    return statistics.fmean(fights) if fights else None


def crossed(rows):
    share = cross_share(rows)
    return "none" if share is None else f"{share:.2%}"


def rush_peak(rows):
    return max(statistics.median(float(r["peak_25"]) for r in rows if r["scenario"] == "RushHour" and r["mix"] == mix)
               for mix in {r["mix"] for r in rows})


def tune(path, out):
    rows, groups = load(path), defaultdict(list)
    base = grid_of(rows)
    for r in rows:
        groups[r["layout"], r["border"], r["trigger"]].append(r)
    best = {}
    print("layout    border trigger  score  rush peak  ghosts handovers  worst peak")
    for (layout, border, trigger), g in groups.items():
        value, peak = score(g, base), rush_peak(g)
        worst = max(float(r["peak_25"]) for r in g)
        print(f"{layout:9} {border:>5} {trigger:>6} {value:7.3f} {peak:8.2f} "
              f"{geomean(float(r['ghosts']) for r in g):9.3f} {geomean(float(r['handovers']) for r in g):9.3f} {worst:9.2f}")
        key = (peak >= QUALIFY, value)
        if layout not in best or key < best[layout][0]:
            best[layout] = (key, border, trigger)
    order = ("Grid", "Quadtree", "Cells", "Voronoi", "Kd")
    with open(out, "w") as f:
        f.writelines(f"{layout}\t{best[layout][1]}\t{best[layout][2]}\n" for layout in order)
    print(open(out).read())


def rank(path):
    rows, groups = load(path), defaultdict(list)
    base, seeds = grid_of(rows), sorted({r["seed"] for r in rows})
    for r in rows:
        groups[r["layout"]].append(r)
    names = sorted(groups, key=lambda n: score(groups[n], base))
    print(f"{len(rows)} runs, seeds {','.join(seeds)}, {rows[0]['servers']} servers, air layer {rows[0]['air']}\n")
    print("layout     score  by seed          rush peak  qualifies")
    for n in names:
        by_seed = [score([r for r in groups[n] if r["seed"] == s], base) for s in seeds]
        peak = rush_peak(groups[n])
        print(f"{n:9} {score(groups[n], base):6.3f}  {min(by_seed):.3f} to {max(by_seed):.3f}  {peak:8.2f}  {peak < QUALIFY}")
    print("\nmedian over seeds")
    print("scenario  mix     layout     ghosts  handovers/min  of which moved map  bounces  busiest  rebalances  updates/s  cross-server shots")
    for case in sorted({(r["scenario"], r["mix"]) for r in rows}):
        for n in names:
            g = [r for r in groups[n] if (r["scenario"], r["mix"]) == case]
            m = {k: statistics.median(float(r[k]) for r in g) for k in
                 ("ghosts", "handovers", "migrated", "bounces", "peak_25", "rebalances")}
            print(f"{case[0]:9} {case[1]:7} {n:9} {m['ghosts']:7.3f} {m['handovers']:13.3f} {m['migrated']:19.3f} "
                  f"{m['bounces']:8.2%} {m['peak_25']:8.2f} {m['rebalances']:11.0f} {m['ghosts'] * 10_000 * 20:10.0f}  {crossed(g)}")
    print("\nranking of the qualified layouts under other weights (ghosts, handovers, busiest server)")
    fit = [n for n in names if rush_peak(groups[n]) < QUALIFY]
    tries = [("1-1-1", (1, 1, 1), METRICS), ("2-1-1", (2, 1, 1), METRICS), ("1-2-1", (1, 2, 1), METRICS),
             ("1-1-2", (1, 1, 2), METRICS), ("1-1-4", (1, 1, 4), METRICS)]
    tries += [(f"ghost costs {c / 100}", (1, 1, 1), ("ghosts", "handovers", f"peak_{c}")) for c in (0, 50, 100)]
    for label, weights, metrics in tries:
        result = sorted((score(groups[n], base, weights, metrics), n) for n in fit)
        print(f"{label:17}", "  ".join(f"{n} {v:.3f}" for v, n in result))


def video(path, out):
    rows, groups = load(path), defaultdict(list)
    base = grid_of(rows)
    for r in rows:
        groups[r["layout"]].append(r)
    order = sorted(groups, key=lambda n: (rush_peak(groups[n]) >= QUALIFY, score(groups[n], base)))
    middle = lambda n, key: statistics.fmean(float(r[key]) for r in groups[n])
    layouts = {n: {"ghosts": 100 * middle(n, "ghosts"), "handovers": 60 * middle(n, "handovers"),
                   "peak": middle(n, "peak_25"), "updates": 200_000 * middle(n, "ghosts"),
                   "bounces": middle(n, "bounces"), "crossed": cross_share(groups[n])} for n in order}
    result = {"runs": len(rows) // len(groups), "order": order, "winner": order[0], "layouts": layouts}
    with open(out, "w") as f:
        json.dump(result, f, indent=1)
    print(open(out).read())


if sys.argv[1] == "tune":
    tune(sys.argv[2], sys.argv[3])
elif sys.argv[1] == "video":
    video(*sys.argv[2:])
else:
    rank(sys.argv[2])
