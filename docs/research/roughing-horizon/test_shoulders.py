import unittest
from itertools import combinations_with_replacement, product

from shoulders import corner_count, reference, screen, two_shelves


class OneWay(unittest.TestCase):
    def check_cover(self, wide, narrow, shallow, deep, width, axial, expected=None):
        plan = list(two_shelves(wide, narrow, shallow, deep, width, axial))
        # Partition the section at every swept edge. Check the fresh work
        # of every move on actual intervals, regardless of coordinate scale.
        xs = sorted({0, narrow, wide, *(q for q, _ in plan)})
        zs = sorted({0, shallow, deep, *(d for _, d in plan)})
        goal = {(x, z) for x in xs[1:] for z in zs[1:] if x <= narrow or z <= shallow}
        cleared = set()
        for q, d in plan:
            todo = {(x, z) for x in xs[1:] if x <= q for z in zs[1:] if z <= d} - cleared
            self.assertTrue(todo and todo <= goal)
            self.assertLessEqual(q - min(xs[xs.index(x) - 1] for x, _ in todo), width)
            self.assertLessEqual(d - min(zs[zs.index(z) - 1] for _, z in todo), axial)
            cleared.update(todo)
        self.assertEqual(cleared, goal)
        if expected is not None:
            self.assertEqual(len(plan), expected)

    def test_rectangles_and_two_levels(self):
        runs = 0
        for big, little, h, total, count, *_ in screen():
            self.check_cover(big, little, h, total, 2, 3, count)
            runs += 1
        self.assertEqual(runs, 285)

    def test_splits_and_rounding_boundaries(self):
        self.check_cover(1800, 600, 2000, 3000, 1200, 3000, 2)
        self.check_cover(2400, 1800, 4000, 5000, 1200, 3000, 5)
        # Split below both limits yet unable to fit the two exposed corners
        # in one through stroke.
        self.check_cover(9, 8, 5, 6, 10, 10, 2)
        for dx, dz in product([-1, 0, 1], repeat=2):
            self.check_cover(2400 + dx, 1200, 3000, 6000 + dz, 1200, 3000)

    def test_existing_posted_examples(self):
        self.check_cover(316484, 116485, 98000, 168000, 12000, 30000, 128)
        self.check_cover(316484, 116485, 98000, 168000, 9000, 30000, 170)
        self.check_cover(21800, 9800, 5100, 8550, 1125, 3000, 49)

    def test_more_than_two_levels(self):
        runs = 0
        for h in range(3, 6):
            for widths in combinations_with_replacement(range(1, 6), h):
                if len(set(widths)) < 3:
                    continue
                goal = widths[::-1]
                corners = list(zip(goal, range(1, h + 1)))
                for w, a in [(2, 3), (3, 2)]:
                    exact = reference(goal, w, a)[0]
                    self.assertEqual(corner_count(corners, w, a)[0], exact)
                    runs += 1
        self.assertEqual(runs, 252)

    def test_refusals_and_one_partial_strip(self):
        self.assertEqual(corner_count([(15, 10)], 10, 10)[0], 2)
        with self.assertRaises(ValueError):
            list(two_shelves(5, 6, 1, 2, 1, 1))
        with self.assertRaises(RuntimeError):
            corner_count([(4, 4)], 2, 2, budget=4)
        for corner in [(10**15, 2), (3, 10**15)]:
            with self.assertRaisesRegex(RuntimeError, "grid too large"):
                corner_count([corner], 1, 1, budget=10)


if __name__ == "__main__":
    unittest.main()
