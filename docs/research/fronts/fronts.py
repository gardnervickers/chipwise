"""Offline schedule trials on the emitted four-decimal field paths."""

import argparse
import json
import sys
from itertools import pairwise
from math import dist
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "removal-field"))
import field
import variants


def unique(cuts):
    seen = set()
    for ps in cuts:
        edges = {tuple(sorted((a, b))) for a, b in pairwise(ps) if a != b}
        if not edges <= seen:
            seen.update(edges)
            yield ps


def merge(cuts, tolerance):
    # Keep distinct branches apart using the whole ordered polyline. Equal
    # vertex count gives a linear correspondence on every intervening chord.
    drop = set()
    for i in range(len(cuts) - 1, 0, -1):
        if i in drop:
            continue
        a = cuts[i]
        for j in range(i - 1, 0, -1):
            b = cuts[j]
            if j in drop or dist(a[0], b[0]) > tolerance:
                continue
            if len(a) != len(b) or any(dist(x, y) > tolerance for x, y in zip(a, b)):
                break
            drop.add(j)
    return [p for i, p in enumerate(cuts) if i not in drop]


def candidates(level, modes):
    r, w, poly = field.ring(level)
    poly = field.normalize(poly)
    entry, raw = field.generate(r, w, poly)
    scheduled = [ps for k, ps in field.schedule(raw, r) if k == 0]
    cuts = [[(round(z.real, 4), round(z.imag, 4)) for z in ps] for ps in scheduled]
    source = {id(c): ps for c, ps in zip(cuts, scheduled)}
    for mode in modes:
        reduced = cuts if mode == "margin" else list(unique(cuts))
        if mode in ("merge", "order"):
            reduced = merge(reduced, r / 100)
        strokes = [source[id(p)] for p in reduced]
        if not strokes or entry[-1] != strokes[0][0]:
            raise ValueError("No continuous entry")
        ordered = (
            field.schedule(strokes, r)
            if mode == "order"
            else [(0, strokes[0])]
            + [
                item
                for a, b in pairwise(strokes)
                for item in ((1, [a[-1], b[0]]), (0, b))
            ]
        )
        routed = field.route(poly, [(3, entry)] + ordered)
        yield mode, variants.rounded(variants.margin(poly, routed))


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("out", type=Path)
    p.add_argument("levels", nargs="+", type=Path)
    args = p.parse_args()
    args.out.mkdir(exist_ok=True, parents=True)
    for level in args.levels:
        for mode, data in candidates(level, ["margin", "exact", "merge", "order"]):
            (args.out / f"{level.stem}.{mode}.json").write_text(json.dumps(data))
            print(level.stem, mode, flush=True)
