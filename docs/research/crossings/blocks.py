"""Exchange adjacent independent runs while keeping every cut directed."""

import json
import sys
from concurrent.futures import ProcessPoolExecutor
from itertools import pairwise
from math import dist
from pathlib import Path

from order import predecessors
from transitions import cost, inspect, options, prepare, rings, write


def swaps(pred):
    # Left and right runs can exchange positions if all cross pairs commute.
    # Start and end fixed so exchanges own exactly three links.
    for mid in range(2, len(pred) - 1):
        last = 0
        for end in range(mid + 1, len(pred)):
            last = max(last, (pred[end - 1] & ((1 << mid) - 1)).bit_length())
            if last >= mid:
                break
            for start in range(max(1, last), mid):
                yield start, mid, end


def select(candidates):
    # Weighted interval scheduling over disjoint replaced links.
    from bisect import bisect_left

    ends = []
    best = [(0, [])]
    for save, a, b, c in sorted(candidates, key=lambda p: p[3]):
        total, plan = best[bisect_left(ends, a)]
        best.append(max(best[-1], (total + save, plan + [(a, b, c)])))
        ends.append(c)
    return best[-1][1]


def run(job):
    t, k = job
    folder = t / "branches"
    level = t / "levels" / f"{k}.txt"
    r = float(level.read_text().split()[0])
    region = rings(level, "D")
    prepare(region)
    original = json.loads((folder / f"{k}.guard.json").read_text())["paths"]
    cuts = [p["p"] for p in original if not p["t"]]
    original_links = [p["p"] for p in original if p["t"] == 1]

    def price(i, j, p):
        return cost(cuts[i], p, cuts[j], r, 1.0)

    prices = [price(i, i + 1, p) for i, p in enumerate(original_links)]
    joins = {(i, i + 1): p for i, p in enumerate(original_links)}

    def edge(i, j):
        if (i, j) not in joins:
            proposals = options(cuts[i], cuts[j], r, region)
            joins[i, j] = min(proposals, key=lambda p: price(i, j, p), default=None)
        return joins[i, j]

    moves = []
    for a, b, c in swaps(predecessors(cuts, r)):
        old = prices[a - 1] + prices[b - 1] + prices[c - 1]
        pairs = [(a - 1, b), (c - 1, a), (b - 1, c)]
        if sum(dist(cuts[i][-1], cuts[j][0]) for i, j in pairs) >= old:
            continue
        if any(edge(i, j) is None for i, j in pairs):
            continue
        saving = old - sum(price(i, j, edge(i, j)) for i, j in pairs)
        if saving > 1e-5:
            moves.append((saving, a, b, c))
    accepted = select(moves)

    def assemble():
        ids = list(range(len(cuts)))
        for a, b, c in accepted:
            ids[a:c] = ids[b:c] + ids[a:b]
        return write(
            folder,
            k,
            "blocks",
            original[0],
            [cuts[i] for i in ids],
            [edge(i, j) for i, j in pairwise(ids)],
        )

    paths = assemble()
    count = len(accepted)
    if accepted:
        bad = inspect(t, r, paths, 720, 0.02)
        # Only exchanges containing a failing link can affect that link's
        # history. Cuts after the exchanged interval see the original union.
        accepted = [
            (a, b, c)
            for a, b, c in accepted
            if not any(2 * a <= i <= 2 * c for i in bad)
        ]
        if len(accepted) != count:
            assemble()
    print(k, len(moves), count, len(accepted), flush=True)


if __name__ == "__main__":
    with ProcessPoolExecutor(max_workers=3) as pool:
        list(pool.map(run, [(Path(sys.argv[1]), k) for k in sys.argv[2:]]))
