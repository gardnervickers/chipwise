"""Small analytic checks for the comparison overlay."""

import itertools
import math
import tempfile
import unittest
from pathlib import Path

from cases import generate
from score import material_left, rings, validate
from shapely import box


def path(kind, *xy):
    return {"paths": [{"t": kind, "p": xy}]}


class Comparison(unittest.TestCase):
    def test_chord_crosses_hole_between_valid_endpoints(self):
        domain = box(0, 0, 6, 7).difference(box(2, 1, 4, 6))
        a, b = (1, 3), (5, 3)
        row = validate(path(0, a, b), domain)
        self.assertAlmostEqual(row["overrun_mm"], 1, places=4)
        self.assertAlmostEqual(row["outside_mm"], 2, places=3)
        self.assertEqual(validate(path(2, a, b), domain)["overrun_mm"], 0)
        self.assertEqual(validate(path(1, (0, 4), (0, 6)), domain)["outside_mm"], 0)

    def test_partial_stock_and_repeated_cuts(self):
        edge = box(0, 0, 8, 4)
        sweep = path(0, (2, 0), (6, 0))
        for k in (1, 2):
            self.assertEqual(
                material_left(path(k, (2, 0), (6, 0)), edge, 1, 64).area, 32
            )
        left = material_left(sweep, edge, 1, 128)
        self.assertAlmostEqual(left.area, 32 - 4 - math.pi / 2, places=4)
        sweep["paths"] *= 2
        self.assertTrue(left.equals(material_left(sweep, edge, 1, 128)))

    def test_teleport_and_invalid_input(self):
        job = {
            "paths": [
                path(0, (1, 2), (2, 3))["paths"][0],
                path(1, (2, 4), (3, 5))["paths"][0],
            ]
        }
        self.assertEqual(validate(job, box(0, 0, 9, 9))["breaks"], 1)
        for bad in (
            {"paths": []},
            path(0, (1, 0), (2, math.inf)),
            path(5, (1, 1), (2, 2)),
        ):
            with self.assertRaises(ValueError):
                validate(bad, box(0, 0, 9, 9))

    def test_generated_rails_and_stock(self):
        with tempfile.TemporaryDirectory() as td:
            generate(Path(td))
            for level in Path(td).glob("*.txt"):
                r = float(level.read_text().split()[0])
                domain = rings(level, "D")
                self.assertTrue(rings(level, "M").covers(domain))
                rails = Path(str(level) + ".rails")
                if rails.exists():
                    lines = [
                        list(map(float, row.split()))
                        for row in rails.read_text().splitlines()
                    ]
                    for a, b in itertools.pairwise(lines):
                        for i in (0, 2):
                            self.assertLess(
                                math.dist(a[i : i + 2], b[i : i + 2]), r * 0.1
                            )
                        dx, dy = b[0] - a[0], b[1] - a[1]
                        self.assertGreater(dx * (a[3] - a[1]) - dy * (a[2] - a[0]), 0)


if __name__ == "__main__":
    unittest.main()
