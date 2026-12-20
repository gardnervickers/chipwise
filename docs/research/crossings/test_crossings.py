import unittest
from itertools import pairwise, permutations
from math import dist

from blocks import select, swaps
from bound import assignment
from order import predecessors, search
from posted import analyze, prices
from transitions import solve


class Crossings(unittest.TestCase):
    def test_fixed_approaches_and_interrupted_levels(self):
        def path(height=5):
            points = [(-1, 0), (0, 0)]
            for start, end, high in [(10, 11, 5), (2, 3, height), (12, 13, 5)]:
                points.extend([(points[-1][0], high), (start, high), (start, 0), (end, 0)])
            return [
                {
                    "start_work": [a, 0, za],
                    "end_work": [b, 0, zb],
                    "tool": 1,
                    "tool_length_offset": None,
                    "work_offset": "G54",
                    "kind": "feed" if za == zb == 0 or za > zb else "rapid",
                }
                for (a, za), (b, zb) in pairwise(points)
            ]

        self.assertEqual(analyze(path(), 2)["saving_mm"], 18)
        self.assertEqual(analyze(path(), 8)["saving_mm"], 0)  # Overlapping footprints
        self.assertEqual(analyze(path(7), 2)["blocks"], 0)
        # Neither a level arc nor a full-turn helix with coincident XY
        # endpoints may participate in the linear ordering bound.
        for i, kind in [(4, "arc_cw"), (7, "arc_ccw")]:
            moves = path()
            moves[i].update(kind=kind, arc={"plane": "xy"})
            self.assertEqual(analyze(moves, 2)["blocks"], 0)
        unchanged = path()
        leading = dict(
            unchanged[0],
            start_work=[-1, 0, 5],
            end_work=unchanged[0]["start_work"],
            kind="arc_ccw",
            arc={"plane": "xy"},
        )
        self.assertEqual(analyze([leading, *unchanged], 2)["saving_mm"], 18)
        for field, value in [("arc", {}), ("end_bc", [1, 0]), ("tool", 2)]:
            moves = path()
            moves[4][field] = value
            with self.assertRaises(ValueError):
                analyze(moves, 2)

    def test_posted_bounds_against_enumeration(self):
        cuts = [[(i, i % 3), (i + 1, (i + 1) % 4)] for i in [4, 0, 6, 2, 1, 5]]
        start, end = (-2, 2), (7, -1)
        for radius in [0.05, 0.6, 2.0]:
            pred = predecessors(cuts, radius)
            scores = []
            for order in permutations(range(len(cuts))):
                if any(
                    pred[i] >> j & 1
                    for k, i in enumerate(order)
                    for j in order[k + 1 :]
                ):
                    continue
                route = [[start], *(cuts[i] for i in order), [end]]
                scores.append(sum(dist(a[-1], b[0]) for a, b in pairwise(route)))
            old, best, lower = prices(start, cuts, end, radius)
            self.assertAlmostEqual(old, scores[0])
            self.assertAlmostEqual(best, min(scores))
            self.assertLessEqual(lower, best + 1e-10)

    def test_tangent_and_far(self):
        cuts = [[(0, 0), (1, 0)], [(0, 2), (1, 2)], [(0, 4.1), (1, 4.1)]]
        self.assertEqual(predecessors(cuts, 1), [0, 1, 0])
        self.assertEqual(predecessors(cuts, 1.1), [0, 1, 2])

    def test_assignment_bounds(self):
        cuts = [[(i, (i * i) % 5), (i + 1, i % 3)] for i in range(7)]
        for r in [0.1, 0.6, 1.4]:
            pred = predecessors(cuts, r)

            def legal(path, pred=pred):
                mask = 0
                for j in path:
                    if pred[j] & ~mask:
                        return False
                    mask |= 1 << j
                return True

            paths = [(0, *tail) for tail in permutations(range(1, len(cuts)))]
            optimum = min(
                sum(dist(cuts[i][-1], cuts[j][0]) for i, j in pairwise(path))
                for path in paths
                if legal(path)
            )
            self.assertLessEqual(assignment(cuts, pred), optimum + 1e-8)
            result = search(cuts, r, 10000)
            self.assertTrue(legal(result["path"]))
            self.assertAlmostEqual(result["found"], optimum)
            for a, b, c in swaps(pred):
                ids = list(range(len(cuts)))
                ids[a:c] = ids[b:c] + ids[a:b]
                self.assertTrue(legal(ids))

    def test_interval_boundaries(self):
        self.assertEqual(
            select([(4, 1, 2, 3), (5, 3, 4, 5), (3, 4, 5, 6)]), [(1, 2, 3), (4, 5, 6)]
        )

    def test_arrival_orientation(self):
        self.assertEqual(
            solve(
                [
                    {(0, 0): (2, "a"), (0, 1): (1, "b")},
                    {(0, 1): (1, "c"), (1, 0): (4, "d")},
                ],
                3,
            ),
            ([0, 0, 1], ["a", "c"]),
        )


if __name__ == "__main__":
    unittest.main()
