"""Chronological Fusion travel and independent planar coverage on either side of a connector."""

import csv
import json
import sys
from itertools import pairwise
from math import dist
from pathlib import Path

from bench import geometry, here, read, suite
from score import material_left
from shapely import box
from shapely.affinity import scale


def save(name, rows):
    with (Path(sys.argv[1]) / name).open("w") as f:
        w = csv.DictWriter(f, rows[0], lineterminator="\n")
        w.writeheader()
        w.writerows(rows)


def zones(folder):
    for name, case in suite().items():
        if not (name.startswith("gallery") or name in ("fork", "chamber")):
            continue
        sign = -1 if name == "galleryflip" else 1
        reachable = geometry(case)[3]
        for method in ["continuous", "fusion"]:
            data = json.loads((folder / "paths" / f"{name}.{method}.json").read_text())
            left = material_left(data, reachable, 3, 64)
            seq = ""
            lifts = down = direct = 0
            travel = set()
            # Use raw Fusion labels to distinguish true cut points from blended leads.
            if method == "fusion":
                moves = (
                    (
                        2
                        if kind == "rapid" or abs(h + 2) > 1e-5
                        else {2: 0, 5: 1, 6: 3}.get(m, 4),
                        x,
                    )
                    for kind, m, (x, _, h), _ in read(name)
                )
            else:
                moves = ((p["t"], x) for p in data["paths"] for x, _ in p["p"])
            for t, x in moves:
                if t != 0:
                    travel.add(t)
                    continue
                side = "F" if sign * x <= 35 else "C" if sign * x >= 57 else ""
                if not side:
                    continue
                if seq and seq[-1] != side:
                    if 2 in travel or 3 in travel:
                        lifts += 1
                    elif 1 in travel or 4 in travel:
                        down += 1
                    else:
                        direct += 1
                if not seq or seq[-1] != side:
                    seq += side
                travel.clear()
            row = {
                "case": name,
                "method": method,
                "visits": seq,
                "cut_only": direct,
                "linked_down": down,
                "reentry": lifts,
            }
            for label, a, b in [
                ("fork", -100, 35),
                ("join", 35, 57),
                ("chamber", 57, 150),
            ]:
                region = scale(box(a, -100, b, 100), xfact=sign, origin=(0, 0))
                area = region.intersection(reachable).area
                row[label + "_left_pct"] = (
                    round(region.intersection(left).area * 100 / area, 3)
                    if area
                    else ""
                )
            yield row


def visits(name):
    last = None
    gap = []
    for (_, _, a, _), (kind, m, b, _) in pairwise(read(name)):
        if m != 2 or kind == "rapid":
            gap.append((kind, m, a, b))
            continue
        z = round(b[2], 3)
        if last is None or gap or last["z"] != z:
            mode = "first"
            if last:
                mode = (
                    "level"
                    if z != last["z"]
                    else "reentry"
                    if any(
                        k == "rapid" or code == 6 or max(p[2], q[2]) > z + 0.01
                        for k, code, p, q in gap
                    )
                    else "down"
                )
                yield last
            last = {
                "case": name,
                "z": z,
                "arrival": mode,
                "via_mm": round(sum(dist(p, q) for _, _, p, q in gap), 3),
                "start_x": round(a[0], 3),
                "start_y": round(a[1], 3),
                "cut_mm": 0,
            }
            gap = []
        last["cut_mm"] += dist(a, b)
        last.update(end_x=round(b[0], 3), end_y=round(b[1], 3))
    if last:
        yield last


if __name__ == "__main__":
    save("zones.csv", list(zones(Path(sys.argv[1]))))
    rows = []
    for file in sorted((here / "fusion").glob("*.json")):
        if json.loads(file.read_text())["operation"] != "adaptive":
            continue
        for r in visits(file.stem):
            r["cut_mm"] = round(r["cut_mm"], 3)
            rows.append(r)
    save("visits.csv", rows)
