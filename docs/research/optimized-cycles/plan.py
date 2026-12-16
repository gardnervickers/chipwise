"""Research only. Grow planar one-sided fronts from a common entry circle."""

import argparse
import bisect
import cmath
import json
import math
from pathlib import Path
import sys
import time

from math import pi, sqrt

EPS = 1e-8


def dot(x, y):
    return (x * y.conjugate()).real


def cross(x, y):
    return (x.conjugate() * y).imag


def unit(z):
    return z / abs(z)


def rot(a):
    return cmath.rect(1, a)


class Rail:
    def __init__(self, points):
        self.points = points
        self.s = [0.0]
        self.dirs = []
        for a, b in zip(points, points[1:]):
            self.dirs.append(unit(b - a))
            self.s.append(self.s[-1] + abs(b - a))
        self.end = self.s[-1]

    def index(self, s):
        return max(0, min(len(self.dirs) - 1, bisect.bisect(self.s, s + EPS) - 1))

    def at(self, s):
        i = self.index(s)
        return self.points[i] + (s - self.s[i]) * self.dirs[i]

    def between(self, start, end):
        if start > end:
            return self.between(end, start)[::-1]
        return [
            self.at(start),
            *self.points[self.index(start) + 1 : self.index(end) + 1],
            self.at(end),
        ]

    def closest(self, p):
        best = math.inf
        for i, v in enumerate(self.dirs):
            s = min(
                self.s[i + 1], max(self.s[i], self.s[i] + dot(p - self.points[i], v))
            )
            d = abs(self.at(s) - p)
            if d < best:
                best, pos = d, s
        return best, pos


def circle(right, left, cap):
    # Largest local inscribed disk touching the three walls near the start.
    p = (right.at(0) + left.at(0)) / 2 + unit(
        right.dirs[0] + left.dirs[0]
    ) * cap.end / 2
    for _ in range(20):
        d, s = right.closest(p)
        e, t = left.closest(p)
        f, u = cap.closest(p)
        if max(abs(d - e), abs(d - f)) < EPS:
            return p, d, s, t
        n = unit(p - right.at(s))
        a, b = n - unit(p - left.at(t)), n - unit(p - cap.at(u))
        p += 1j * ((f - d) * a - (e - d) * b) / cross(a, b)
    raise ValueError("no common tangent entry circle")


def dense(points, spacing):
    out = [points[0]]
    for a, b in zip(points, points[1:]):
        n = math.ceil(abs(b - a) / spacing)
        out.extend(a + (b - a) * (i / n) for i in range(1, n + 1))
    return out


def reach(p, v, old, tip, r):
    # Project every witness disk onto the ray of the limiting rim point.
    end = 0.0
    z = p + v * tip
    for q in old:
        h = (q - z) / v
        if abs(h.imag) < r:
            end = max(end, h.real + sqrt(r * r - h.imag * h.imag))
    return end


def hit(p, v, d, rail, first, last):
    # Cross the rail from its interior side.
    for i in range(first, last + 1):
        w = rail.dirs[i]
        h = cross(w, v)
        if h <= EPS:
            continue
        q = rail.points[i] - p
        l, s = cross(w, q) / h, cross(v, q) / h
        if -EPS <= l <= d + EPS and -EPS <= s <= rail.s[i + 1] - rail.s[i] + EPS:
            return rail.s[i] + s
    return None


def advance(old, right, left, s, t, r, phi, step, edge):
    tip = r * rot(phi - pi / 2)
    old = dense(old, r * 0.04)
    s0 = s
    while s < right.end - EPS:
        i = right.index(s)
        d = reach(right.at(s), right.dirs[i], old, tip, r)
        if d < right.s[i + 1] - s - EPS:
            s += d
            break
        s = right.s[i + 1]
    if s < s0 + EPS:
        raise ValueError(f"stalled at right rail station {s:.5f}")
    front = [right.at(s)]
    cap = unit(left.points[-1] - right.points[-1])
    tang = right.dirs[right.index(s)]
    cap_angle = cmath.phase(cap / tang)
    # Avoid vanishing turn chords at nearly complete flat corners.
    if right.end - s < 0.10 * r:
        step = max(step, math.radians(15))
    headings = [a * step for a in range(1, math.ceil(pi / step) + 1)]
    if abs(right.end - s) <= 3 * r and 0 < cap_angle < pi:
        bisect.insort(headings, cap_angle)
    first, last = left.index(t - r), left.index(t + r)
    at_end = abs(right.end - s) <= 3 * r
    for angle in headings:
        p = front[-1]
        v = tang * rot(angle)
        d = reach(p, v, old, tip, r)
        if at_end and cross(cap, v) < -EPS:
            d = min(d, cross(cap, right.points[-1] - p) / cross(cap, v))
        if d <= EPS:
            continue
        # Tangent top rounding
        if edge > EPS and not at_end and angle > pi / 2:
            for i in range(first, last + 1):
                w = left.dirs[i]
                h = cross(w, v)
                if h < EPS:
                    continue
                k = (cross(w, left.points[i] - p) - edge * (1 + dot(v, w))) / h
                if 0 <= k <= d:
                    center = p + v * k + 1j * v * edge
                    end = center + 1j * w * edge
                    f = dot(end - left.points[i], w)
                    if -EPS <= f <= left.s[i + 1] - left.s[i] + EPS:
                        u = left.s[i] + f
                        if u > t:
                            m = cmath.phase(-w / v)
                            n = max(1, math.ceil(m / math.radians(18)))
                            front.extend(
                                [
                                    center - 1j * v * edge * rot(m * j / n)
                                    for j in range(n)
                                ]
                                + [end]
                            )
                            return front, s, u, right.between(s0, s)[:-1]
        u = hit(p, v, d, left, first, last)
        if u is not None:
            if u < t - EPS:
                raise ValueError("left rail regression")
            front.append(left.at(u))
            return front, s, u, right.between(s0, s)[:-1]
        front.append(p + v * d)
    raise ValueError(f"front failed to reach left rail at station {t:.5f}")


def bridge(a, b, top, bot, radius, n):
    # Connect two CCW arcs by their common outer tangent.
    ca, cb = a + 1j * radius * top, b + 1j * radius * bot
    v = unit(cb - ca)
    u, w = cmath.phase(v / top) % (2 * pi), -(cmath.phase(bot / v) % (2 * pi))
    m = max(n, math.ceil(u / math.radians(60))) if u > math.radians(115) else n
    if -w > math.radians(115):
        n = max(n, math.ceil(-w / math.radians(60)))
    return (
        [a]
        + [ca - 1j * radius * top * rot(u * i / m) for i in range(1, m + 1)]
        + [cb - 1j * radius * bot * rot(w * i / n) for i in range(n, 0, -1)]
        + [b]
    )


def round_end(old, right, left, s, t, r, phi, fillet, n):
    # Advance the remaining convex front by blending to a semicircular cap.
    # The end shoulders must be straight and parallel.
    a, b = right.points[-1], left.points[-1]
    center = (a + b) / 2
    cap = [center + (a - center) * rot(i * pi / 60) for i in range(61)]
    source = Rail(old)
    begin = [source.at(source.end * i / 60) for i in range(61)]
    cuts = []
    z = 0.0
    for j in range(128):
        witnesses = dense(old, 0.04 * r)

        def try_step(w):
            path = [p + w * (q - p) for p, q in zip(begin, cap)]
            pts = [old[0], *path]
            tip = r * rot(phi - pi / 2)
            for p, q in zip(pts, pts[1:]):
                if abs(p - q) > EPS and reach(
                    p, unit(q - p), witnesses, tip, r
                ) + EPS < abs(q - p):
                    return None
            return path

        y = 1.0
        new = try_step(y)
        if new is None:
            lo, hi = z, 1.0
            for _ in range(10):
                w = (lo + hi) / 2
                trial = try_step(w)
                if trial is not None:
                    new, lo = trial, w
                else:
                    hi = w
            if new is None:
                raise ValueError("cap advance failed")
            y = lo
        cuts.append((0, [old[0], *new, old[-1]]))
        if y == 1.0:
            return cuts
        cuts.append(
            (1, bridge(old[-1], new[0], -left.dirs[-1], right.dirs[-1], fillet, n))
        )
        old, z = new, y
    raise ValueError("cap count limit")


def stroke(
    right,
    left,
    s,
    t,
    old,
    r,
    phi,
    step,
    fillet,
    n,
    margin,
    edge,
    rear=False,
    rounded=False,
):
    out = []
    for j in range(4096):
        if rounded and min(right.end - s, left.end - t) < 1.1 * r:
            return out + round_end(old, right, left, s, t, r, phi, fillet, n)
        if (
            not rear
            and t >= left.end - margin
            and s > right.end - r
            and t < left.end - EPS
        ):
            cap = left.points[-1] - right.points[-1]
            mid = right.points[-1] + cap * 0.5
            if any(
                abs(cross(cap, a - mid)) < EPS and dot(cap, a - mid) > 0 for a in old
            ):
                left = Rail([mid + cap * 1j, mid])
                t = left.end
        prev = t
        old, s, t, bottom = advance(old, right, left, s, t, r, phi, step, edge)
        # Bound the nominal straight-wall cusp of two endpoint disks to
        # the inset distance. Sweep the whole edge during termination.
        cusp = 0.0005 * r
        gap = 2 * sqrt(cusp * (2 * r - cusp))
        rewind = prev if right.end - s < 3 * r else min(t, prev + gap)
        skim = left.between(t, rewind)
        end = max(right.end - s, left.end - t) < margin
        exit_dir = (
            unit(left.points[-1] - right.points[-1])
            if prev >= left.end - EPS
            else -left.dirs[left.index(rewind)]
        )
        out.append((0, bottom + old + (skim[1:] if t > prev + EPS else [])))
        if end:
            return out
        out.append(
            (
                1,
                bridge(
                    skim[-1], old[0], exit_dir, right.dirs[right.index(s)], fillet, n
                ),
            )
        )
    raise ValueError("front count limit")


def inset(rail, distance, sign):
    pts = []
    for i, p in enumerate(rail.points):
        a = rail.dirs[max(0, i - 1)]
        b = rail.dirs[min(i, len(rail.dirs) - 1)]
        pts.append(p + 1j * sign * distance * (a + b) / (1 + dot(a, b)))
    pts[0] += distance * rail.dirs[0] * 2
    pts[-1] -= distance * rail.dirs[-1] * 2
    return Rail(pts)


def plan(rails, r, width, args):
    if (
        not 0 < width < r
        or not 0 < args.step <= 15
        or args.arc < 1
        or args.fillet <= 0
        or args.edge < 0
    ):
        raise ValueError("invalid width, angle step or return parameters")
    if args.angle is not None and not 0 < args.angle < 90:
        raise ValueError("expected an acute contact angle")
    delta = 0.0005 * r
    right = inset(Rail([a for a, b in rails]), delta, 1)
    left = inset(Rail([b for a, b in rails]), delta, -1)
    cap = Rail([right.points[0], left.points[0]])
    if args.round:
        center, radius, s, t = (
            (cap.points[0] + cap.points[-1]) / 2,
            cap.end / 2,
            0.0,
            0.0,
        )
    else:
        center, radius, s, t = circle(right, left, cap)
    if not 0.2 * r <= radius < r:
        raise ValueError("entry orbit outside supported size")

    def half(a, b):
        angle = cmath.phase((b - center) / (a - center)) % (2 * pi)
        return (
            [a]
            + [center + (a - center) * rot(i * angle / 36) for i in range(1, 36)]
            + [b]
        )

    a, b = right.at(s), left.at(t)
    rear, front = half(b, a), half(a, b)
    paths = [(3, rear + front[1:])]
    phi = math.radians(args.angle) if args.angle else math.acos(1 - width / r)
    params = (
        r,
        phi,
        math.radians(args.step),
        args.fillet * r,
        args.arc,
        0.012 * r,
        args.edge * r,
    )
    if args.round:
        paths = [(3, front + rear[1:])]
    else:
        paths.extend(
            stroke(
                Rail(left.points[::-1]),
                Rail(right.points[::-1]),
                left.end - t,
                right.end - s,
                rear,
                *params,
                rear=True,
            )
        )
        paths.append((0, right.between(right.closest(paths[-1][1][-1])[1], s)))
    paths.extend(stroke(right, left, s, t, front, *params, rounded=args.round))
    if any(abs(x[-1] - y[0]) > 1e-6 for (_, x), (_, y) in zip(paths, paths[1:])):
        raise ValueError("discontinuous departure or return")
    return paths


def load(path):
    lines = path.read_text().splitlines()
    r, width = map(float, lines[0].split())
    domain = []
    for ln in lines[1:]:
        if ln.startswith("D "):
            nums = list(map(float, ln.split()[2:]))
            domain.append([complex(x, y) for x, y in zip(nums[::2], nums[1::2])])
    if len(domain) != 1:
        raise ValueError("one channel required")
    side = Path(str(path) + ".rails")
    if side.exists():
        rails = []
        for ln in side.read_text().splitlines():
            x, y, a, b = map(float, ln.split())
            rails.append((complex(x, y), complex(a, b)))
    else:
        ring = domain[0]
        if len(ring) % 2:
            raise ValueError("unpaired rail")
        rails = list(zip(ring[: len(ring) // 2], reversed(ring)))
    return rails, r, width


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("level", type=Path)
    parser.add_argument("--angle", type=float)
    parser.add_argument("--step", type=float, default=3)
    parser.add_argument("--fillet", type=float, default=0.17)
    parser.add_argument("--arc", type=int, default=1)
    parser.add_argument("--edge", type=float, default=0.12)
    parser.add_argument("--round", action="store_true")
    args = parser.parse_args()
    data = load(args.level)
    start = time.monotonic()
    paths = plan(*data, args)
    ms = (time.monotonic() - start) * 1e3
    json.dump(
        dict(
            ms=round(ms, 3),
            paths=[dict(t=k, p=[[z.real, z.imag] for z in pts]) for k, pts in paths],
        ),
        sys.stdout,
    )


if __name__ == "__main__":
    try:
        main()
    except (ValueError, ZeroDivisionError) as error:
        sys.exit(f"cycle unresolved: {error}")
