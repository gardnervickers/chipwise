"""Compare two registered native leftover CSVs produced by roughing_depth_order."""
import csv
import math
import sys
from collections import defaultdict


def check_slice(before, after, tolerance):
    """Compare co-registered votes and search local original support."""
    assert math.isfinite(tolerance) and tolerance > 0.0
    keys = ("x", "y", "z", "area_mm2")
    assert len(before) == len(after) and before
    assert all(tuple(a[k] for k in keys) == tuple(b[k] for k in keys)
               for a, b in zip(before, after))
    xs = sorted({float(row["x"]) for row in before})
    ys = sorted({float(row["y"]) for row in before})
    assert len(xs) > 1 and len(ys) > 1 and len(xs) * len(ys) == len(before)
    nx, ny = len(xs), len(ys)
    dx, dy = xs[1] - xs[0], ys[1] - ys[0]
    rx, ry = math.ceil(tolerance / dx), math.ceil(tolerance / dy)
    nearby = sorted((math.hypot(dx * x, dy * y), x, y)
                    for x in range(-rx, rx + 1) for y in range(-ry, ry + 1)
                    if math.hypot(dx * x, dy * y) <= tolerance + 1e-12)
    area = float(before[0]["area_mm2"])
    for key in ("plan_inside", "posted_inside", "posted_x_ray", "posted_y_ray", "posted_z_ray"):
        original, candidate = [
            {i for i, row in enumerate(rows) if row[key] == "true"}
            for rows in (before, after)
        ]
        gained, lost = candidate - original, original - candidate
        unsupported = []
        maximum_support_distance = 0.0
        for i in gained:
            x, y = i % nx, i // nx
            distance = next((distance for distance, a, b in nearby
                             if 0 <= x + a < nx and 0 <= y + b < ny
                             and (y + b) * nx + x + a in original), None)
            if distance is not None:
                maximum_support_distance = max(maximum_support_distance, distance)
            elif rx <= x < nx - rx and ry <= y < ny - ry:
                unsupported.append(i)
        first = min(unsupported) if unsupported else None
        witness = tuple(before[first][key] for key in ("x", "y", "z")) if first is not None else None
        print(f"{key}: added {len(gained)} ({len(gained) * area:.6f} mm²), "
              f"removed {len(lost)} ({len(lost) * area:.6f} mm²), "
              f"maximum observed support distance {maximum_support_distance:.6f} mm, "
              f"interior additions without support within {tolerance:.3f} mm {len(unsupported)}, "
              f"first {witness}")


def load_rows(path):
    with open(path, newline="") as file:
        return list(csv.DictReader(file))


rows_a, rows_b = map(load_rows, sys.argv[1:3])
if rows_a and "plan_inside" in rows_a[0]:
    check_slice(rows_a, rows_b, float(sys.argv[3]) if len(sys.argv) > 3 else 0.1)
    sys.exit(0)

before, after = ({int(row["index"]): row for row in rows} for rows in (rows_a, rows_b))
shared = before.keys() & after.keys()
for i in shared:
    assert all(before[i][k] == after[i][k] for k in ("x", "y", "z", "voxel_mm3"))
if before and after:
    assert next(iter(before.values()))["voxel_mm3"] == next(iter(after.values()))["voxel_mm3"]
a = before.keys() - shared
b = after.keys() - shared
print(f"Leftover voxels: {len(before)} → {len(after)}. Shared {len(shared)}, "
      f"removed in candidate {len(a)}, added in candidate {len(b)}")
for label, rows, changed in [("removed", before, a), ("added", after, b)]:
    groups = defaultdict(list)
    for i in sorted(changed):
        point = rows[i]
        normal = [float(point[name]) for name in ("nx", "ny", "nz")]
        # Axial, long-face and curved transition bands are diagnostics.
        # Face IDs and raw normals remain available for exact follow-up.
        if abs(normal[2]) > 0.96:
            surface = "axial"
        elif abs(normal[2]) > 0.3:
            surface = "transition"
        elif min(abs(normal[0]), abs(normal[1])) < 0.10:
            surface = "axis-aligned wall"
        else:
            surface = "curved/oblique wall"
        groups[(surface, int(point["face"]))].append(point)
    for (surface, face), points in sorted(groups.items(), key=lambda p: -len(p[1])):
        volume = math.fsum(float(p["voxel_mm3"]) for p in points)
        max_dist = max(float(p["distance_mm"]) for p in points)
        bounds = [(min(float(p[k]) for p in points), max(float(p[k]) for p in points))
                  for k in ("x", "y", "z")]
        print(f"{label}: face {face:3d} {surface:18s} {volume:8.3f} mm³ "
              f"max {max_dist:.4f} mm bounds {bounds}")
