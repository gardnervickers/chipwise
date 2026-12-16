import unittest
from itertools import pairwise, permutations
from math import dist

from blocks import select, swaps
from bound import assignment
from order import predecessors, search
from transitions import solve


class Crossings(unittest.TestCase):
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
