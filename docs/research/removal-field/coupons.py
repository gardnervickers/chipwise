"""Synthetic center domains and their radius-expanded stock footprints."""

import math
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "continuous-eval"))
from evaluate import rectangle, write_level


def oval(rx, ry, n=144):
    return [
        (rx * math.cos(i * math.tau / n), ry * math.sin(i * math.tau / n))
        for i in range(n)
    ]


def offsets(poly, r):
    result = []
    for a, b, c in zip(poly[-1:] + poly[:-1], poly, poly[1:] + poly[:1]):
        lo = math.atan2(a[0] - b[0], b[1] - a[1])
        hi = math.atan2(b[0] - c[0], c[1] - b[1])
        angle = (hi - lo) % math.tau
        if angle > math.pi:
            # Concave corner, intersect the two offset supporting lines.
            bisector = lo + (angle - math.tau) / 2
            reach = r / math.cos((angle - math.tau) / 2)
            result.append(
                (b[0] + reach * math.cos(bisector), b[1] + reach * math.sin(bisector))
            )
            continue
        n = max(1, math.ceil(angle * 24))
        for i in range(n + 1):
            q = lo + angle * i / n
            result.append((b[0] + r * math.cos(q), b[1] + r * math.sin(q)))
    return result


def make(path):
    path.mkdir(exist_ok=True, parents=True)
    for name, poly, r in [
        ("elbow", [(0, 0), (50, 0), (50, 10), (12, 10), (12, 32), (0, 32)], 3),
        (
            "tee",
            [
                (0, 0),
                (45, 0),
                (45, 12),
                (30, 12),
                (30, 25),
                (16, 25),
                (16, 12),
                (0, 12),
            ],
            3,
        ),
        (
            "notch",
            [
                (0, 0),
                (52, 0),
                (52, 22),
                (36, 22),
                (36, 16),
                (14, 16),
                (14, 22),
                (0, 22),
            ],
            3,
        ),
        (
            "star",
            [(0, 0), (18, 5), (36, 0), (32, 12), (36, 24), (18, 19), (0, 24), (4, 12)],
            3,
        ),
        ("round", oval(15, 15), 3),
        ("oval", oval(28, 9), 3),
        ("box", rectangle(0, 0, 34, 24), 3),
        ("thin", rectangle(0, 0, 45, 5), 3),
        ("slot", rectangle(0, 0, 55, 12), 3),
        ("skew", [(-17, -9), (19, -12), (26, 5), (18, 15), (-20, 10)], 3),
        ("wedge", [(0, 0), (34, 0), (5, 26)], 3),
        ("bevel", [(0, 0), (18, -6), (27, 3), (15, 17), (-8, 11)], 2),
        ("fillet", offsets(rectangle(0, 0, 32, 12), 6), 4),
    ]:
        write_level(path / (name + ".txt"), r, 0.3 * r, [poly], [offsets(poly, r)])


if __name__ == "__main__":
    make(Path(sys.argv[1]))
