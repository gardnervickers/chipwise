"""Separate rail fitting experiment. Verify every emitted XY segment against D."""

import argparse
from collections import defaultdict
import json
import math
from pathlib import Path
import sys
import time

import plan


def coordinates(domain, paths):
    for p in domain:
        yield p.real
        yield p.imag
    for _, path in paths:
        for p in path:
            yield p.real
            yield p.imag


def orient(a, b, c):
    return (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])


def intersects(a, b, c, d):
    for i in (0, 1):
        if min(a[i], b[i]) > max(c[i], d[i]) or min(c[i], d[i]) > max(a[i], b[i]):
            return False
    return (
        orient(a, b, c) * orient(a, b, d) <= 0
        and orient(c, d, a) * orient(c, d, b) <= 0
    )


def contained(domain, paths, pitch):
    # Losslessly lift all the binary64 points to one integer lattice.
    shift = max(
        pitch.as_integer_ratio()[1].bit_length(),
        max(x.as_integer_ratio()[1].bit_length() for x in coordinates(domain, paths)),
    )

    def lattice(x):
        n, d = x.as_integer_ratio()
        return n << (shift - d.bit_length())

    def point(z):
        return lattice(z.real), lattice(z.imag)

    step = max(1, lattice(pitch))

    def bins(a, b, i):
        return range(min(a[i], b[i]) // step, max(a[i], b[i]) // step + 1)

    grid = defaultdict(list)
    rows = defaultdict(list)
    ring = [point(z) for z in domain]
    for a, b in zip(ring, ring[1:] + ring[:1]):
        for y in bins(a, b, 1):
            rows[y].append((a, b))
            for x in bins(a, b, 0):
                grid[x, y].append((a, b))

    def inside(p):
        parity = False
        for a, b in rows[p[1] // step]:
            if (a[1] > p[1]) != (b[1] > p[1]) and (orient(a, b, p) > 0) == (
                b[1] > a[1]
            ):
                parity = not parity
        return parity

    for _, path in paths:
        if len(path) < 2:
            return False
        a = point(path[0])
        if not inside(a):
            return False
        for z in path[1:]:
            b = point(z)
            for y in bins(a, b, 1):
                for x in bins(a, b, 0):
                    for c, d in grid.get((x, y), ()):
                        if intersects(a, b, c, d):
                            return False
            a = b
    return True


def outline(rails, r, rounded):
    delta = 0.0005 * r
    right = plan.inset(plan.Rail([a for a, b in rails]), delta, 1).points
    left = plan.inset(plan.Rail([b for a, b in rails]), delta, -1).points

    def arc(a, b):
        if not rounded:
            return []
        n = 96
        z = (a + b) / 2
        scale = 1 / math.cos(math.pi / (2 * n))
        return [
            z + (a - z) * scale * plan.rot(math.pi * (i + 0.5) / n) for i in range(n)
        ]

    return (
        right
        + arc(right[-1], left[-1])
        + left[::-1]
        + arc(left[0], right[0])
        + [right[0]]
    )


def fit(domain, rails, r, width, args):
    def shrink(d):
        return [(a + plan.unit(b - a) * d, b - plan.unit(b - a) * d) for a, b in rails]

    def accepts(d):
        edge = outline(shrink(d), r, args.round)
        return contained(domain, [(0, edge)], r / 4)

    eps = 0.0005 * r
    upper = min(abs(b - a) for a, b in rails) / 2
    d = 0.0
    if not accepts(0.0):
        lo = 0.0
        d = eps
        while d < upper and not accepts(d):
            lo, d = d, 2 * d
        if d >= upper:
            raise ValueError("inscribed rails not found")
        while d - lo > eps:
            mid = (lo + d) / 2
            if accepts(mid):
                d = mid
            else:
                lo = mid
    attempts = 0
    while d < upper:
        attempts += 1
        paths = plan.plan(shrink(d), r, width, args)
        if contained(domain, paths, r / 4):
            return paths, d, attempts
        d = max(eps, 2 * d)
    raise ValueError("unresolved XY segments")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("level", type=Path)
    parser.add_argument("--round", action="store_true")
    parser.add_argument("--angle", type=float)
    parser.set_defaults(step=3, fillet=0.17, arc=1, edge=0.12)
    args = parser.parse_args()
    rails, r, width = plan.load(args.level)
    (line,) = [
        x.split() for x in args.level.read_text().splitlines() if x.startswith("D ")
    ]
    if int(line[1]) < 3 or int(line[1]) * 2 != len(line) - 2:
        raise ValueError("invalid center-domain ring")
    domain = [complex(float(x), float(y)) for x, y in zip(line[2::2], line[3::2])]
    start = time.monotonic()
    paths, fit_mm, attempts = fit(domain, rails, r, width, args)
    json.dump(
        dict(
            ms=round(1e3 * (time.monotonic() - start), 3),
            fit_mm=fit_mm,
            attempts=attempts,
            paths=[dict(t=k, p=[[z.real, z.imag] for z in pts]) for k, pts in paths],
        ),
        sys.stdout,
    )


if __name__ == "__main__":
    try:
        main()
    except (ValueError, ZeroDivisionError) as error:
        sys.exit(f"cycle unresolved: {error}")
