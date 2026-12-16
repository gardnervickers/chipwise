"""Sample planar adaptive-drv slot cuts independently of the kernel load model.

Assume solid stock throughout the legal centers' cutter envelope. Each segment
contributes its exact swept capsule after sampling. At interior points only the
leading semicircle can be newly exposed. Count 1-degree bins, from the right
normal towards the left. A clockwise cutter climbs on the right. Helix XY
sweeps seed the plane, links are checked but never credited with cutting.
Report only the middle half of the slot. Midpoint spacing is at most R/20.
The p99 weights engaged samples by travel distance. Peaks are sampled estimates.
"""
import argparse
import json
import math
from collections import defaultdict
from pathlib import Path


def check(paths, length, radius, *, window=None):
    low, high = window if window is not None else (length / 4, 3 * length / 4)
    grid = defaultdict(list)
    cell = radius / 3
    r2 = radius**2
    angles = [math.radians(i - 89.5) for i in range(180)]
    rim = [(radius * math.cos(a), radius * math.sin(a)) for a in angles]

    def cells(lo, hi):
        return range(math.floor((min(lo, hi) - radius) / cell),
                     math.floor((max(lo, hi) + radius) / cell) + 1)

    def cleared(x, y):
        for a, b, u, v, size in reversed(grid.get((x // cell, y // cell), ())):
            dx, dy = x - a, y - b
            t = dx * u + dy * v
            if t >= size:
                dx -= size * u
                dy -= size * v
            elif t > 0:
                if abs(dx * v - dy * u) <= radius:
                    return True
                continue
            if dx * dx + dy * dy <= r2:
                return True
        return False

    cuts = []
    link_peak = 0
    samples = 0
    for path in paths:
        kind, points = path["t"], path["p"]
        if kind == 2:
            continue
        if kind not in (0, 1, 3):
            raise ValueError(f"unknown path kind {kind}")
        for (a, b), (c, d) in zip(points, points[1:]):
            size = math.hypot(c - a, d - b)
            if not size:
                continue
            u, v = (c - a) / size, (d - b) / size
            if kind != 3:
                n = math.ceil(size * 20 / radius)
                for i in range(n):
                    t = (i + 0.5) * size / n
                    x, y = a + t * u, b + t * v
                    if not low <= x <= high:
                        continue
                    exposed = [not cleared(x + u * f - v * s, y + v * f + u * s)
                               for f, s in rim]
                    total = sum(exposed)
                    if kind == 1:
                        link_peak = max(link_peak, total)
                    else:
                        samples += 1
                        if total:
                            cuts.append((total, sum(exposed[90:]), size / n, x, y))
            if kind != 1:
                capsule = a, b, u, v, size
                for ix in cells(a, c):
                    for iy in cells(b, d):
                        grid[ix, iy].append(capsule)

    cuts.sort()
    remaining = 0.99 * sum(row[2] for row in cuts)
    p99 = None
    for angle, _, step, *_ in cuts:
        remaining -= step
        if remaining <= 0:
            p99 = angle
            break
    return dict(cut_samples=samples, active=len(cuts), peak_deg=cuts[-1][0] if cuts else None,
                peak_xy=cuts[-1][3:] if cuts else None, active_length_p99_deg=p99,
                climb_violations=sum(row[1] > 0 for row in cuts),
                peak_left_deg=max((row[1] for row in cuts), default=None),
                link_peak_deg=link_peak)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("path", type=Path)
    parser.add_argument("--length", type=float, required=True)
    parser.add_argument("--radius", type=float, required=True)
    args = parser.parse_args()
    if not (args.length > 0 and args.radius > 0):
        parser.error("length and radius must be positive")
    print(json.dumps(check(json.loads(args.path.read_text())["paths"], args.length, args.radius)))
