"""Score the layouts with the rule of README.md.

usage: report.py tune  TUNE.tsv[,MORE.tsv] TUNED.tsv     pick each layout's best settings, with the rule Together
       report.py score RUN.tsv                compare both handover rules, then rank the layouts
       report.py video RUN.tsv RESULTS.json   write the numbers that the video shows
       report.py large RUN.tsv                show how one giant fight loads the busiest server
"""
import csv
import json
import math
import statistics
import sys
from collections import defaultdict

METRICS = ("ghosts", "handovers", "peak_25")
QUALIFY = 2.0
LINKS = ("companions", "chases", "shots")
mean = statistics.fmean


def load(path):
    with open(path) as f:
        return list(csv.DictReader(f, delimiter="\t"))


def grouped(rows, *keys):
    groups = defaultdict(list)
    for r in rows:
        groups[tuple(r[k] for k in keys)].append(r)
    return groups


def together(rows):
    return [r for r in rows if r["rule"] == "Together"]


def grid_of(rows):
    return {(r["mood"], r["seed"]): r for r in together(rows) if r["layout"] == "Grid"}


def score(rows, base, weights=(1, 1, 1), metrics=METRICS):
    """Geometric mean of each metric over the fixed grid, across all cases."""
    logs = [sum(w * math.log(float(r[m]) / float(base[r["mood"], r["seed"]][m])) for w, m in zip(weights, metrics))
            for r in rows]
    return math.exp(mean(logs) / sum(weights))


def cut_share(rows, link):
    return mean(int(r[link + "_cut"]) / int(r[link]) for r in rows)


def worst_peak(rows):
    """Busiest server over the ideal share: the median run of the worst mood."""
    return max(statistics.median(float(r["peak_25"]) for r in g) for g in grouped(rows, "mood").values())


def qualifies(rows):
    return worst_peak(rows) < QUALIFY and not any(int(r[k + "_cut"]) for r in rows for k in LINKS)


def average(rows):
    get = lambda key: mean(float(r[key]) for r in rows)
    return {"ghosts": 100 * get("ghosts"), "handovers": 60 * get("handovers"), "peak": get("peak_25"),
            "updates": 200_000 * get("ghosts"), "bounces": get("bounces"), "rebalances": get("rebalances"),
            **{k: 100 * cut_share(rows, k) for k in LINKS}}


def tune(path, out):
    rows = [r for name in path.split(",") for r in load(name)]
    base, tried = grid_of(rows), defaultdict(list)
    print("layout    border trigger  score  worst peak  ghosts/100  handovers/h  qualifies")
    for (layout, border, trigger), g in grouped(rows, "layout", "border", "trigger").items():
        value, a = score(g, base), average(g)
        print(f"{layout:9} {border:>5} {trigger:>6} {value:7.3f} {worst_peak(g):8.2f} {a['ghosts']:9.1f} "
              f"{a['handovers']:10.2f}  {qualifies(g)}")
        tried[layout].append((not qualifies(g), value, worst_peak(g), border, trigger))
    with open(out, "w") as f:
        for layout in ("Grid", "Quadtree", "Cells", "Voronoi", "Kd"):
            failed, best = min(tried[layout])[:2]
            # Within 1% of the best score, the lightest busiest server wins.
            ties = [t for t in tried[layout] if t[0] == failed and t[1] < best * 1.01]
            _, _, _, border, trigger = min(ties, key=lambda t: t[2])
            f.write(f"{layout}\t{border}\t{trigger}\n")
    print(open(out).read())


def ranking(rows):
    base, groups = grid_of(rows), {n[0]: g for n, g in grouped(together(rows), "layout").items()}
    return base, groups, sorted(groups, key=lambda n: (not qualifies(groups[n]), score(groups[n], base)))


def rank(path):
    rows = load(path)
    base, groups, names = ranking(rows)
    seeds = sorted({r["seed"] for r in rows})
    print(f"{len(rows)} runs, seeds {','.join(seeds)}, {rows[0]['servers']} servers, margin {rows[0]['margin']} m\n")
    print("mean of both moods. Cut = share of the interactions between two servers")
    print("layout    rule      ghosts/100  handovers/h  busiest  bounces  new maps  updates/s  cut: friends  chases   shots")
    for n in names:
        for rule in ("Alone", "Together"):
            g = [r for r in rows if r["layout"] == n and r["rule"] == rule]
            if g:
                a = average(g)
                print(f"{n:9} {rule:9} {a['ghosts']:9.1f} {a['handovers']:12.2f} {a['peak']:8.2f} {a['bounces']:8.2%} "
                      f"{a['rebalances']:9.1f} {a['updates']:10.0f} {a['companions']:12.3f}% {a['chases']:6.2f}% {a['shots']:6.2f}%")
    print("\nrule Together\nlayout     score  by seed          Calm    Wild   worst peak  qualifies")
    for n in names:
        by_seed = [score([r for r in groups[n] if r["seed"] == s], base) for s in seeds]
        moods = [score([r for r in groups[n] if r["mood"] == m], base) for m in ("Calm", "Wild")]
        print(f"{n:9} {score(groups[n], base):6.3f}  {min(by_seed):.3f} to {max(by_seed):.3f}  {moods[0]:.3f}  {moods[1]:.3f} "
              f"{worst_peak(groups[n]):8.2f}  {qualifies(groups[n])}")
    first, second = names[:2]
    pairs = [score([a], base) / score([b], base) - 1 for a in groups[first] for b in groups[second]
             if (a["mood"], a["seed"]) == (b["mood"], b["seed"])]
    print(f"\n{first} against {second}: better in {sum(p < 0 for p in pairs)} runs of {len(pairs)}, "
          f"from {min(pairs):+.1%} to {max(pairs):+.1%}, mean {mean(pairs):+.1%}")
    print("\nother weights (ghosts, handovers, busiest server)")
    tries = [("-".join(map(str, w)), w, METRICS) for w in ((1, 1, 1), (2, 1, 1), (1, 2, 1), (1, 1, 2), (1, 1, 4))]
    tries += [(f"ghost costs {c / 100}", (1, 1, 1), ("ghosts", "handovers", f"peak_{c}")) for c in (0, 50, 100)]
    for label, weights, metrics in tries:
        result = sorted((score(groups[n], base, weights, metrics), n) for n in names if n != "Grid")
        print(f"{label:17}", "  ".join(f"{n} {v:.3f}" for v, n in result))


def video(path, out):
    rows = load(path)
    _, groups, names = ranking(rows)
    alone = {n[0]: average(g) for n, g in grouped([r for r in rows if r["rule"] == "Alone"], "layout").items()}
    result = {"runs": len(groups[names[0]]), "order": names, "layouts": {n: average(groups[n]) for n in names}, "alone": alone}
    with open(out, "w") as f:
        json.dump(result, f, indent=1)


def large(path):
    rows = load(path)
    print(f"{rows[0]['servers']} servers\ngiant fight  busiest: mean     min     max   cut")
    for (size,), g in sorted(grouped(rows, "large_fight").items(), key=lambda item: int(item[0][0])):
        peaks = [float(r["peak_25"]) for r in g]
        cut = sum(int(r[k + "_cut"]) for r in g for k in LINKS)
        print(f"{size:>11} {mean(peaks):14.2f} {min(peaks):7.2f} {max(peaks):7.2f} {cut:5}")


{"tune": tune, "score": rank, "video": video, "large": large}[sys.argv[1]](*sys.argv[2:])
