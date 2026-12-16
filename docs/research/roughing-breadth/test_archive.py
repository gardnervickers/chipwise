"""Offline checks on the stored experiment, independent of Fusion availability."""

import csv
import hashlib
import json
import unittest
from itertools import pairwise
from math import isclose

from bench import geometry, here, poly, read, suite
from shapely import LineString, box
from transitions import visits
from extended import metrics


class Corpus(unittest.TestCase):
    def test_sections(self):
        cases = suite()
        self.assertEqual(cases, json.loads((here / "cases.json").read_text()))
        with (here / "scores.csv").open() as f:
            rows = list(csv.DictReader(f))
        self.assertEqual(len(rows), 3 * len(cases))
        self.assertEqual(
            {(r["case"], r["method"]) for r in rows},
            {(k, m) for k in cases for m in ("fusion", "wavefront", "continuous")},
        )
        for k, case in cases.items():
            meta = json.loads((here / "fusion" / f"{k}.json").read_text())
            self.assertAlmostEqual(
                1000 * meta["volume_cm3"],
                poly(case["stock"]).area * 7 - geometry(case)[0].area * 2,
                delta=0.1,
            )
            self.assertAlmostEqual(meta["parameters"]["tool_diameter"], 0.6)
            self.assertAlmostEqual(meta["parameters"]["optimalLoad"], 0.09)
            scored = next(r for r in rows if r["case"] == k and r["method"] == "fusion")
            if meta["has_path"]:
                self.assertEqual(scored["status"], "measured")
                self.assertTrue(
                    isclose(min(r[2][2] for r in read(k)), -2, abs_tol=0.00001)
                )
            else:
                self.assertEqual(scored["status"], "unavailable")
                self.assertTrue(meta["warning"])
                self.assertFalse((here / "fusion" / f"{k}.csv.gz").exists())

    def test_parts(self):
        repo = here.parents[2]
        with (here / "visits.csv").open() as f:
            rows = list(csv.DictReader(f))
        for name in {r["case"] for r in rows}:
            meta = json.loads((here / "fusion" / f"{name}.json").read_text())
            file = name.split("-", 1)[1] + ".step"
            path = next(
                p / file
                for p in [
                    repo / "cam/samples",
                    repo / "cam/acceptance/trials/parts",
                    here.parent / "prismatic",
                ]
                if (p / file).exists()
            )
            self.assertEqual(
                meta["step_sha256"], hashlib.sha256(path.read_bytes()).hexdigest()
            )
            fresh = list(visits(name))
            self.assertEqual(
                [
                    (float(r["z"]), r["arrival"], float(r["cut_mm"]))
                    for r in rows
                    if r["case"] == name
                ],
                [(r["z"], r["arrival"], round(r["cut_mm"], 3)) for r in fresh],
            )

    def test_channel(self):
        window = box(4, 4, 128, 84)
        for name, expected in [
            ("multi-return-plate", False),
            ("retry-return-plate", True),
        ]:
            intersects = any(
                window.intersects(LineString([a[:2], b[:2]]))
                for (_, _, a, _), (_, m, b, _) in pairwise(read(name))
                if m == 2 and max(a[2], b[2]) < 16
            )
            self.assertEqual(intersects, expected)


class Crossings(unittest.TestCase):
    def test_floor_and_transfer_are_independent(self):
        # One diameter of floor cutting covers a centered strip. A return
        # above the floor still counts as a lift without a rapid label.
        points = [
            (0, (1, 11, -2)),
            (2, (12, 11, -2)),
            (2, (31, 11, -2)),
            (5, (22, 11, 1)),
            (2, (12, 11, -2)),
        ]
        result = metrics(points, 6, "merge", 8)
        self.assertEqual(result["crossings"], "LR-cut/lead RL-lift")
        self.assertEqual(result["mid_swept_pct"], 75)
        points[2] = (5, (30, 11, -2))
        points.insert(3, (2, (31, 11, -2)))
        result = metrics(points, 6, "merge", 8)
        self.assertEqual(result["crossings"], "LR-link RL-lift")
        self.assertEqual(result["mid_swept_pct"], 0)


if __name__ == "__main__":
    unittest.main()
