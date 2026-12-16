"""Generate rounded elbow coupons with independent analytic rails and faceted D."""

import cmath
import math
import sys
from pathlib import Path

from coupons import write_level


def elbow(path, sections, cap_steps, turn):
    a = 1.65
    r = 3.0

    def vertices(steps, d, cap):
        def curve(theta):
            return -1j * turn * 13 * (cmath.exp(1j * turn * theta) - 1)

        stop = math.pi * 0.61
        end = cmath.exp(1j * turn * stop)
        rail = (
            [(-12, 1)]
            + [
                (curve(stop * i / steps), cmath.exp(1j * turn * stop * i / steps))
                for i in range(steps + 1)
            ]
            + [(curve(stop) + 15 * end, end)]
        )

        def arc(at, vec):
            return [
                at - 1j * vec * (a + d) * cmath.exp(1j * math.pi * i / cap)
                for i in range(1, cap)
            ]

        sides = [(p - 1j * v * (a + d), p + 1j * v * (a + d)) for p, v in rail]
        shape = (
            [x for x, y in sides]
            + arc(*rail[-1])
            + [y for x, y in reversed(sides)]
            + arc(-12, -1)
        )
        return sides, [(p.real, p.imag) for p in shape]

    _, ring = vertices(sections, 0, cap_steps)
    _, material = vertices(sections, r, cap_steps)
    write_level(path, r, 0.9, [ring], [material])
    pairs, _ = vertices(144, 0, 72)
    with Path(str(path) + ".rails").open("w") as out:
        for a, b in pairs:
            print(a.real, a.imag, b.real, b.imag, file=out)


if __name__ == "__main__":
    root = Path(sys.argv[1])
    root.mkdir(parents=True, exist_ok=True)
    elbow(root / "elbow.txt", 20, 12, 1)
    elbow(root / "elbow-reverse.txt", 32, 9, -1)
