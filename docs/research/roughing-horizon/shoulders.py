"""Exact stroke counts for one-way cuts through open, monotone steps.

All coordinates are integral multiples of a common input unit (e.g. µm).
An endpoint is the fresh material's inward edge and positive depth.
This is a geometric research model. See shoulders.md for the hypotheses.
"""

from functools import cache
from itertools import product


def ceil_div(a, b):
    return (a + b - 1) // b


def two_shelves(wide, narrow, shallow, deep, width, axial):
    """Construct a minimum-count cover. The iterator yields (edge, depth)."""
    if not (0 < narrow <= wide and 0 < shallow <= deep and min(width, axial) > 0):
        raise ValueError("Expected positive depths and widths and nested shelves")

    def tile(x, y, right, floor):
        # Leave any shorter interval at entry. Cleared material is to
        # the left and above. Finish each strip before advancing in X.
        for q in reversed(range(right, x, -width)):
            for d in reversed(range(floor, y, -axial)):
                yield q, d

    columns = ceil_div(narrow, width)
    if columns + ceil_div(wide - narrow, width) == ceil_div(wide, width):
        yield from tile(0, 0, narrow, deep)
        yield from tile(narrow, 0, wide, shallow)
    else:
        # Splitting at the shelf height can round the depth twice. Confine
        # this loss to a single strip, even when both splits misalign.
        first = (columns - 1) * width
        yield from tile(0, 0, first, deep)
        yield from tile(first, 0, wide, shallow)
        yield from tile(first, shallow, narrow, deep)


def corner_count(corners, width, axial, budget=100_000):
    """Exact bounded search on any finite open staircase. Returns count and work."""
    if not corners or min(width, axial) <= 0 or any(min(c) <= 0 for c in corners):
        raise ValueError("Positive nonempty target and limits required")

    def covered(front, x, z):
        return x <= 0 or z <= 0 or any(u >= x and v >= z for u, v in front)

    def maximal(points):
        # Keep only the outer corners of the union of prefix rectangles.
        kept = []
        for p in sorted(points, reverse=True):
            if not kept or p[1] > kept[-1][1]:
                kept.append(p)
        return tuple(kept)

    goal = maximal(corners)

    def axis(limits, step, capacity):
        # Stop at a previously seen coordinate. Its entire descending
        # sequence is already present. Bound memory before building the grid.
        values = set()
        for limit in limits:
            for value in range(limit, 0, -step):
                if value in values:
                    break
                if len(values) >= capacity:
                    raise RuntimeError("Candidate grid too large")
                values.add(value)
        return values

    xs = axis((u for u, _ in goal), width, budget)
    zs = axis((v for _, v in goal), axial, budget // len(xs))
    points = [(x, z) for x, z in product(xs, zs) if covered(goal, x, z)]
    visited = 0

    @cache
    def best(state):
        nonlocal visited
        visited += 1
        if visited > budget:
            raise RuntimeError("Incomplete search")
        if state == goal:
            return 0
        choices = maximal(
            (x, z)
            for x, z in points
            if not covered(state, x, z)
            and covered(state, x - width, z)
            and covered(state, x, z - axial)
        )
        return 1 + min(best(maximal((*state, p))) for p in choices)

    try:
        return best(()), len(points), visited
    finally:
        best.cache_clear()


def reference(depth_widths, width, axial):
    """Independent small integer lattice. No endpoint or dominance pruning.

    Each depth slice stores its cleared width. The local comparator takes
    greatest immediate volume, then deepest tip and then furthest edge.
    """
    goal = tuple(depth_widths)

    def options(s):
        for j, edge in enumerate(s):
            for q in range(edge + 1, min(goal[j], edge + width) + 1):
                new = tuple(max(x, q) if i <= j else x for i, x in enumerate(s))
                changes = [i for i, (x, y) in enumerate(zip(s, new)) if x < y]
                if len(changes) <= axial:
                    yield sum(new) - sum(s), j + 1, q, new

    @cache
    def optimum(s):
        return 0 if s == goal else 1 + min(optimum(o[-1]) for o in options(s))

    state = (0,) * len(goal)
    try:
        count = optimum(state)
        states = optimum.cache_info().currsize
    finally:
        optimum.cache_clear()
    greedy = 0
    while state != goal:
        state = max(options(state))[-1]
        greedy += 1
    return count, greedy, states


def screen():
    """A 0.6 mm by 1 mm grid with limits of 1.2 mm radial and 3 mm axial."""
    for wide in range(3, 8):
        for narrow in range(1, wide + 1):
            for deep in range(2, 7):
                depths = [deep] if wide == narrow else range(max(1, deep - 4), min(5, deep))
                for shallow in depths:
                    goal = (wide,) * shallow + (narrow,) * (deep - shallow)
                    count, greedy, states = reference(goal, 2, 3)
                    proposal = tuple(two_shelves(wide, narrow, shallow, deep, 2, 3))
                    small, points, visited = corner_count([(wide, shallow), (narrow, deep)], 2, 3)
                    if len(proposal) != count or count != small:
                        raise AssertionError((goal, count, proposal, small))
                    yield (wide, narrow, shallow, deep, count, greedy, states, points, visited)


if __name__ == "__main__":
    import csv
    import sys

    out = csv.writer(sys.stdout, lineterminator="\n")
    out.writerow("wide narrow shallow deep optimum volume_first full_states points corner_states".split())
    out.writerows(screen())
