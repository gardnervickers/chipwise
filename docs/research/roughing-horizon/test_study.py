"""Closed-form checks and a small independent enumeration."""

import itertools
import math
import unittest

from study import solve


def answers(*args, **kw):
    return {r["method"]: r for r in solve("test", *args, **kw)}


class HorizonTests(unittest.TestCase):
    def test_single_lane_contact_and_home(self):
        for depth in (1, 2, 3):
            result = answers([depth] * 6, False)
            seconds = 3.2 * depth + (2 * (depth + 2) + (depth % 2) * 32) / 50
            for method, row in result.items():
                if method == "side":
                    self.assertEqual(row["seconds"], "")
                else:
                    self.assertAlmostEqual(row["seconds"], seconds)
                    self.assertAlmostEqual(row["peak_mm2"], 3 * math.pi, places=5)

    def test_geometric_and_engagement_refusals_differ(self):
        wall = answers([3] * 5, False)["free"]
        self.assertEqual(wall["blocked_mm3"], 360)
        self.assertEqual(wall["reachable_mm3"], 0)
        self.assertEqual(wall["strokes"], 0)
        open_edge = answers([3] * 5, True)["free"]
        self.assertEqual(open_edge["blocked_mm3"], 0)
        self.assertEqual(open_edge["reachable_mm3"], 360)
        too_much = answers([1] * 6, False, limit=3 * math.pi - 1e-6)["free"]
        self.assertEqual(too_much["blocked_mm3"], 0)
        self.assertEqual(too_much["seconds"], "")
        self.assertEqual(answers([1] * 6, False, limit=3 * math.pi)["free"]["strokes"], 1)

    def test_shortest_pair_vs_independent_enumeration(self):
        # 7x1. Every first cut spans 6 and the last strip costs a second cut.
        # The full-depth total is independent of the in/out lateral order.
        self.assertAlmostEqual(
            answers([1] * 7, False)["free"]["seconds"],
            6.4 + (2 * math.hypot(3, 0.5) + 1) / 50,
            places=6,
        )
        # 8x2. At 10 mm² no extra width fits alongside a 1 mm slot.
        # Each layer needs two passes. At 14.5, the first shallow slot
        # allows an offset second cut to floor and a third to clean up.
        # Enumerate permutations directly, recomputing the angular aperture
        # from the union of earlier full footprints at each depth.
        actions = list(itertools.product((3, 4, 5), (1, 2)))
        for cap in (10.0, 14.5):
            valid = []
            for n in (3, 4):
                for seq in itertools.permutations(actions, n):
                    if not {(3, 2), (5, 2)}.issubset(seq):
                        continue
                    for i, (x, d) in enumerate(seq):
                        area = 0.0
                        for z in range(1, d + 1):
                            prior = [u for u, v in seq[:i] if v >= z]
                            if not prior:
                                area += math.pi * 3
                            elif x < min(prior) or x > max(prior):
                                dx = min(abs(x - u) for u in prior)
                                area += 3 * math.acos(1 - dx / 3)
                        if not (0 < area <= cap):
                            break
                    else:
                        points = [(4, -2), *seq, (4, -2)]
                        changes = sum(map(math.dist, points, points[1:]))
                        valid.append(n * 3.2 + (changes + 32 * (n % 2)) / 50)
            got = answers([2] * 8, False, limit=cap)["free"]
            self.assertAlmostEqual(got["seconds"], min(valid), places=6)

    def test_completion_bound_excludes_no_greedy_moves(self):
        full = answers([3] * 8, False)
        count = full["free"]["strokes"]
        bounded = answers([3] * 8, False, max_strokes=count)
        self.assertEqual(bounded["free"]["seconds"], full["free"]["seconds"])
        for name in ("rate", "two", "volume", "deepest"):
            self.assertEqual(full[name], bounded[name])
        self.assertLessEqual(full["volume"]["seconds"], full["deepest"]["seconds"])

    def test_all_strokes_cover_exactly_once_by_gain(self):
        for profile, opened in [([2, 2, 2, 3, 3, 3, 3, 2], False), ([3, 3, 2, 1, 1], True)]:
            cases = answers(profile, opened)
            self.assertTrue(cases["free"]["seconds"])
            for row in cases.values():
                if row["seconds"] == "":
                    continue
                self.assertEqual(
                    sum(map(float, row["gain_mm2"].split())) * 24, row["reachable_mm3"]
                )
                self.assertGreaterEqual(row["seconds"], cases["free"]["seconds"])
                self.assertLessEqual(row["peak_mm2"], 14.5)


if __name__ == "__main__":
    unittest.main()
