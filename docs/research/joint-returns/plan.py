"""Offline joint cut extent and rolling return experiment."""

import json
import sys
from concurrent.futures import ProcessPoolExecutor
from itertools import groupby, pairwise
from math import ceil
from pathlib import Path

from shapely import LineString, prepare

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "fronts"))
from blend import join, points, rings


def trims(ps, flags, r):
    # Keep at least half the chords and the first contact on each end.
    yield 0, 0.0
    total = 0
    for i, (x, y) in enumerate(pairwise(ps), 1):
        total += abs(y - x)
        if flags[i - 1] != "0" or i > len(flags) // 2 or total > r:
            break
        if (
            i == 1
            or i == len(flags) // 2
            or flags[i] == "1"
            or total + abs(ps[i + 1] - y) > r
        ):
            yield i, total


def rounded(path):
    return [k for k, _ in groupby([[round(p.real, 4), round(p.imag, 4)] for p in path])]


def inset(ps, r):
    # CCW wall traversal has material-free side to the left. Offset the
    # interior, fading to zero at the two retained cutter contacts.
    length = sum(abs(y - x) for x, y in pairwise(ps))
    result = [ps[0]]
    arc = 0
    for x, y in pairwise(ps):
        if x == y:
            continue
        n = ceil(abs(y - x) / (0.1 * r))
        for i in range(1, n + 1):
            arc += abs(y - x) / n
            delta = min(0.01 * r, 0.12 * arc, 0.12 * (length - arc))
            result.append(x + (y - x) * (i / n + 1j * delta / abs(y - x)))
    result[-1] = ps[-1]
    return rounded(result)


def choose(prev, link, nxt, lf, rf, r, region, moving):
    left = points(prev)[::-1]
    right = points(nxt)
    original = points(link)
    length = sum(abs(y - x) for x, y in pairwise(original))
    dirs = (
        [left[0] - left[1]]
        + [y - x for x, y in pairwise(original)]
        + [right[1] - right[0]]
    )
    dirs = [u / abs(u) for u in dirs if abs(u) > 0.001]
    sharp = any((x / y).real < 0.5 for x, y in pairwise(dirs))
    if not sharp:
        if len(link) > 2:
            bent = inset(original, r)
            if len(bent) > 1 and region.covers(LineString(bent)):
                return 0, 0, bent
        return 0, 0, link
    best = None
    for i, dl in trims(left, lf[::-1], r):
        if i and not moving:
            break
        a = left[i]
        u = a - left[i + 1]
        for j, dr in trims(right, rf, r):
            if j and not moving:
                break
            b = right[j]
            v = right[j + 1] - b
            if min(abs(u), abs(v), abs(a - b)) < 0.001:
                continue
            for scale in (0.125, 0.25, 0.5):
                for path in join(a, u / abs(u), b, v / abs(v), scale * r):
                    distance = sum(abs(y - x) for x, y in pairwise(path))
                    if distance > length + dl + dr + 1.5 * r:
                        continue
                    cost = (
                        distance - 2 * (dl + dr) + 0.0015 * r * (len(path) - 2) / scale
                    )
                    if best and cost >= best[0]:
                        continue
                    xy = rounded(path)
                    if region.covers(LineString(xy)):
                        best = (cost, i, j, xy)
    if best:
        return best[1:]
    return 0, 0, link


def trial(job):
    t, k, mode = job
    level = t / "levels" / f"{k}.txt"
    region = rings(level, "D")
    prepare(region)
    r = float(level.read_text().split()[0])
    folder = t / "branches"
    paths = json.loads((folder / f"{k}.exact.json").read_text())["paths"]
    flags = (folder / f"{k}.trace").read_text().split("|")[1:]
    assert len(paths) == len(flags) and all(
        len(a["p"]) == len(b) + 1 for a, b in zip(paths, flags)
    )
    count = 0
    for idx in range(2, len(paths) - 1, 2):
        prev, link, nxt = paths[idx - 1 : idx + 2]
        assert [prev["t"], link["t"], nxt["t"]] == [0, 1, 0]
        i, j, xy = choose(
            prev["p"],
            link["p"],
            nxt["p"],
            flags[idx - 1],
            flags[idx + 1],
            r,
            region,
            mode == "joint",
        )
        link["p"] = xy
        if i:
            del prev["p"][-i:]
        if j:
            del nxt["p"][:j]
            flags[idx + 1] = flags[idx + 1][j:]
        count += bool(i or j)
    (folder / f"{k}.{mode}.json").write_text(json.dumps({"paths": paths}))
    print(k, mode, count, flush=True)


if __name__ == "__main__":
    with ProcessPoolExecutor(max_workers=3) as pool:
        list(
            pool.map(
                trial,
                [
                    (Path(sys.argv[1]), k, m)
                    for k in sys.argv[2:]
                    for m in ["fixed", "joint"]
                ],
            )
        )
