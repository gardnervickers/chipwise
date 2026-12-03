#!/usr/bin/env python3
"""Measure disconnected bridge reach on the Manifold L5 section dump."""

import argparse
import json
import math
from collections import Counter, deque
from pathlib import Path


def segments(rings):
    for ring in rings:
        for a, b in zip(ring, ring[1:] + ring[:1]):
            if a != b:
                yield a, b


def nearest(p, a, b):
    delta = (b[0] - a[0], b[1] - a[1])
    sq = delta[0] ** 2 + delta[1] ** 2
    t = sum((p[i] - a[i]) * delta[i] for i in range(2)) / sq
    t = min(1.0, max(0.0, t))
    return tuple(a[i] + t * delta[i] for i in range(2))


def facing_tips(first, second, side):
    """Separated polygons attain their minimum at a vertex/segment pair."""
    def candidates(vertices, edges, reverse):
        for point in vertices:
            if not side(point):
                continue
            for a, b in edges:
                other = nearest(point, a, b)
                pair = (other, tuple(point)) if reverse else (tuple(point), other)
                yield math.dist(*pair), pair

    left = candidates(first, [(a, b) for a, b in segments([second]) if side(a) and side(b)], False)
    right = candidates(second, [(a, b) for a, b in segments([first]) if side(a) and side(b)], True)
    return min(min(left), min(right))


class Grid:
    """Start at the replay cell centres and use its sampled-disc residue rule."""

    def __init__(self, stock, radius):
        self.pitch = radius / 64.0
        self.low = tuple(min(p[i] for ring in stock for p in ring) - 2 * radius for i in (0, 1))
        self.size = tuple(
            math.ceil((max(p[i] for ring in stock for p in ring) - self.low[i] + 2 * radius) / self.pitch)
            for i in (0, 1))
        self.y = [self.centre(1, row) for row in range(self.size[1])]

    def centre(self, axis, index):
        return self.low[axis] + (index + 0.5) * self.pitch

    def bounds(self, axis, low, high, inclusive):
        cap = self.size[axis]
        lo = (low - self.low[axis]) / self.pitch - 0.5
        hi = (high - self.low[axis]) / self.pitch - 0.5
        start = math.ceil(lo)
        end = math.floor(hi) + 1 if inclusive else math.ceil(hi)
        return max(0, min(cap, start)), max(0, min(cap, end))

    def mask(self, lo, hi, inclusive=True):
        left, right = self.bounds(0, lo, hi, inclusive)
        return ((1 << max(0, right - left)) - 1) << left

    def fill(self, rings):
        rows = [0] * len(self.y)
        edges = list(segments(rings))
        for row, y in enumerate(self.y):
            events = sorted(
                (a[0] + (y - a[1]) / (b[1] - a[1]) * (b[0] - a[0]), 1 if b[1] > a[1] else -1)
                for a, b in edges if (a[1] > y) != (b[1] > y))
            winding = 0
            for (left, sign), (right, _) in zip(events, events[1:]):
                winding += sign
                if winding != 0:
                    rows[row] |= self.mask(left, right, False)
        return rows

    def capsules(self, edges, radius, rows):
        for a, b in edges:
            dx, dy = b[0] - a[0], b[1] - a[1]
            norm_y = radius * dx / math.hypot(dx, dy) * math.copysign(1, dy)
            start, end = self.bounds(1, min(a[1], b[1]) - radius, max(a[1], b[1]) + radius, True)
            for row in range(start, end):
                y = self.y[row] - a[1]
                if abs(dy) > math.ulp(1.0):
                    u = min(1.0, max(0.0, (y - norm_y) / dy))
                    v = min(1.0, max(0.0, (y + norm_y) / dy))
                    lo = dx * u - math.sqrt(max(0.0, radius**2 - (y - dy * u)**2))
                    hi = dx * v + math.sqrt(max(0.0, radius**2 - (y - dy * v)**2))
                else:
                    half = math.sqrt(max(0.0, radius**2 - y**2))
                    lo, hi = min(0.0, dx) - half, max(0.0, dx) + half
                rows[row] |= self.mask(a[0] + lo, a[0] + hi)

    def dilate(self, rings, radius):
        rows = self.fill(rings)
        self.capsules(segments(rings), radius, rows)
        return rows

    def disc_rows(self, p, radius, row_start=0, row_end=None):
        start, end = self.bounds(1, p[1] - radius, p[1] + radius, True)
        start = max(start, row_start)
        end = min(end, row_end) if row_end is not None else end
        for row in range(start, end):
            half = math.sqrt(max(0.0, radius**2 - (self.y[row] - p[1])**2))
            yield row, self.mask(p[0] - half, p[0] + half)

    def stamp_path(self, depth, radius, path, initial, baseline=False, row_start=0, row_end=None):
        rows = initial.copy()
        attribution = Counter()
        eligible = {"Cut", "WallContour", "Ramp", "Plunge"}
        if baseline:
            eligible.add("Lead")
        for index, (a, b) in enumerate(zip(path, path[1:]), 1):
            if b["kind"] not in eligible:
                continue
            limit = depth + 1e-3
            za, zb = a["z_chart_depth"], b["z_chart_depth"]
            if za > limit and zb > limit:
                continue
            start, end = 0.0, 1.0
            if max(za, zb) > limit:
                cross = (limit - za) / (zb - za)
                if za > limit:
                    start = cross
                else:
                    end = cross
            dx, dy = b["x"] - a["x"], b["y"] - a["y"]
            length = math.hypot(dx, dy) * (end - start)
            if math.hypot(math.hypot(dx, dy), zb - za) <= 1e-10:
                continue
            if length > 1e-10 and b["kind"] != "Plunge":
                count = math.ceil(length / self.pitch)
                parameters = (start + (end - start) * (i / count) for i in range(count + 1))
            else:
                parameters = (end,)
            for t in parameters:
                p = (a["x"] + dx * t, a["y"] + dy * t)
                for row, mask in self.disc_rows(p, radius, row_start, row_end):
                    removed = rows[row] & mask
                    if removed:
                        rows[row] ^= removed
                        attribution[index] += removed.bit_count()
        return rows, attribution

    def connected_patch(self, rows, point):
        col0, row0 = (round((coord - low) / self.pitch - 0.5) for coord, low in zip(point, self.low))
        if not rows[row0] & (1 << col0):
            # The preceding planner reports a centroid on a coarser raster.
            offsets = sorted((dx * dx + dy * dy, dx, dy) for dx in range(-16, 17) for dy in range(-16, 17))
            col0, row0 = next((col0 + dx, row0 + dy) for _, dx, dy in offsets
                              if rows[row0 + dy] & (1 << (col0 + dx)))
        patch = [0] * len(rows)
        todo = deque([(col0, row0)])
        while todo:
            col, row = todo.popleft()
            bit = 1 << col
            if patch[row] & bit:
                continue
            patch[row] |= bit
            for xx, yy in ((col - 1, row), (col + 1, row), (col, row - 1), (col, row + 1)):
                if 0 <= xx < self.size[0] and 0 <= yy < self.size[1] and rows[yy] & (1 << xx):
                    todo.append((xx, yy))
        return patch

    def area(self, rows):
        return sum(row.bit_count() for row in rows) * self.pitch**2


def intersection(left, right):
    return [a & b for a, b in zip(left, right)]


def difference(left, right):
    return [a & ~b for a, b in zip(left, right)]


def point(chord):
    return (chord["x"], chord["y"])


def in_ring(p, edges):
    inside = False
    for a, b in edges:
        if math.dist(p, nearest(p, a, b)) <= 1e-9:
            return True
        if (a[1] > p[1]) != (b[1] > p[1]):
            x = a[0] + (p[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0])
            inside ^= x > p[0]
    return inside


def chord_in_ring(start, end, edges):
    def cross(a, b):
        return a[0] * b[1] - a[1] * b[0]

    def sub(a, b):
        return (a[0] - b[0], a[1] - b[1])

    if not in_ring(start, edges) or not in_ring(end, edges):
        return False
    direction = sub(end, start)
    breaks = [0.0, 1.0]
    for a, b in edges:
        edge = sub(b, a)
        denominator = cross(direction, edge)
        if abs(denominator) < 1e-12:
            continue
        relative = sub(a, start)
        t = cross(relative, edge) / denominator
        u = cross(relative, direction) / denominator
        if 0 < t < 1 and 0 <= u <= 1:
            breaks.append(t)
    breaks.sort()
    return all(in_ring(tuple(start[i] + direction[i] * (a + b) / 2 for i in (0, 1)), edges)
               for a, b in zip(breaks, breaks[1:]))


def patch_summary(grid, depth, radius, initial, spike, kernel, candidate, kernel_path, seed, left, right, lobes):
    patch = grid.connected_patch(spike, seed)
    solid_rows = [i for i, row in enumerate(patch) if row != 0]
    cleared, attribution = grid.stamp_path(depth, radius, kernel_path, patch, baseline=True,
                                           row_start=solid_rows[0], row_end=solid_rows[-1] + 1)
    tips = []
    for tip in (left, right):
        disc = [0] * len(initial)
        for row, mask in grid.disc_rows(tip, radius):
            disc[row] = mask
        tips.append(disc)
    both = [a & b for a, b in zip(*tips)]
    either = [a | b for a, b in zip(*tips)]
    strip = grid.mask(left[0], right[0])
    initial_bridge = [row & strip for row in initial]
    reached_by_lobe = Counter()
    witness_lobes = {}
    boundaries = [(key, list(segments([ring]))) for key, ring in lobes]
    for index, cells in attribution.items():
        a, b = kernel_path[index - 1:index + 1]
        source = next((name for name, edges in boundaries if chord_in_ring(point(a), point(b), edges)),
                      "other")
        reached_by_lobe[source] += cells
        witness_lobes[index] = source
    evidence = []
    for index, cells in attribution.most_common(10):
        a, b = kernel_path[index - 1:index + 1]
        evidence.append({"chord": index, "kind": b["kind"], "lobe": witness_lobes[index],
                         "from": point(a), "to": point(b),
                         "z": b["z_chart_depth"], "first_removed_mm2": cells * grid.pitch**2})
    kind_counts = Counter()
    for index, cells in attribution.items():
        kind_counts[kernel_path[index]["kind"]] += cells
    return {
        "seed": seed,
        "spike_residue_mm2": grid.area(patch),
        "kernel_common_residue_mm2": grid.area(intersection(patch, kernel)),
        "kernel_cleared_mm2": grid.area(patch) - grid.area(cleared),
        "candidate_common_residue_mm2": None if candidate is None else grid.area(intersection(patch, candidate)),
        "kernel_cleared_by_kind_mm2": {k: v * grid.pitch**2 for k, v in kind_counts.items()},
        "kernel_cleared_by_lobe_mm2": {k: v * grid.pitch**2 for k, v in reached_by_lobe.items()},
        "all_clearing_kernel_chords": list(attribution),
        "top_clearing_kernel_chords": evidence,
        "initial_bridge_strip_from_left_tip_mm2": grid.area(intersection(initial_bridge, tips[0])),
        "initial_bridge_strip_from_right_tip_mm2": grid.area(intersection(initial_bridge, tips[1])),
        "initial_bridge_strip_from_either_tip_mm2": grid.area(intersection(initial_bridge, either)),
        "patch_reachable_from_left_tip_mm2": grid.area(intersection(patch, tips[0])),
        "patch_reachable_from_right_tip_mm2": grid.area(intersection(patch, tips[1])),
        "patch_reachable_from_both_tips_mm2": grid.area(intersection(patch, both)),
        "patch_reachable_from_either_tip_mm2": grid.area(intersection(patch, either)),
        "kernel_cleared_within_either_tip_reach_mm2": grid.area(
            intersection(difference(patch, cleared), either)),
    }


def slab_summary(grid, radius, initial, kernel, spike, candidate, left, right, split_y):
    start = max(p[0] for p in left)
    stop = min(p[0] for p in right)
    slab = grid.mask(start, stop)
    left_reach = grid.dilate([left], radius)
    right_reach = grid.dilate([right], radius)
    either_reach = [a | b for a, b in zip(left_reach, right_reach)]
    both_reach = intersection(left_reach, right_reach)
    result = {}
    for side, above in (("south", False), ("north", True)):
        stock = [row & slab if (y > split_y) == above else 0 for y, row in zip(grid.y, initial)]
        left_mm2 = grid.area(intersection(stock, left_reach))
        right_mm2 = grid.area(intersection(stock, right_reach))
        result[side] = {
            "initial_mm2": grid.area(stock),
            "reachable_left_mm2": left_mm2,
            "reachable_right_mm2": right_mm2,
            "reachable_either_mm2": grid.area(intersection(stock, either_reach)),
            "reachable_both_mm2": grid.area(intersection(stock, both_reach)),
            "kernel_residue_mm2": grid.area(intersection(stock, kernel)),
            "run11_residue_mm2": grid.area(intersection(stock, spike)),
            "candidate_residue_mm2": None if candidate is None else grid.area(intersection(stock, candidate)),
            "kernel_only_mm2": grid.area(intersection(stock, difference(spike, kernel))),
        }
    return {"chart_x_mm": [start, stop], "split_chart_y_mm": split_y, "sides": result}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("dump", type=Path)
    parser.add_argument("after", type=Path)
    parser.add_argument("--candidate", type=Path, help="A subsequent path compared inside the reference patches")
    args = parser.parse_args()
    dump = json.loads(args.dump.read_text())
    after = json.loads(args.after.read_text())
    section = dump["section"]
    radius = dump["tool_radius"]
    depth = dump["depth"]
    stock = section["stock_polylines"]
    centres = section["centre_domain_polylines"]
    removable = section["removable_polylines"]
    if len(centres) != 4 or len(removable) != 4:
        raise ValueError("Expected L5 exterior and two pocket centre lobes around one boss")
    grid = Grid(stock, radius)
    keep = grid.dilate(section["protected_polylines"], 0.05)
    reachable = grid.dilate(centres, radius)
    initial = [s & m & ~k for s, m, k in zip(grid.fill(stock), grid.fill(removable), keep)]
    pocket = intersection(initial, grid.fill(removable[2:]))
    scored_stock = intersection(initial, reachable)
    kernel, _ = grid.stamp_path(depth, radius, dump["before_path"], scored_stock, baseline=True)
    spike, _ = grid.stamp_path(depth, radius, after["after_path"], scored_stock)
    candidate = None
    if args.candidate:
        candidate_path = json.loads(args.candidate.read_text())["after_path"]
        candidate, _ = grid.stamp_path(depth, radius, candidate_path, scored_stock)
    left, right = centres[2:]
    middle = (min(p[1] for p in left) + max(p[1] for p in left)) / 2
    bridge_patches = []
    for name, value in (("south", -1), ("north", 1)):
        gap, (left_tip, right_tip) = facing_tips(left, right, lambda p: value * (p[1] - middle) > 0)
        midpoint = tuple((a + b) / 2 for a, b in zip(left_tip, right_tip))
        seed = (midpoint[0], midpoint[1] - value * 1.0)
        bridge_patches.append({
            "name": name, "separation_mm": gap, "left_tip": left_tip, "right_tip": right_tip,
            "tip_overlap_along_axis_mm": 2 * radius - gap,
            **patch_summary(grid, depth, radius, scored_stock, spike, kernel, candidate, dump["before_path"],
                            seed, left_tip, right_tip, (("left", left), ("right", right))),
        })
    print(json.dumps({"pitch_mm": grid.pitch, "tool_radius_mm": radius,
                      "kernel_residue_mm2": grid.area(kernel),
                      "spike_residue_mm2": grid.area(spike),
                      "kernel_only_clearance_mm2": grid.area(difference(spike, kernel)),
                      "spike_only_clearance_mm2": grid.area(difference(kernel, spike)),
                      "candidate_residue_mm2": None if candidate is None else grid.area(candidate),
                      "bridges": bridge_patches,
                      "slab": slab_summary(grid, radius, pocket, kernel, spike, candidate, left, right, middle)},
                     indent=2))


if __name__ == "__main__":
    main()
