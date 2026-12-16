"""Supply reference sections from the CAD brief. Keep the native level polygons."""

import math
import sys
from pathlib import Path

from score import rings
from shapely import LineString, Point


def reference():
    # Four straights and three semicircles from the return plate generator.
    for lane in range(4):
        side = 1 if lane % 2 == 0 else -1
        y = 17 + 18 * lane
        for j in range(421):
            yield complex(66 + side * (j / 5 - 42), y), complex(0, side)
        if lane < 3:
            for j in range(1, 201):
                a = j * math.pi / 201
                yield (
                    complex(
                        66 + side * (42 + 9 * math.sin(a)), y + 9 * (1 - math.cos(a))
                    ),
                    complex(-math.sin(a), side * math.cos(a)),
                )


def section(region, center, normal, radius):
    def xy(z):
        return z.real, z.imag

    c = Point(xy(center))
    cut = LineString(
        [xy(center - 2 * radius * normal), xy(center + 2 * radius * normal)]
    )
    pieces = cut.intersection(region)
    parts = getattr(pieces, "geoms", [pieces])
    (segment,) = [part for part in parts if part.distance(c) < 1e-8]
    assert segment.length < 2 * radius
    return (*segment.coords[0], *segment.coords[-1])


def extract(level, target):
    # Remove only disconnected, unstocked domains. Both controls and
    # experiment use the same channel and exact incoming material.
    domain = rings(level, "D")
    stock = rings(level, "M")
    (component,) = [
        p for p in getattr(domain, "geoms", [domain]) if p.intersects(stock)
    ]
    lines = level.read_text().splitlines()
    r = float(lines[0].split()[0])
    parts = list(component.exterior.coords)[:-1]
    with target.open("w") as f:
        print(lines[0], file=f)
        print("D", len(parts), *(v for p in parts for v in p), file=f)
        for line in lines[1:]:
            if line.startswith("M "):
                print(line, file=f)
    assert rings(target, "D").equals(component)
    with Path(str(target) + ".rails").open("w") as f:
        for c, n in reference():
            print(*section(component, c, n, r), file=f)


if __name__ == "__main__":
    extract(Path(sys.argv[1]), Path(sys.argv[2]))
