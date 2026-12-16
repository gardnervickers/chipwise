"""Keep the cut history fixed and screen alternative returns in that same history."""

import json
import sys
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path

from plan import rings, rounded
from screen import inspect
from shapely import LineString, Point
from shapely.ops import nearest_points


def corridor(ps, inside):
    if inside.is_empty:
        return []
    via = [complex(*nearest_points(Point(x), inside)[1].coords[0]) for x in ps]
    return rounded([complex(*ps[0]), *via, complex(*ps[-1])])


def guarded(job):
    t, k = job
    level = t / "levels" / f"{k}.txt"
    r = float(level.read_text().split()[0])
    region = rings(level, "D")
    folder = t / "branches"

    def load(mode):
        return json.loads((folder / f"{k}.{mode}.json").read_text())["paths"]

    paths = load("fixed")
    exact = load("exact")
    smooth = load("smooth")
    assert all(
        p == q == s for p, q, s in zip(paths, exact, smooth, strict=True) if p["t"] != 1
    )
    bad = set(inspect(t, r, paths, 720, 0.02))
    options = {}
    for i in sorted(bad):
        ps = exact[i]["p"]
        choices = [smooth[i]["p"]]
        for gap in (0.015, 0.05, 0.12):
            xy = corridor(ps, region.buffer(-gap * r))
            if len(xy) > 1 and region.covers(LineString(xy)):
                choices.append(xy)
        choices.append(ps)
        options[i] = choices
    if bad:
        tests = []
        ids = {}
        for i, path in enumerate(paths):
            if path["t"] != 1:
                tests.append(path)
            elif i in bad:
                ids[i] = len(tests)
                tests.extend({"t": 1, "p": xy} for xy in options[i])
        refused = inspect(t, r, tests, 720, 0.02)
        for i in sorted(bad):
            for j, xy in enumerate(options[i]):
                if ids[i] + j not in refused:
                    paths[i]["p"] = xy
                    break
            else:
                raise ValueError(f"Unresolved return {i} on {k}")
    print(k, len(bad), flush=True)
    (folder / f"{k}.guard.json").write_text(json.dumps({"paths": paths}))


if __name__ == "__main__":
    with ProcessPoolExecutor(max_workers=3) as pool:
        list(pool.map(guarded, [(Path(sys.argv[1]), k) for k in sys.argv[2:]]))
