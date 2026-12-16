"""Challenge room access as the centre corridor passes through the entry diameter."""

import csv
import sys
from concurrent.futures import ThreadPoolExecutor
from math import cos, radians, sin
from pathlib import Path

from bench import contours, run, write_level
from shapely import box, union_all
from shapely.affinity import rotate


def measure(args):
    root, r, angle, free = args
    # Asymmetric rooms, a long offset connector and rounded reachable corners.
    a = box(0, 0, 6 * r, 5 * r)
    b = box(11 * r, -r, 16 * r, 6 * r)
    bridge = box(5 * r, 1.4 * r, 12 * r, (1.4 + free) * r)
    region = rotate(union_all([a, b, bridge]), angle, origin=(0, 0))
    path = root / f"neck-{r}-{angle}-{free}.txt"
    write_level(
        path,
        r,
        0.3 * r,
        list(contours(region)),
        list(contours(region.buffer(r, quad_segs=64))),
    )
    data, _ = run(
        path, path.with_suffix(".json"), f"{root}/driver {{level}} --continuous", 60
    )
    paths = data["paths"]
    points = [p for m in paths if m["t"] == 0 for p in m["p"]]
    x = [(u * cos(radians(angle)) + v * sin(radians(angle))) / r for u, v in points]
    return [
        r,
        angle,
        free,
        sum(m["t"] == 3 for m in paths),
        round(100 * data["left_mm2"] / data["target_mm2"], 3),
        bool(x and min(x) < 1 and max(x) > 15),
        data["load_max"],
    ]


if __name__ == "__main__":
    jobs = [
        (Path(sys.argv[1]), r, angle, free)
        for r, angle in [(2, 0), (3.25, 27), (5, 92)]
        for free in (
            0.1,
            0.2,
            0.3,
            0.4,
            0.45,
            0.49,
            0.5,
            0.51,
            0.55,
            0.6,
            0.7,
            0.8,
            1.0,
            1.5,
        )
    ]
    w = csv.writer(sys.stdout, lineterminator="\n")
    w.writerow(
        [
            "radius_mm",
            "angle_deg",
            "neck_free_over_radius",
            "entries",
            "grid_left_pct",
            "both_ends",
            "max_load_ratio",
        ]
    )
    with ThreadPoolExecutor(2) as pool:
        w.writerows(pool.map(measure, jobs))
