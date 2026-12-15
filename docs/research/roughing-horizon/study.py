"""Finite set cover over complete prismatic strokes. No planning or posting API."""

import argparse
import csv
import math
import sys
from collections import namedtuple
from functools import cache

# Profile entries are depths to the rough surface in successive 1 mm strips.
# Left side is stock-free for an open shoulder. Right side always has a wall.
CASES = {
    "slot": ("444444", False),
    "channel": ("444444444", False),
    "shelf": ("444444422", False),
    "shoulder": ("444444", True),
    "steps": ("5553322", True),
    "wide": ("5555555", True),
    "narrow": ("33344444333", False),
}
HOLDOUT = {"terrace": ("225555552", False), "stair": ("664422", True)}
RADIUS = 3
EPS = 1e-10
Stroke = namedtuple("Stroke", "x depth mask left right weights")
Edge = namedtuple("Edge", "i gain area mode")
Answer = namedtuple("Answer", "seconds plan")
REFUSED = Answer(math.inf, ())
METHODS = (
    "shallow",
    "side",
    "starter",
    "no_mixed",
    "no_deep_side",
    "rate",
    "volume",
    "deepest",
    "two",
    "free",
)
GREEDY = {"rate", "volume", "deepest", "two"}


def solve(name, profile, opened, limit=14.5, rapid=3000, length=24, nx=1, nz=1, max_strokes=0):
    """Integer heights in mm. nx and nz specify subdivisions per mm."""
    h = [d * nz for d in profile for _ in range(nx)]
    width = len(h)
    radius = RADIUS * nx
    goal = sum(1 << (z * width + x) for x, d in enumerate(h) for z in range(d))
    action = []
    reachable = 0
    # Each possible cylinder covers a fixed rectangle in section. Outside the
    # blank is air. Any intersection with a retained step disallows the action.
    for c in range(1 - radius if opened else radius, width - radius + 1):
        xx = range(max(c - radius, 0), c + radius)
        mask = left = right = 0
        weights = []
        for d in range(1, min(min(h[x] for x in xx), 8 * nz) + 1):
            for x in xx:
                bit = 1 << ((d - 1) * width + x)
                if x < c:
                    left |= bit
                else:
                    right |= bit
                arc = math.acos((x - c) / radius) - math.acos((x + 1 - c) / radius)
                weights.append((bit, arc * RADIUS / nz))
                mask |= bit
            reachable |= mask
            action.append(Stroke(c / nx, d / nz, mask, left, right, tuple(weights)))
    cell = 1 / (nx * nz)
    cross = (length + 8) * 60 / 600
    home = (len(profile) / 2, -2)
    points = [(a.x, a.depth) for a in action] + [home]
    change = [[math.dist(a, b) * 60 / rapid for b in points] for a in points]
    back = (length + 8) * 60 / rapid

    def span(bits):
        first = ((bits & -bits).bit_length() - 1) // width
        last = (bits.bit_length() - 1) // width
        return last + 1 - first

    @cache
    def options(todo, final=False):
        if options.cache_info().currsize > 60_000:
            raise RuntimeError("state budget exhausted, no result")
        choices = []
        for i, a in enumerate(action):
            gain = todo & a.mask
            if not gain or (final and gain != todo):
                continue
            area = sum(w for bit, w in a.weights if gain & bit)
            if area > limit + EPS:
                continue
            if not gain & a.left or not gain & a.right:
                mode = "side"
            elif gain.bit_count() == 2 * radius * span(gain):
                mode = "slot"
            else:
                mode = "mixed"
            choices.append(Edge(i, gain, area, mode))
        return choices

    def result(method):
        @cache
        def best(todo, last, odd, sides, remaining):
            if not todo:
                return Answer(change[last][-1] + odd * back, ())
            if best.cache_info().currsize > 400_000:
                raise RuntimeError("route budget exhausted, no result")
            # Projecting the leading arc onto X cannot increase area.
            # Include every permissible first action in the greedy comparisons.
            if remaining and todo.bit_count() * cell > remaining * limit + EPS:
                return REFUSED
            candidates = []
            for e in options(todo, remaining == 1):
                shallow = method == "shallow" or (method == "no_deep_side" and e.mode == "side")
                if shallow and span(e.gain) / nz > 1:
                    continue
                if method == "no_mixed" and e.mode == "mixed":
                    continue
                if method == "side" and e.mode != "side":
                    continue
                if method == "starter" and e.mode != "side" and (sides or e.mode != "slot"):
                    continue
                dt = change[last][e.i] + cross
                score = 0.0
                after = todo ^ e.gain
                if method in ("volume", "deepest"):
                    score = e.gain.bit_count()
                if method in ("rate", "two"):
                    score = e.gain.bit_count() / dt
                    if method == "two" and after:
                        score = max(
                            (
                                (e.gain.bit_count() + q.gain.bit_count())
                                / (dt + cross + change[e.i][q.i])
                                for q in options(after)
                            ),
                            default=0.0,
                        )
                candidates.append((score, dt, e))
            if method == "deepest" and candidates:
                # A strictly local deterministic tie-break, no suffix oracle.
                candidates = [
                    max(
                        candidates,
                        key=lambda c: (c[0], action[c[2].i].depth, -c[1], -action[c[2].i].x),
                    )
                ]
            high = max((score for score, _, _ in candidates), default=0.0)
            answer = REFUSED
            for score, dt, e in candidates:
                if score < high - EPS:
                    continue
                tail = best(
                    todo ^ e.gain,
                    e.i,
                    not odd,
                    method == "starter" and (sides or e.mode == "side"),
                    max(0, remaining - 1),
                )
                if dt + tail.seconds < answer.seconds - EPS:
                    answer = Answer(dt + tail.seconds, (e,) + tail.plan)
            return answer

        bound = 0 if method in GREEDY else max_strokes
        answer = best(reachable, -1, False, False, bound)
        states = best.cache_info().currsize
        best.cache_clear()
        return answer, states

    rows = []
    for method in METHODS:
        ans, states = result(method)
        p = ans.plan
        ok = math.isfinite(ans.seconds)
        rows.append(
            {
                "case": name,
                "profile": "".join(map(str, profile)),
                "open": int(opened),
                "length": length,
                "rapid": rapid,
                "cap_mm2": limit,
                "nx": nx,
                "nz": nz,
                "bound": max_strokes if method not in GREEDY else 0,
                "actions": len(action),
                "states": states,
                "method": method,
                "reachable_mm3": reachable.bit_count() * cell * length,
                "blocked_mm3": (goal ^ reachable).bit_count() * cell * length,
                "seconds": round(ans.seconds, 6) if ok else "",
                "strokes": len(p),
                "links_s": round(ans.seconds - cross * len(p), 6) if ok else "",
                "peak_mm2": round(max((e.area for e in p), default=0), 5),
                "plan": " ".join(f"{action[e.i].x:g}/{action[e.i].depth:g}" for e in p),
                "modes": " ".join(e.mode for e in p),
                "gain_mm2": " ".join(f"{e.gain.bit_count() * cell:g}" for e in p),
                "contact_mm2": " ".join(f"{e.area:.4f}" for e in p),
            }
        )
    options.cache_clear()
    return rows


def experiments():
    for name, (profile, opened) in {**CASES, **HOLDOUT}.items():
        yield solve(name, list(map(int, profile)), opened)
    for cap in [14.5, 16.5]:
        for nx, nz in [(1, 2), (2, 1), (2, 2)]:
            yield solve(
                f"wide-{cap}-{nx}{nz}", [5] * 7, True, limit=cap, nx=nx, nz=nz, max_strokes=4
            )
    for length, rapid in [(24, 1200), (24, 6000), (8, 3000)]:
        yield solve(f"wide-{length}-{rapid}", [5] * 7, True, length=length, rapid=rapid)
    yield solve("wide-16.5", [5] * 7, True, limit=16.5)


def matrix():
    for opened in [False, True]:
        for width in range(3, 8) if opened else range(6, 11):
            for depth in [3, 4, 5]:
                for cap in [11, 13, 14.5, 16.5]:
                    rows = solve("grid", [depth] * width, opened, limit=cap)
                    row = {"open": int(opened), "width": width, "depth": depth, "cap_mm2": cap}
                    assert all(r["reachable_mm3"] == width * depth * 24 for r in rows)
                    row.update({r["method"]: r["seconds"] for r in rows})
                    yield [row]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--profile", help="one digit per mm left to right, e.g. 444422")
    mode.add_argument("--matrix", action="store_true", help="120 rectangular comparisons")
    mode.add_argument(
        "--study", action="store_true", help="full plans including sensitivity and holdouts"
    )
    parser.add_argument("--open", action="store_true", help="left edge open")
    parser.add_argument(
        "--max-strokes", type=int, default=0, help="bound exact searches only, 0 for all"
    )
    parser.add_argument("--nx", type=int, default=1)
    parser.add_argument("--nz", type=int, default=1)
    parser.add_argument("--rapid", type=int, default=3000)
    parser.add_argument("--length", type=int, default=24)
    parser.add_argument("--limit", type=float, default=14.5)
    args = parser.parse_args()
    if args.study or args.matrix:
        if len(sys.argv) != 2:
            parser.error("overrides apply to --profile only")
        batches = matrix() if args.matrix else experiments()
    else:
        if not (
            args.max_strokes >= 0
            and args.nx in (1, 2)
            and args.nz in (1, 2)
            and args.rapid > 0
            and 1 <= args.length <= 100
            and 0 < args.limit < 6 * math.pi
        ):
            parser.error("use nx,nz in {1,2}, rapid >0, length 1..100, 0 < limit < 6π")
        if (
            not args.profile
            or len(args.profile) > 14
            or any(ch not in "012345678" for ch in args.profile)
        ):
            parser.error("use 1..14 depths in whole mm from 0 to 8")
        batches = [
            solve(
                "custom",
                list(map(int, args.profile)),
                args.open,
                args.limit,
                args.rapid,
                args.length,
                args.nx,
                args.nz,
                args.max_strokes,
            )
        ]
    writer = None
    for rows in batches:
        if not writer:
            writer = csv.DictWriter(sys.stdout, rows[0], lineterminator="\n")
            writer.writeheader()
        writer.writerows(rows)
        sys.stdout.flush()


if __name__ == "__main__":
    main()
