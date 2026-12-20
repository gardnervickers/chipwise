"""Offline return-distance bounds for single-tool XYZ readback.

Keep the first and last feed runs, depth, direction, and internal links.
Only permute whole intervening linear chains between identical-height lifts.
Curves end a group. This measures XY opportunity. It never issues, or
certifies, a new approach.
"""

import json
import sys
from functools import cache
from itertools import groupby
from math import dist, isfinite
from pathlib import Path

import numpy as np
from order import predecessors
from scipy.optimize import linear_sum_assignment
from scipy.spatial.distance import cdist


def level(m):
    a, b = m["start_work"], m["end_work"]
    if m["kind"] == "feed" and a[2] == b[2]:
        return a[2]


def flight(moves):
    """Recognize a vertical lift, one horizontal rapid and a vertical descent."""
    height = None
    for i, m in enumerate(moves):
        # Even a full helical turn can have identical XY endpoints.
        if m["kind"] not in ("rapid", "feed"):
            return None
        a, b = m["start_work"], m["end_work"]
        if a[:2] == b[:2]:
            dz = b[2] - a[2]
            if dz == 0 or (dz > 0) != (height is None):
                return None
        elif (
            0 < i < len(moves) - 1
            and height is None
            and m["kind"] == "rapid"
            and a[2] == b[2]
        ):
            height = a[2]
        else:
            return None
    return height


def blocks(moves):
    """A ramp, curve, changed depth or changed clearance ends the current block."""
    if not moves:
        return
    first = moves[0]
    last = first["start_work"]
    unsupported = {"spline", "compensation", "tool_axis", "interpolation"}
    fixed = ("tool", "work_offset", "tool_length_offset")
    for m in moves:
        if (
            m["kind"] not in ("rapid", "feed", "arc_cw", "arc_ccw")
            or (m["kind"] in ("arc_cw", "arc_ccw")) != ("arc" in m)
            or not unsupported.isdisjoint(m)
            or any(k.endswith(("_a", "_bc")) for k in m)
            or m["start_work"] != last
            or any(m[k] != first[k] for k in fixed)
        ):
            raise ValueError("expected continuous single-tool XYZ motion in one frame")
        last = m["end_work"]
    runs = [(z, list(group)) for z, group in groupby(moves, key=level)]
    height = None
    chains = []
    for i in range(1, len(runs) - 1):
        z, prev = runs[i - 1]
        middle, transfer = runs[i]
        next_z, following = runs[i + 1]
        if middle is not None:
            continue
        h = flight(transfer) if z is not None and z == next_z else None
        if h != height:
            if chains:
                yield entry, chains[:-1], chains[-1][0]
                chains = []
            height = h
        if h is not None:
            if not chains:
                entry = prev[-1]["end_work"][:2]
            chains.append(
                [following[0]["start_work"][:2]] + [m["end_work"][:2] for m in following]
            )
    if chains:
        yield entry, chains[:-1], chains[-1][0]


def prices(entry, cuts, exit_point, radius):
    """Original, precedence-constrained optimum and unconstrained lower bound."""
    n = len(cuts)
    pred = predecessors(cuts, radius)
    # Node n supplies the fixed entry row and the fixed exit column.
    cost = cdist([p[-1] for p in cuts] + [entry], [p[0] for p in cuts] + [exit_point])
    np.fill_diagonal(cost, np.inf)
    # Add from exit to entry in the same order as the recursion.
    original = sum(cost[i - 1, i] for i in reversed(range(n + 1)))
    relaxed = cost[linear_sum_assignment(cost)].sum()

    @cache
    def visit(left, last):
        if visit.cache_info().misses > 250_000:
            raise ValueError("state budget exceeded before proving an optimum")
        if not left:
            return cost[last, n]
        return min(
            cost[last, i] + visit(left ^ (1 << i), i)
            for i in range(n)
            if left >> i & 1 and not pred[i] & left
        )

    best = visit((1 << n) - 1, n)
    visit.cache_clear()
    return float(original), float(best), float(relaxed)


def analyze(moves, diameter):
    if not isfinite(diameter) or diameter <= 0:
        raise ValueError("expected a positive diameter in mm")
    results = [
        (len(cuts), *prices(start, cuts, end, diameter / 2))
        for start, cuts, end in blocks(moves)
        if cuts
    ]
    return {
        "horizontal_rapid_mm": sum(
            dist(m["start_work"], m["end_work"])
            for m in moves
            if m["kind"] == "rapid" and m["start_work"][2] == m["end_work"][2]
        ),
        "blocks": len(results),
        "chains": sum(n for n, *_ in results),
        "in_blocks_mm": sum(d for _, d, _, _ in results),
        "saving_mm": sum(d - best for _, d, best, _ in results),
        "optimistic_saving_mm": sum(d - bound for _, d, _, bound in results),
    }


if __name__ == "__main__":
    report = json.loads(Path(sys.argv[1]).read_text())
    print(json.dumps(analyze(report["program"]["segments"], float(sys.argv[2])), indent=2))
