"""Blind synthetic levels. Only the cycle planner gets cross-sections as an extra input."""

import sys
from math import ceil, cos, hypot, pi, sin
from pathlib import Path

from shapely import Point, Polygon, affinity, box
from shapely.geometry.polygon import orient

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "continuous-eval"))
from evaluate import write_level


def channel(length, amplitude, half_width, taper, angle, radius, phase=0):
    # Differentiate the centerline to form the normal. The cosine gives
    # zero slope at the ends, making the caps perpendicular to travel.
    n = ceil(length / (0.055 * radius))
    rails = []
    for i in range(n + 1):
        t = i / n
        theta = 2 * pi * t
        y = amplitude * (1 - cos(theta))
        slope = amplitude * 2 * pi * sin(theta) / length
        h = (half_width + taper * sin(theta + phase)) / hypot(1, slope)
        pair = []
        for side in [-1, 1]:
            x0, y0 = length * t - side * slope * h, y + side * h
            pair.append(
                (
                    x0 * cos(angle) - y0 * sin(angle) - 7.41,
                    y0 * cos(angle) + x0 * sin(angle) + 3.13,
                )
            )
        rails.append(pair)
    right, left = zip(*rails)
    return Polygon([*right, *reversed(left)]), rails


def cases():
    for key, size in [
        ("oblique", (63, 0, 1.86, 0, 0.39, 3)),
        ("swell", (54, 0, 2.3, 0.53, -0.23, 3)),
        ("serpentine", (76, 6.8, 1.73, 0, 0.27, 3)),
        ("compound", (65, -3.8, 1.53, 0.25, -0.58, 2.5, 0.7)),
        ("short", (17, 0, 1.55, 0, 1.15, 2.5)),
    ]:
        domain, rails = channel(*size)
        yield key, size[5], domain, rails
    yield (
        "bevel",
        3,
        Polygon([(0, 0), (31, 0), (40, 6), (33, 19), (8, 23), (0, 15)]),
        None,
    )
    oval = affinity.scale(Point(10, 4).buffer(1, quad_segs=64), 28, 8.2)
    yield "oval", 3, affinity.rotate(oval, 34), None
    yield "wedge", 2.5, Polygon([(-7, -3), (30, 2), (29, 9), (4, 18)]), None
    yield "elbow", 3, box(0, 0, 37, 14).union(box(0, 0, 15, 32)), None
    yield (
        "neck",
        3,
        box(0, 0, 18, 20).union(box(15, 9, 36, 14)).union(box(33, 3, 48, 17)),
        None,
    )


def generate(out):
    out.mkdir(parents=True, exist_ok=True)
    for name, r, domain, rails in cases():
        material = domain.buffer(r, quad_segs=96)
        assert domain.is_valid and material.is_valid
        assert not material.interiors and not domain.interiors
        ring = lambda p: list(orient(p).exterior.coords)[:-1]
        path = out / f"{name}.txt"
        write_level(path, r, 0.3 * r, [ring(domain)], [ring(material)])
        if rails:
            with Path(str(path) + ".rails").open("w") as f:
                for right, left in rails:
                    print(*right, *left, file=f)


if __name__ == "__main__":
    generate(Path(sys.argv[1]))
