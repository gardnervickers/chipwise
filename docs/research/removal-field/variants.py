"""Development-only controls, distinct from the frozen field.py command."""

import itertools
import math
from cmath import phase, rect
from math import ceil, log, tau

import field


def margin(poly, paths, offset=0.01):
    """Dogleg inside walls on nominally coincident returns before rounding."""
    walls = [
        (a, b, 1j * (b - a) / abs(b - a)) for a, b in zip(poly[-1:] + poly[:-1], poly)
    ]
    result = []
    for k, ps in paths:
        if k != 1:
            result.append((k, ps))
            continue
        routed = ps[:1]
        for p, q in itertools.pairwise(ps):
            for a, b, n in walls:
                if (
                    abs(field.dot(p - a, n) - 0.001) < 1e-7
                    and abs(field.dot(q - a, n) - 0.001) < 1e-7
                ):
                    if abs(q - p) > 0.01:
                        f = min(0.5, 0.4 / abs(q - p))
                        routed.append(p + (q - p) * f + offset * n)
                        if f < 0.5:
                            routed.append(q + (p - q) * f + offset * n)
                    break
            routed.append(q)
        result.append((k, routed))
    return result


def rounded(paths):
    return {
        "paths": [
            {"t": k, "p": [[round(z.real, 4), round(z.imag, 4)] for z in ps]}
            for k, ps in paths
        ]
    }


def polar(r, w, poly, seed, heading, parallel, transverse, compensate):
    """Extract the globally specified arrival field on rays before any replay."""
    boundary = field.inset(poly)
    orbit = 0.9 * r
    if field.clearance(boundary, seed) < orbit + 0.3625 or not field.inside(
        boundary, seed
    ):
        raise ValueError("Requires full-size pilot")
    helix = [seed + heading * rect(orbit, i * tau / 72) for i in range(72)]
    helix.append(helix[0])
    norm = field.planes(boundary)
    outer = max(abs(p - seed) for p in boundary)
    count = ceil(tau * outer / (r * 0.085))
    angles = {tau * k / count for k in range(count)}
    angles.update(phase((p - seed) / heading) % tau for p in boundary)
    rays = []
    for a in sorted(angles):
        if rays and a / tau - rays[-1][0] < 1e-7:
            continue
        u = heading * rect(1, a)
        limit = min(
            (d - field.dot(n, seed)) / field.dot(n, u)
            for n, d in norm
            if field.dot(n, u) > 0
        )
        scale = w * (parallel * math.cos(a) ** 2 + transverse * math.sin(a) ** 2)
        wall = (limit - orbit + compensate * r * log(limit / orbit)) / scale
        rays.append((a / tau, u, limit, scale, wall))
    # k-th level of rising angular phase. Keep the first traversal along
    # an obstacle and cut the path only across repeated wall segments.
    strips = [[helix[-1]]]
    previous_repeated = False
    for k in range(ceil(max(a[-1] for a in rays)) + 2):
        for f, u, limit, scale, wall in rays:
            age = k + f
            repeated = age - 1 >= wall
            if age >= wall:
                length = limit
            else:
                length = orbit + scale * age
                for _ in range(5):
                    length -= (
                        length
                        - orbit
                        + compensate * r * log(length / orbit)
                        - scale * age
                    ) / (1 + compensate * r / length)
            p = seed + length * u
            if previous_repeated and repeated:
                if len(strips[-1]) > 1:
                    strips.append([p])
                else:
                    strips[-1] = [p]
            elif abs(p - strips[-1][-1]) > 1e-7:
                strips[-1].append(p)
            previous_repeated = repeated
    strips = [ps for ps in strips if len(ps) > 1]
    return [(3, helix)] + field.schedule(strips, r)


def main():
    import json
    from argparse import ArgumentParser

    p = ArgumentParser(description=__doc__)
    p.add_argument("level")
    p.add_argument("--polar", nargs=3, metavar=("X", "Y", "LOG"), type=float)
    p.add_argument("--full-precision", action="store_true")
    p.add_argument("--margin", action="store_true")
    args = p.parse_args()
    r, w, domain = field.ring(args.level)
    poly = field.normalize(domain)
    if args.polar:
        if any(
            field.side(x - a, b - x) < -1e-8
            for a, x, b in zip(poly[-1:] + poly[:-1], poly, poly[1:] + poly[:1])
        ):
            p.error("Polar experiment requires a convex domain")
        paths = polar(r, w, poly, sum(poly) / len(poly), 1, *args.polar)
    else:
        paths = field.solve(r, w, poly)
    if args.margin:
        paths = margin(poly, paths)
    if args.full_precision:
        output = {
            "paths": [{"t": k, "p": [[z.real, z.imag] for z in ps]} for k, ps in paths]
        }
    else:
        output = rounded(paths)
    print(json.dumps(output))


if __name__ == "__main__":
    main()
