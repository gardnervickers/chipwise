import unittest
from pathlib import Path
from tempfile import TemporaryDirectory

from plan import choose, inset, trims
from screen import build, inspect
from shapely import box


class Joint(unittest.TestCase):
    def test_contact_limits(self):
        self.assertEqual(list(trims([0, 1, 2, 3, 4], "1000", 3)), [(0, 0.0)])
        self.assertEqual(list(trims([0, 1, 2, 3, 4], "0100", 3)), [(0, 0.0), (1, 1.0)])
        self.assertEqual(list(trims([0, 1, 2, 3, 4], "0000", 0.5)), [(0, 0.0)])

    def test_moved_anchors(self):
        left = [[0, 0], [1, 0], [2, 0]]
        right = [[2, 4], [1, 4], [0, 4]]
        for movable in [True, False]:
            i, j, xy = choose(
                left, [[2, 0], [2, 4]], right, "10", "01", 2, box(-1, -1, 6, 6), movable
            )
            self.assertEqual((i, j), (int(movable), int(movable)))
            self.assertEqual(xy[0], left[-1 - i])
            self.assertEqual(xy[-1], right[j])

    def test_inside_offset(self):
        for u in [1, 1j, -1]:
            line = inset([0, u, 2 * u], 1)
            self.assertEqual(complex(*line[0]), 0)
            self.assertEqual(complex(*line[-1]), 2 * u)
            self.assertTrue(all((complex(*p) / u).imag > 0 for p in line[1:-1]))

    def test_history(self):
        with TemporaryDirectory() as d:
            t = Path(d)
            build(t)
            cleared = {"t": 0, "p": [[0, 0], [5, 0]]}
            retrace = {"t": 1, "p": [[5, 0], [0, 0]]}
            outside = {"t": 1, "p": [[0, 0], [0, 1]]}
            self.assertEqual(
                set(inspect(t, 1, [retrace, cleared, retrace, outside, outside])),
                {0, 3, 4},
            )
            self.assertFalse(inspect(t, 1, [cleared, retrace]))


if __name__ == "__main__":
    unittest.main()
