"""Planar, single component experiment. Verify every candidate by ordered replay."""

import argparse
import itertools
import json
import math
import time
from cmath import phase, rect
from math import acos, pi, tau


def dot(a, b):
    return a.real * b.real + a.imag * b.imag


def ring(path):
    with open(path) as source:
        rows = [ln.split() for ln in source if ln.strip()]
    r, w = map(float, rows[0])

    def parse(row):
        pts = list(map(float, row[2:]))
        if len(pts) != 2 * int(row[1]) or not all(map(math.isfinite, pts)):
            raise ValueError("Bad ring")
        return [complex(x, y) for x, y in zip(pts[::2], pts[1::2])]

    if not (r > 0 and math.isfinite(r) and 0.1 * r <= w <= 0.6 * r):
        raise ValueError("Expected width between 0.1R and 0.6R")
    domains = [parse(row) for row in rows[1:] if row[0] == "D"]
    if len(domains) != 1 or not any(row[0] == "M" for row in rows[1:]):
        raise ValueError("Expected one simply connected D and incoming M")
    poly = domains[0]
    return r, w, poly


def planes(poly):
    lines = []
    for a, b in zip(poly[-1:] + poly[:-1], poly):
        n = (b - a) / abs(b - a) * (-1j)
        lines.append((n, dot(a, n)))
    return lines


def inside(poly, p):
    hit = False
    for a, b in zip(poly[-1:] + poly[:-1], poly):
        if ((a.imag > p.imag) != (b.imag > p.imag)) and p.real < a.real + (
            b.real - a.real
        ) * ((p.imag - a.imag) / (b.imag - a.imag)):
            hit = not hit
    return hit


def side(a, b):
    return a.real * b.imag - a.imag * b.real


def inset(poly):
    norms = [n for n, h in planes(poly)]
    return [
        x - 0.001 * (n + m) / (1 + dot(n, m))
        for x, n, m in zip(poly, norms, norms[1:] + norms[:1])
    ]


def clearance(poly, p, closed=True):
    return min(
        abs(a + (b - a) * min(1, max(0, dot(p - a, b - a) / abs(b - a) ** 2)) - p)
        for a, b in (
            zip(poly[-1:] + poly[:-1], poly) if closed else itertools.pairwise(poly)
        )
    )


def entry(poly, r):
    mid = sum(poly) / len(poly)
    support = [(mid, 0)]
    if inside(poly, mid):
        support = [(mid, clearance(poly, mid))]
    # Prefer a wide pilot. When space is scarce, favor tightly wrapped
    # ends so the advancing field has fewer independent arms.
    if support[0][1] < 0.9 * r + 0.3625:
        for a, b in zip(poly[-1:] + poly[:-1], poly):
            m = (a + b) / 2
            up = (b - a) * 1j / abs(b - a)
            depth = []
            for c, d in zip(poly[-1:] + poly[:-1], poly):
                den = side(up, d - c)
                if abs(den) < 1e-9:
                    continue
                t = side(c - m, d - c) / den
                s = side(c - m, up) / den
                if t > 1e-8 and -0.00001 <= s <= 1.00001:
                    depth.append(t)
            if depth:
                p = m + up * (min(depth) / 2)
                support.append((p, clearance(poly, p)))
    room = min(max(d for x, d in support), 0.9 * r + 0.3625)
    if len(support) > 1:
        for a, b in zip(poly[-1:] + poly[:-1], poly):
            p = (a + b) / 2 + 1j * (b - a) / abs(b - a) * room
            if inside(poly, p):
                support.append((p, clearance(poly, p)))
    return max(
        (q for q in support if q[1] > room - 0.001 * r),
        key=lambda q: sum(abs(v - q[0]) < 1.1 * room for v in poly),
    )


def normalize(poly):
    # Consecutive coincident vertices and redundant collinear samples do
    # not describe new walls. Keep clockwise and CCW presentations equivalent.
    pts = []
    for x in poly:
        if not pts or abs(pts[-1] - x) > 1e-9:
            pts.append(x)
    if len(pts) > 1 and abs(pts[-1] - pts[0]) < 1e-9:
        pts.pop()
    poly = [
        x
        for a, x, b in zip(pts[-1:] + pts[:-1], pts, pts[1:] + pts[:1])
        if abs(side(x - a, b - x)) > 1e-10 * abs(b - a)
    ]
    if len(poly) < 3:
        raise ValueError("Degenerate domain")
    if sum(side(a, b) for a, b in zip(poly[-1:] + poly[:-1], poly)) < 0:
        poly.reverse()
    return poly


def generate(r, w, poly, step=0.05):
    poly = inset(poly)
    A = planes(poly)
    mid, room = entry(poly, r)
    cells = {}
    pitch = r / 3

    def key(x):
        return math.floor(x.real / pitch), math.floor(x.imag / pitch)

    for k, (a, b) in enumerate(zip(poly[-1:] + poly[:-1], poly)):
        for j in range(int(2 * abs(b - a) / pitch) + 1):
            t = key(a + (b - a) * (j / (int(2 * abs(b - a) / pitch) + 1)))
            for col in range(t[0] - 1, t[0] + 2):
                for m in range(t[1] - 1, t[1] + 2):
                    cells.setdefault((col, m), set()).add(k)
    orbit = min(0.9 * r, room - 0.3625)
    if orbit < 0.25 * r:
        raise ValueError("No sampled round entry with required room")
    direction = (poly[1] - poly[0]) / abs(poly[1] - poly[0])
    H = [mid + direction * rect(orbit, i * tau / 72) for i in range(72)]
    H.append(H[0])
    P = H[:]
    # Relative to the right normal, z reaches the target contact angle
    # on the *end* disk of one nominal step. See README for the equations.
    da = acos(1 - w / r)
    z = r * rect(1, da) + 1j * step * r
    tilt = phase(z)
    gain = abs(z) ** 2 - r * r
    i = 0

    spans = [[] for _ in A]
    actions = []
    running = 0
    pinned = 0
    perimeter = sum(abs(a - b) for a, b in zip(poly[-1:] + poly[:-1], poly))
    for _ in range(800000):
        x = P[-1]
        base = (x - P[-2]) / abs(x - P[-2]) * (-1j)
        best = pi
        m = i
        # Continue on the same sheet of the previous front. This limited
        # search assumes nearby points map to nearby contact stations.
        for j in range(max(0, i - 2), min(len(P) - 1, i + 40)):
            q = P[j] - x
            v = P[j + 1] - P[j]
            # A compressed wall can have no useful witness vertex. Include
            # tangency to its translated segment as well as the disk roots.
            if abs(v) > 1.001 * step * r:
                norm = -1j * v / abs(v)
                c = (r + dot(q, norm)) / abs(z)
                if -1 <= c <= 1:
                    f = phase(norm / base)
                    phi = f + acos(c) - tilt
                    tang = rect(1, phi) * base * z - q
                    if (
                        phi < best
                        and phi > -pi / 2
                        and 0 <= dot(tang, v) <= abs(v) ** 2
                    ):
                        m, best = j, phi
            d = abs(q)
            if d == 0:
                continue
            arg = (d * d + gain) / (2 * abs(z) * d)
            if arg > 1:
                continue
            f = phase(q / base)
            if f < 0:
                f += tau
            phi = f - acos(arg) - tilt
            if phi < best and phi > -pi / 2:
                m, best = j, phi
            elif j > m + 3 and best < pi:
                break
        constrained = -1
        # A reflex vertex can rotate the preceding normal backwards
        # by over 90 degrees. Check the restricted tangent directly.
        if best == pi:
            for k in cells.get(key(x), ()):
                n, h = A[k]
                if (
                    abs(h - dot(x, n)) < 1e-8
                    and dot(x - poly[k - 1], 1j * n) >= -1e-8
                    and dot(x - poly[k], 1j * n) < -1e-8
                    and clearance(
                        P[max(0, i - 2) : min(len(P) - 1, i + 5)], x + n * z, False
                    )
                    <= r
                ):
                    best = phase(n / base)
                    constrained = k
                    break
        if best == pi:
            raise ValueError(("lost", i, len(P), P[i], x))
        i = m
        u = 1j * rect(1, best) * base
        wall = constrained
        nearby = cells.get(key(x), ())
        for k in nearby:
            n, h = A[k]
            if (
                abs(h - dot(x, n)) < 1e-8
                and dot(u, n) > 1e-9
                and (
                    -1e-8 <= dot(x - poly[k - 1], 1j * n)
                    and dot(x - poly[k], 1j * n) < -1e-8
                )
            ):
                u = n * 1j
                wall = k
        length = step * r
        if wall >= 0:
            length = min(length, dot(poly[wall] - x, u))
        for k in nearby:
            n, h = A[k]
            if dot(u, n) > 1e-9:
                hit = (h - dot(x, n)) / dot(u, n)
                if hit > 1e-9 and hit < length:
                    end = x + u * hit
                    if (
                        dot(end - poly[k - 1], 1j * n) >= -1e-9
                        and dot(end - poly[k], 1j * n) <= 1e-9
                    ):
                        length = hit
        if length <= 1e-10:
            raise ValueError(("stuck", x, wall, base, u, best))
        # Carry the reference index at the end of each pinned interval.
        # Revisiting that wall takes one jump on long straight sections.
        if wall != -1:
            lo = dot(x, u)
            for a, b, k in spans[wall]:
                if a - 1e-7 <= lo < b - 2 * step * r:
                    length = b - lo
                    i = k
                    break
            hi = lo + length
            overlap = any(lo >= a - 1e-7 and hi <= b + 1e-7 for a, b, k in spans[wall])
            rest = []
            idx = len(P)
            for a, b, k in spans[wall]:
                if b < lo - 1e-7 or a > hi + 1e-7:
                    rest.append((a, b, k))
                else:
                    lo = min(a, lo)
                    if b > hi + 1e-7:
                        hi, idx = b, k
            spans[wall] = rest + [(lo, hi, idx)]
            running = 0
        else:
            overlap = False
            running += length
        P.append(x + length * u)
        actions.append(overlap)
        pinned += length
        # Convergence heuristic for asymptotic corner approaches.
        # It is not a bound on remaining stock.
        if running > r * 0.155:
            pinned = 0
        if pinned >= perimeter:
            break
    else:
        raise ValueError(("no convergence", P[-1]))
    out = [(3, H)]
    for a, b, repeated in zip(P[len(H) - 1 :], P[len(H) :], actions):
        if out[-1][0] != int(repeated):
            out.append((int(repeated), [a]))
        pts = out[-1][1]
        if repeated and len(pts) > 1:
            pts.pop()
        pts.append(b)
    if out[-1][0] == 1:
        out.pop()
    cuts = [ps for t, ps in out if t == 0]
    return H, cuts


def schedule(cuts, r, serial=False):
    # Commutativity of disjoint sweeps only. Connecting chords are separately
    # screened for domain crossings and tested against stock in replay.
    bounds = [
        (
            min(p.real for p in ps),
            max(p.real for p in ps),
            min(p.imag for p in ps),
            max(p.imag for p in ps),
        )
        for ps in cuts
    ]
    pred = []
    for i, (a, b, c, d) in enumerate(bounds):
        pred.append(
            {
                j
                for j, (e, f, g, h) in enumerate(bounds[:i])
                if max(a - f, e - b) <= 2 * r + 0.0002
                and max(c - h, g - d) <= 2 * r + 0.0002
            }
        )
    successors = [[] for _ in cuts]
    for i, prereqs in enumerate(pred):
        for j in prereqs:
            successors[j].append(i)
    ready = {i for i, p in enumerate(pred) if not p}
    order = []
    while ready:
        if not order or serial:
            i = min(ready)
        else:
            x = order[-1][1][-1]
            i = min(ready, key=lambda j: (abs(x - cuts[j][0]), j))
            order.append((1, [x, cuts[i][0]]))
        if serial and order:
            order.append((1, [order[-1][1][-1], cuts[i][0]]))
        order.append((0, cuts[i]))
        ready.remove(i)
        for j in successors[i]:
            pred[j].remove(i)
            if not pred[j]:
                ready.add(j)
    return order


def crosses(poly, p, q):
    for a, b in zip(poly[-1:] + poly[:-1], poly):
        den = side(q - p, b - a)
        if abs(den) > 1e-12:
            t = side(a - p, b - a) / den
            u = side(a - p, q - p) / den
            if 0 <= t <= 1 and -1e-10 <= u <= 1 + 1e-10:
                return True
    return False


def route(poly, paths):
    padded = inset(poly)
    portals = {
        p
        for a, p, b in zip(padded[-1:] + padded[:-1], padded, padded[1:] + padded[:1])
        if side(p - a, b - p) < 0
    }

    def key(p):
        return round(p.real, 7), round(p.imag, 7)

    if not portals:
        return paths
    keys = {key(p): p for p in portals}
    visited = set()
    out = []
    for k, ps in paths:
        if k == 0:
            for x in ps:
                if key(x) in keys:
                    visited.add(keys[key(x)])
        if k == 1 and crosses(poly, *ps):
            x, y = ps
            # Dijkstra over visible, previously visited reflex vertices.
            # Visibility alone does not certify stock clearance.
            queue = {x: (0, [x])}
            todo = visited | {y}
            while queue:
                at = min(queue, key=lambda x: queue[x][0])
                d, path = queue.pop(at)
                if at == y:
                    ps = path
                    break
                todo.discard(at)
                for v in todo:
                    if v in queue and queue[v][0] <= d + abs(v - at):
                        continue
                    if not crosses(poly, at, v):
                        queue[v] = (d + abs(v - at), path + [v])
            else:
                raise ValueError(
                    "No in-domain return through previously visited reflex vertices"
                )
        out.append((k, ps))
    return out


def solve(r, w, poly, serial=False):
    poly = normalize(poly)
    H, cuts = generate(r, w, poly)
    paths = [(3, H)] + schedule(cuts, r, serial)
    return route(poly, paths)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("level")
    parser.add_argument(
        "--serial", action="store_true", help="keep front extraction order"
    )
    args = parser.parse_args()
    try:
        r, w, poly = ring(args.level)
        t = time.perf_counter()
        paths = solve(r, w, poly, args.serial)
    except (ValueError, ArithmeticError) as error:
        parser.error(str(error))
    ms = (time.perf_counter() - t) * 1e3
    print(
        json.dumps(
            {
                "ms": ms,
                "paths": [
                    {"t": t, "p": [[round(p.real, 4), round(p.imag, 4)] for p in ps]}
                    for t, ps in paths
                ],
            }
        )
    )


if __name__ == "__main__":
    main()
