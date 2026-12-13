"""Measure planar coverage by flat cutter ends in decoded plate motion.

Run with Python 3.11+ and Shapely 2. Use the fixture's mill numbers and
diameters from the plan summary. The result is a planar diagnostic, not a
solid verification. Arcs in motion.csv are chord samples. Ignore sloping
passes, drills and movements above or below each nominal face.
"""

import csv
import json
import sys
from collections import defaultdict

from shapely import LineString, Point, box, union_all


def rounded(x, y, w, h, r):
    return box(x + r, y + r, x + w - r, y + h - r).buffer(r, quad_segs=96)


def targets():
    land = rounded(11, 7, 44, 44, 7)
    bowl = rounded(15, 11, 36, 36, 4)
    boss = Point(29, 29).buffer(7, quad_segs=96)
    key = rounded(62, 10, 8, 38, 3)
    edge = rounded(75, 17, 20, 24, 5)
    blank = box(0, 0, 88, 58)
    holes = union_all(
        [Point(x, y).buffer(2.75, quad_segs=96) for x in (6, 82) for y in (6, 52)]
    )
    return {
        18: ("deck", (blank - land - key - edge - holes) | boss),
        13: ("shelf", land - bowl),
        11: ("keyway", key),
        9: ("relief", edge & blank),
        6: ("bowl", bowl - boss),
    }


def footprints(rows, diameters):
    runs = defaultdict(list)
    for row in rows:
        if "rapid" in row.get("motion", row["kind"]).lower():
            continue
        z = round(float(row["z0"]))
        if max(abs(float(row[k]) - z) for k in ("z0", "z1")) > 0.001:
            continue
        if row["tool"] not in diameters:
            continue
        start, end = [(float(row["x" + i]), float(row["y" + i])) for i in "01"]
        if start == end:
            continue
        paths = runs[z, diameters[row["tool"]]]
        if paths and paths[-1][-1] == start:
            paths[-1].append(end)
        else:
            paths.append([start, end])
    swept = defaultdict(list)
    for (z, diameter), paths in runs.items():
        for path in paths:
            swept[z].append(LineString(path).buffer(diameter / 2, quad_segs=64))
    return {z: union_all(parts) for z, parts in swept.items()}


def analyze(swept, tolerance):
    for z, (name, face) in targets().items():
        remaining = face - swept.get(z, Point())
        interior = remaining & face.buffer(-tolerance)
        yield {
            "face": name,
            "z_mm": z,
            "area_mm2": round(face.area, 4),
            "uncovered_mm2": round(remaining.area, 5),
            "interior_uncovered_mm2": round(interior.area, 5),
            "witness": None
            if interior.is_empty
            else list(interior.representative_point().coords[0]),
        }


if __name__ == "__main__":
    with open(sys.argv[1], newline="") as f:
        swept = footprints(csv.DictReader(f), json.loads(sys.argv[2]))
    print(json.dumps(list(analyze(swept, 0.1)), indent=2))
