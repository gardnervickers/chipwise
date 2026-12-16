"""Measure entry and transfer decisions from archived Fusion traces, offline."""

import csv
import gzip
import hashlib
import json
import sys
import zipfile
from itertools import groupby, pairwise
from math import dist
from pathlib import Path

from shapely import LineString, box, union_all


def trace(z, meta):
    raw = gzip.decompress(z.read(meta["case"] + ".csv.gz"))
    if hashlib.sha256(raw).hexdigest() != meta["trace_sha256"]:
        raise ValueError(meta["case"])
    rows = list(csv.DictReader(raw.decode().splitlines()))
    assert rows[0]["type"] == "start" and rows[-1]["type"] == "end"
    return [(int(r["movement"]), tuple(float(r[k]) for k in "xyz")) for r in rows[:-1]]


def groups(points):
    for m, span in groupby(pairwise(points), key=lambda pair: pair[1][0]):
        pairs = list(span)
        yield m, [pairs[0][0][1]] + [p[1] for _, p in pairs]


def metrics(points, diameter, family, size):
    runs = list(groups(points))
    cuts = [p for m, p in runs if m == 2]
    ramps = [p for m, p in runs if m == 6]
    crossings = []
    rooms = {
        "merge": (17, 26, 11),
        "neck64": (21, 32, 12),
        "gallery100": (38, 54, 6),
        "galleryopen": (38, 54, 6),
    }
    if family in rooms:
        start, end, y = rooms[family]
        radius = diameter / 2
        prev = None
        high = -2.0
        modes = set()
        for code, (x, _, z) in points:
            high = max(high, z)
            modes.add(code)
            room = "L" if x <= start - radius else "R" if x >= end + radius else None
            if code != 2 or not room:
                continue
            if prev and room != prev:
                mode = (
                    "ramp"
                    if 6 in modes
                    else "lift"
                    if high > -2.0 + 1e-5
                    else "rapid"
                    if 0 in modes
                    else "link"
                    if 5 in modes
                    else "cut/lead"
                )
                crossings.append(f"{prev}{room}-{mode}")
            prev = room
            high = z
            modes.clear()
    result = {
        "ramps": len(ramps),
        "internal_rapids": sum(m == 0 for m, _ in runs[1:-1]),
        "cut_runs": len(cuts),
        "first_cut_x": round(cuts[0][0][0], 3),
        "crossings": " ".join(crossings),
    }
    for label, code in [("cut", 2), ("link", 5), ("ramp", 6)]:
        result[label + "_mm"] = round(
            sum(dist(a, b) for m, p in runs if m == code for a, b in pairwise(p)), 3
        )
    # The middle of a connector excludes a cutter radius at each end.
    if family in rooms and size and end - start > diameter:
        region = box(start + radius, y - size / 2, end - radius, y + size / 2)
    elif family in ("opening", "aperture"):
        region = box(
            3 if family == "aperture" else max(0, size) + 3,
            13 - (size / 2 if family == "aperture" else 4),
            9,
            13 + (size / 2 if family == "aperture" else 4),
        )
    elif family == "island-gap":
        region = box(24 - size / 2, 12, 24 + size / 2, 14)
    else:
        region = None
    if region is not None and region.area > 0:
        sweeps = []
        for m, p in runs:
            if m in (0, 5):
                continue
            for a, b in pairwise(p):
                if max(abs(a[2] + 2), abs(b[2] + 2)) > 1e-5:
                    continue
                if (
                    max(a[0], b[0]) + diameter / 2 < region.bounds[0]
                    or min(a[0], b[0]) - diameter / 2 > region.bounds[2]
                ):
                    continue
                sweeps.append(
                    LineString([a[:2], b[:2]]).buffer(diameter / 2, quad_segs=32)
                )
        result["mid_swept_pct"] = round(
            100 * region.intersection(union_all(sweeps)).area / region.area, 2
        )
    return result


def collect(z):
    for file in sorted(z.namelist()):
        if (
            not file.endswith(".json")
            or file.endswith("cases.json")
            or file == "tool.json"
        ):
            continue
        meta = json.loads(z.read(file))
        if meta["operation"] != "adaptive2d":
            continue
        inputs = meta["inputs"]
        g = inputs["geometry"]
        k = meta["case"]
        family = inputs["family"] if k.startswith("geom-") else k.split("-")[0]
        size = next((v for key, v in g.items() if key.endswith("_mm")), None)
        if family in ("gallery100", "galleryopen", "neck64"):
            size = round(g["rings"][0][8][1] - g["rings"][0][2][1], 5)
        d = meta["parameters"]["tool_diameter"] * 10
        row = {
            "case": k,
            "family": family,
            "dimension_mm": size,
            "diameter_mm": round(d, 3),
            "status": "trace"
            if meta.get("exported")
            else "empty"
            if "empty" in meta["warning"]
            else "failed",
            "seconds": round(meta.get("time", {}).get("machiningTime", 0), 2)
            if meta.get("exported")
            else "",
        }
        if meta.get("exported"):
            row.update(metrics(trace(z, meta), d, family, size))
        yield row


if __name__ == "__main__":
    with zipfile.ZipFile(sys.argv[1]) as z:
        rows = list(collect(z))
    rows.sort(key=lambda r: (r["family"], r["dimension_mm"] or 0))
    with Path(sys.argv[2]).open("w") as stream:
        w = csv.DictWriter(
            stream, list(dict.fromkeys(k for r in rows for k in r)), lineterminator="\n"
        )
        w.writeheader()
        w.writerows(rows)
