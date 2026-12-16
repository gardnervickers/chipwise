"""Known-answer checks for the planar experiment."""

import argparse
import cmath
import itertools
import math
import tempfile
import unittest
from pathlib import Path

import checked
import facets
import plan
import study


class TestCycle(unittest.TestCase):
    def test_reach(self):
        # Disk at origin, leading test point starts at (0, 4). The positive
        # intersection along +X is 3 by the 3-4-5 triangle.
        self.assertEqual(plan.reach(0j, 1, [0j], 4j, 5), 3)
        self.assertAlmostEqual(plan.reach(0j, 1j, [0j], 4j, 5), 3)
        self.assertEqual(plan.reach(0j, 1, [-6, -8], 0j, 5), 0)

    def test_acceleration(self):
        paths = [{"t": 0, "p": [[0, 0], [10, 0]]}]
        self.assertEqual(study.acceleration_time(paths), 1.05)
        paths[0]["p"].append([0, 0])
        self.assertEqual(study.acceleration_time(paths), 2.1)
        paths[0]["p"] = [[0, 0], [0.125, 0]]
        self.assertEqual(study.acceleration_time(paths), 0.05)

    def test_containment(self):
        # Concave notch with both endpoints of a crossing strictly inside.
        ring = [0j, 10, 10 + 5j, 7 + 5j, 7 + 2j, 3 + 2j, 3 + 5j, 5j]
        for pitch in (0.1, 7.5):

            def clear(a, b, pitch=pitch):
                return checked.contained(ring, [(0, [a, b])], pitch)

            self.assertFalse(clear(1 + 4j, 8 + 4j))
            self.assertFalse(clear(1 + 2j, 8 + 2j))
            self.assertFalse(clear(1 + 3j, 5 + 1j))
            self.assertFalse(clear(6 + 4j, 4 + 4j))
            self.assertTrue(clear(1 + 1j, 8 + 1j))
            y = math.nextafter(2.0, 0.0)
            self.assertTrue(clear(complex(1, y), complex(8, y)))

    def test_front_period(self):
        # A repeated cut and its successor should agree after translation.
        # Vary width, orientation and cutter scale independently.
        for room, r, angle in [(3.4, 3.0, 0.0), (4.5, 4.0, 0.63), (2.6, 3.0, -0.4)]:
            v = cmath.exp(1j * angle)
            right = plan.Rail([v * (s - 1j * room / 2) for s in (0, 80)])
            left = plan.Rail([v * (s + 1j * room / 2) for s in (0, 80)])
            old = [v * cmath.rect(room / 2, math.pi * i / 36) for i in range(-18, 19)]
            s = t = 0
            for i in range(70):
                prev, x = old, s
                old, s, t, _ = plan.advance(
                    old, right, left, s, t, r, math.acos(0.7), math.pi / 60, 0.12 * r
                )
            self.assertGreater(s, x)
            self.assertEqual(len(prev), len(old))
            self.assertLess(
                max(abs(b - a - v * (s - x)) for a, b in zip(prev, old)), 1e-5
            )

    def test_facets(self):
        args = argparse.Namespace(
            step=3, fillet=0.17, edge=0.12, arc=1, angle=None, round=True
        )
        with tempfile.TemporaryDirectory() as tmp:
            for sign in (-1, 1):
                level = Path(tmp) / "bend.txt"
                facets.elbow(level, 20, 12, sign)
                rails, r, width = plan.load(level)
                domain = level.read_text().splitlines()[1].split()[2:]
                ring = [
                    complex(float(x), float(y))
                    for x, y in zip(domain[::2], domain[1::2])
                ]
                paths = plan.plan(rails, r, width, args)
                self.assertFalse(checked.contained(ring, paths, r / 4))
                fixed, d, _ = checked.fit(ring, rails, r, width, args)
                self.assertGreater(d, 0)
                self.assertTrue(checked.contained(ring, fixed, r / 16))
                self.assertTrue(
                    all(
                        abs(a[-1] - b[0]) < 1e-6
                        for (_, a), (_, b) in itertools.pairwise(fixed)
                    )
                )
                self.assertEqual([k for k, _ in fixed if k in (2, 3)], [3])


if __name__ == "__main__":
    unittest.main()
