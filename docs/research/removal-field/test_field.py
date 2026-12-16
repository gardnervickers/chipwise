"""Representation checks. Contact and coverage are measured independently."""

import math
import unittest
from itertools import pairwise

from coupons import rectangle
from field import normalize, solve


class CheckField(unittest.TestCase):
    def test_representations(self):
        for shape in [
            rectangle(-12, -7, 22, 17),
            [(0, 0), (25, 4), (23, 26), (2, 19), (-5, 17)],
        ]:
            p = [complex(x, y) for x, y in shape]
            densified = [
                a + (b - a) * k / 8 for a, b in pairwise(p + p[:1]) for k in range(8)
            ]
            self.assertEqual(normalize(densified), p)
            reference = solve(3, 0.9, p)
            self.assertEqual(solve(3, 0.9, p[::-1]), reference)
            self.assertEqual(solve(3, 0.9, densified + [p[0]]), reference)
            self.assertEqual(solve(3, 0.9, densified[::-1]), reference)

    def test_stock_entry_and_continuity(self):
        for angle in (0.13, 0.79, 1.84, 3.68):
            turn = complex(math.cos(angle), math.sin(angle))
            p = [turn * complex(x, y) for x, y in rectangle(0, 0, 25, 18)]
            path = solve(3, 0.9, p)
            self.assertEqual(path[0][0], 3)
            self.assertEqual(len(path[0][1]), 73)
            self.assertEqual(path[0][1][0], path[0][1][-1])
            for (_, prev), (kind, points) in pairwise(path):
                self.assertIn(kind, (0, 1))
                self.assertEqual(prev[-1], points[0])

    def test_no_entry(self):
        with self.assertRaises(ValueError):
            solve(3, 0.9, [0, 20, 20 + 1j, 1j])


if __name__ == "__main__":
    unittest.main()
