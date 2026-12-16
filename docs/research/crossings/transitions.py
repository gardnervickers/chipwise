"""Offline return experiments. Mixed cutting direction is a separate control."""

import json
import sys
from concurrent.futures import ProcessPoolExecutor
from itertools import pairwise
from math import dist
from pathlib import Path

from shapely import LineString, prepare

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "joint-returns"))
from plan import choose, points, rings, rounded
from screen import inspect


def cost(a, p, b, r, penalty):
    u = points([a[-2], *p, b[1]])
    dirs = [(y - x) / abs(y - x) for x, y in pairwise(u) if abs(y - x) >= 0.001]
    abrupt = sum(max(0, 0.5 - (x / y).real) for x, y in pairwise(dirs))
    return sum(map(dist, p, p[1:])) + penalty * r * abrupt


def options(a, b, r, region):
    line = [a[-1], b[0]]
    if dist(*line) < 0.001 or not region.covers(LineString(line)):
        return []
    _, _, arc = choose(
        a, line, b, "1" * (len(a) - 1), "1" * (len(b) - 1), r, region, False
    )
    return [arc, line] if arc != line else [line]


def solve(edges, n):
    # Each state fixes the arrival orientation of the current stroke.
    best = {0: 0}
    history = []
    for i in range(n - 1):
        layer = {}
        for (u, v), (price, p) in edges[i].items():
            if u not in best:
                continue
            entry = (best[u] + price, u, p)
            if v not in layer or entry[0] < layer[v][0]:
                layer[v] = entry
        history.append(layer)
        best = {v: a[0] for v, a in layer.items()}
    end = min(best, key=best.get)
    reverse = [end]
    links = []
    for layer in reversed(history):
        _, end, p = layer[end]
        reverse.append(end)
        links.append(p)
    return reverse[::-1], links[::-1]


def write(folder, k, name, entry, cuts, links):
    paths = [entry, {"t": 0, "p": cuts[0]}]
    for p, c in zip(links, cuts[1:], strict=True):
        paths.extend([{"t": 1, "p": p}, {"t": 0, "p": c}])
    (folder / f"{k}.{name}.json").write_text(json.dumps({"paths": paths}))
    return paths


def mixed(t, k, r, region, paths):
    folder = t / "branches"
    cuts = [[p["p"], p["p"][::-1]] for p in paths if not p["t"]]
    tests = [paths[0]]
    table = []
    for i, (a, b) in enumerate(pairwise(cuts)):
        tests.append({"t": 0, "p": a[0]})
        records = []
        for u, v in [(0, 1), (1, 0), (1, 1)]:
            if not i and u:
                continue
            proposals = options(a[u], b[v], r, region)
            if proposals:
                line = proposals[-1]
                # Avoid grazing an already machined wall after quantization.
                x, y = points(line)
                for side in (1, -1):
                    normal = side * 1j * (y - x) / abs(y - x)
                    p = rounded(
                        [
                            x,
                            x + 0.25 * (y - x) + 0.015 * r * normal,
                            x + 0.75 * (y - x) + 0.015 * r * normal,
                            y,
                        ]
                    )
                    if region.covers(LineString(p)):
                        proposals.append(p)
            for p in proposals:
                records.append((u, v, len(tests)))
                tests.append({"t": 1, "p": p})
        table.append(records)
    refused = inspect(t, r, tests, 360, 0.04)
    for name, penalty in [("shortest", 0), ("gentle", 1)]:
        edges = []
        for i, records in enumerate(table):

            def price(u, v, p, i=i):
                return cost(cuts[i][u], p, cuts[i + 1][v], r, penalty), p

            layer = {(0, 0): price(0, 0, paths[2 * i + 2]["p"])}
            for u, v, j in records:
                if j in refused:
                    continue
                candidate = price(u, v, tests[j]["p"])
                if (u, v) not in layer or candidate < layer[u, v]:
                    layer[u, v] = candidate
            edges.append(layer)
        rev, links = solve(edges, len(cuts))
        write(folder, k, name, paths[0], [p[o] for p, o in zip(cuts, rev)], links)
        print(k, name, sum(rev), flush=True)


def run(job):
    t, k = job
    level = t / "levels" / f"{k}.txt"
    r = float(level.read_text().split()[0])
    region = rings(level, "D")
    prepare(region)
    paths = json.loads((t / "branches" / f"{k}.guard.json").read_text())["paths"]
    mixed(t, k, r, region, paths)


if __name__ == "__main__":
    with ProcessPoolExecutor(max_workers=3) as pool:
        list(pool.map(run, [(Path(sys.argv[1]), k) for k in sys.argv[2:]]))
