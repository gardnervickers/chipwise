"""Replace sharp returns with arc-line-arc paths. Replay still required."""

import json
import sys
from cmath import phase, rect
from itertools import groupby, pairwise
from math import asin, ceil, tau
from pathlib import Path

from shapely import LineString, prepare

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "roughing-comparison"))
from score import rings


def arc(center, x, y, sign, r):
    angle = (phase((y - center) / (x - center)) * sign) % tau
    if angle > tau * 0.65:
        return []
    n = max(1, ceil(angle / 0.1))
    return [center + (x - center) * rect(1, sign * angle * i / n) for i in range(n)] + [
        y
    ]


def join(a, u, b, v, r):
    for s in [1, -1]:
        for t in [1, -1]:
            c = a + s * 1j * r * u
            d = b + t * 1j * r * v
            if abs(d - c) <= abs(t - s) * r + 1e-8:
                continue
            h = rect(1, phase(d - c) - asin((t - s) * r / abs(d - c)))
            p = c - s * 1j * r * h
            q = d - t * 1j * r * h
            first = arc(c, a, p, s, r)
            last = arc(d, q, b, t, r)
            if first and last:
                yield first + last


def points(ps):
    return [complex(*p) for p in ps]


def blend(raw, region, r):
    paths = raw["paths"]
    prepare(region)
    for prev, link, nxt in zip(paths, paths[1:], paths[2:]):
        if (prev["t"], link["t"], nxt["t"]) != (0, 1, 0):
            continue
        ps = points(link["p"])
        a, b = ps[0], ps[-1]
        u = a - complex(*prev["p"][-2])
        v = complex(*nxt["p"][1]) - b
        if min(abs(u), abs(v), abs(b - a)) < 0.001:
            continue
        u /= abs(u)
        v /= abs(v)
        dirs = (
            [u]
            + [(y - x) / abs(y - x) for x, y in pairwise(ps) if abs(y - x) > 0.001]
            + [v]
        )
        if all((x / y).real > 0.5 for x, y in pairwise(dirs)):
            continue
        length = sum(abs(x - y) for x, y in pairwise(ps))
        for scale in (0.5, 0.25, 0.125):
            trials = []
            for candidate in join(a, u, b, v, r * scale):
                xy = [
                    p
                    for p, _ in groupby(
                        [[round(z.real, 4), round(z.imag, 4)] for z in candidate]
                    )
                ]
                line = LineString(xy)
                if line.length <= length + 1.5 * r and region.covers(line):
                    trials.append((line.length, xy))
            if trials:
                link["p"] = min(trials)[1]
                break
    return raw


if __name__ == "__main__":
    t = Path(sys.argv[1])
    for k in sys.argv[2:]:
        level = t / "levels" / f"{k}.txt"
        r = float(level.read_text().split()[0])
        path = t / "branches" / f"{k}.exact.json"
        out = blend(json.loads(path.read_text()), rings(level, "D"), r)
        (t / "branches" / f"{k}.smooth.json").write_text(json.dumps(out))
