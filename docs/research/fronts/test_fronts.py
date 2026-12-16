import unittest
from itertools import pairwise

from blend import blend, join
from fronts import merge, unique
from shapely import box


class Tests(unittest.TestCase):
    def test_segments(self):
        a, b, c, d = (0, 0), (1, 0), (1, 1), (0, 1)
        self.assertEqual(
            list(unique([[a, b], [c, b], [c, b, a], [a, b, d], [d, b]])),
            [[a, b], [c, b], [a, b, d]],
        )

    def test_endpoints_alone_do_not_prove_retrace(self):
        a, b, c = (3, 4), (1, -1), (0, 1)
        cuts = [[a, b, c], [a, c]]
        self.assertEqual(list(unique(cuts)), cuts)

    def test_distinct_interior(self):
        cuts = [[(0, 0), (1, 0)], [(1, 0), (2, 1), (3, 0)], [(1, 0), (2, -1), (3, 0)]]
        self.assertEqual(merge(cuts, 0.1), cuts)

    def test_tangent_return(self):
        for u in (1, 1j, complex(0.6, 0.8)):
            a = complex(5, 2)
            b = a + u * 4j
            path = next(join(a, u, b, -u, 1))
            tangents = [
                (y - x) / abs(y - x) for x, y in pairwise(path) if abs(y - x) > 1e-9
            ]
            self.assertAlmostEqual(abs(path[0] - a), 0)
            self.assertAlmostEqual(abs(path[-1] - b), 0)
            self.assertTrue(
                all((x / y).real > 0.99 for x, y in pairwise([u, *tangents, -u]))
            )

    def test_no_room(self):
        raw = {
            "paths": [
                {"t": 0, "p": [[0, 0], [1, 0]]},
                {"t": 1, "p": [[1, 0], [1, 1]]},
                {"t": 0, "p": [[1, 1], [0, 1]]},
            ]
        }
        self.assertEqual(
            blend(raw, box(0, 0, 1, 1), 0.5)["paths"][1]["p"], [[1, 0], [1, 1]]
        )


if __name__ == "__main__":
    unittest.main()
