"""Search for alternate orders of nonintersecting cutter sweeps."""

import json
import sys
from concurrent.futures import ProcessPoolExecutor
from itertools import pairwise
from math import dist
from pathlib import Path

from shapely import LineString, STRtree


def predecessors(cuts, r):
    lines = [LineString(c) for c in cuts]
    tree = STRtree(lines)
    return [
        sum(
            1 << int(j)
            for j in tree.query(line, predicate="dwithin", distance=2 * r + 0.0002)
            if j < i
        )
        for i, line in enumerate(lines)
    ]


def search(cuts, r, width=64):
    # First cut follows the entry. State is (remaining cuts, last cut).
    pred = predecessors(cuts, r)
    n = len(cuts)
    start = (1 << n) - 2
    beam = {(start, 0): (0.0, (0,))}
    counts = []
    cache = {}
    for _ in range(n - 1):
        new = {}
        for (mask, last), (cost, path) in beam.items():
            if mask not in cache:
                first = (mask & -mask).bit_length() - 1
                cache[mask] = [
                    j for j in range(first, n) if mask >> j & 1 and not pred[j] & mask
                ]
            for j in cache[mask]:
                key = mask ^ (1 << j), j
                price = cost + dist(cuts[last][-1], cuts[j][0])
                if key not in new or price < new[key][0]:
                    new[key] = price, path + (j,)
        counts.append(len(new))
        beam = dict(sorted(new.items(), key=lambda p: p[1][0])[:width])
    base = sum(dist(a[-1], b[0]) for a, b in pairwise(cuts))
    value, path = min(beam.values())
    return {
        "original": base,
        "found": value,
        "max_states": max(counts, default=1),
        "pruned": sum(c > width for c in counts),
        "path": path if value < base else tuple(range(n)),
    }


def run(job):
    t, k = job
    p = json.loads((t / "branches" / f"{k}.guard.json").read_text())["paths"]
    r = float((t / "levels" / f"{k}.txt").read_text().split()[0])
    cuts = [s["p"] for s in p if s["t"] == 0]
    out = search(cuts, r)
    (t / "branches" / f"{k}.order").write_text(json.dumps(out))
    print(
        k,
        len(cuts),
        out["max_states"],
        out["pruned"],
        round(out["original"], 2),
        round(out["found"], 2),
        flush=True,
    )


if __name__ == "__main__":
    with ProcessPoolExecutor(max_workers=3) as pool:
        list(pool.map(run, [(Path(sys.argv[1]), k) for k in sys.argv[2:]]))
