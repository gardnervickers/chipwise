"""Compare the final planar layer from each trace against the same incoming material."""

import csv
import gzip
import hashlib
import json
import subprocess
import sys
from concurrent.futures import ProcessPoolExecutor
from itertools import pairwise
from pathlib import Path
from types import SimpleNamespace

from shapely import LineString, Point, Polygon, union_all
from shapely.geometry.polygon import orient

here = Path(__file__).resolve().parent
sys.path.insert(0, str(here.parent / "roughing-comparison"))
sys.path.insert(0, str(here.parent / "continuous-eval"))
from evaluate import write_level
from score import replay, run

sys.path.insert(0, str(here))
from cases import suite


def poly(g):
    if isinstance(g, dict):
        return Point(g["center"]).buffer(g["radius"], quad_segs=128)
    return Polygon(g)


def geometry(case):
    stock = poly(case["stock"])
    pocket, *islands = map(poly, case["rings"])
    target = stock.intersection(pocket).difference(union_all(islands))
    part = stock.difference(target)
    if case["family"] == "open" or not stock.contains(pocket):
        # Only adjacent air is useful for an open entry.
        domain = target.buffer(6).difference(part.buffer(3, quad_segs=96))
    else:
        domain = target.buffer(-3, quad_segs=96)
    reachable = target.intersection(domain.buffer(3, quad_segs=96))
    return target, part, domain, reachable


def contours(shape):
    for p in getattr(shape, "geoms", [shape]):
        q = orient(p)
        for ring in [q.exterior, *q.interiors]:
            yield list(ring.coords)[:-1]


def read(name):
    base = here / "fusion"
    meta = json.loads((base / f"{name}.json").read_text())
    if not meta.get("exported"):
        raise ValueError(meta["warning"].strip() or meta["error"])
    raw = gzip.decompress((base / f"{name}.csv.gz").read_bytes())
    assert hashlib.sha256(raw).hexdigest() == meta["trace_sha256"]
    rows = list(csv.DictReader(raw.decode().splitlines()))
    assert rows[0]["type"] == "start" and rows[-1]["type"] == "end"
    return [
        (r["type"], int(r["movement"]), [float(r[v]) for v in "xyz"], float(r["feed"]))
        for r in rows[:-1]
    ]


def layer(rows, z=-2):
    paths = []
    for (_, _, a, _), (kind, m, b, _) in pairwise(rows):
        if abs(b[2] - z) > 1e-5:
            continue
        if abs(a[2] - z) > 1e-5:
            if paths and paths[-1]["p"][-1] != b[:2]:
                paths.append({"t": 2, "p": [paths[-1]["p"][-1], b[:2]]})
            continue
        if a[:2] == b[:2]:
            continue
        t = 2 if kind == "rapid" else {1: 0, 2: 0, 3: 0, 5: 1, 6: 3}[m]
        if not paths or paths[-1]["t"] != t:
            paths.append({"t": t, "p": [a[:2]]})
        assert paths[-1]["p"][-1] == a[:2]
        paths[-1]["p"].append(b[:2])
    if not paths:
        raise ValueError("No floor motion")
    return {"paths": paths}


def measure(job):
    t, k, case, n = job
    target, part, domain, reachable = geometry(case)
    level = t / "levels" / f"{k}.txt"
    write_level(level, 3, 0.9, list(contours(domain)), list(contours(reachable)))
    args = SimpleNamespace(
        replay=t / "runs",
        sample_step=0.05 / n,
        coverage_step=0.05 / n,
        angles=240 * n,
        feed=600,
        link_feed=1200,
        lift_feed=18000,
        lift_seconds=0,
    )
    result = []
    for m in ["continuous", "wavefront", "fusion"]:
        out = t / "paths" / f"{k}.{m}.json"
        row = {
            "family": case["family"],
            "case": k,
            "method": m,
            "target_mm2": round(target.area, 4),
            "reachable_mm2": round(reachable.area, 4),
        }
        try:
            if m == "fusion":
                data = layer(read(k))
                out.write_text(json.dumps(data))
            else:
                data, _ = run(
                    level,
                    out,
                    f"{t}/driver {{level}}"
                    + (" --continuous" if m == "continuous" else ""),
                    60,
                )
                if not data["paths"]:
                    raise ValueError("No motion")
            stats, _ = replay(level, data, args)
            seconds = json.loads(subprocess.check_output([t / "timing", out]))["xyz_s"]
            lines = [
                LineString(p["p"])
                for p in data["paths"]
                if p["t"] != 2 and len(p["p"]) >= 2
            ]
            row.update(
                status="measured",
                seconds=round(seconds, 3),
                left_pct=round(
                    100 * float(stats["remaining_mm2"]) / float(stats["initial_mm2"]), 4
                ),
                turns=sum(
                    int(stats[a + "_" + b + "_turns_gt90"])
                    for a in ("cut", "link")
                    for b in ("cut", "link")
                ),
                wall_intrusion_mm=round(
                    max(0, 3 - min(part.distance(p) for p in lines)), 5
                ),
            )
            for key in [
                "remaining_mm2",
                "cut_mm",
                "cut_air_mm",
                "cut_peak_deg",
                "cut_p99_deg",
                "cut_peak_width_mm",
                "cut_wrong_mm",
                "link_mm",
                "link_engaged_mm",
                "link_stock_touched_mm2",
                "lift_motions",
                "helix_motions",
                "reversals",
                "long_fraction",
                "gaps",
            ]:
                row[key] = stats[key]
        except ValueError as e:
            row.update(status="unavailable", reason=str(e)[:200])
        result.append(row)
        print(k, m, row.get("seconds", row.get("reason")), flush=True)
    return result


if __name__ == "__main__":
    t = Path(sys.argv[1])
    for folder in ["levels", "paths"]:
        (t / folder).mkdir(exist_ok=True)
    with ProcessPoolExecutor(max_workers=3) as pool:
        rows = [
            r
            for group in pool.map(
                measure, [(t, k, c, int(sys.argv[2])) for k, c in suite().items()]
            )
            for r in group
        ]
    with (t / "scores.csv").open("w") as f:
        w = csv.DictWriter(
            f, list(dict.fromkeys(k for r in rows for k in r)), lineterminator="\n"
        )
        w.writeheader()
        w.writerows(rows)
