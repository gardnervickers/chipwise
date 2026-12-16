"""Analytic controls for the replay orientation, chronology and even-odd stock."""

import argparse
from pathlib import Path
import tempfile
from types import SimpleNamespace
import unittest

from evaluate import rectangle, replay, write_level


class ReplayControls(unittest.TestCase):
    def check(self, material, paths):
        with tempfile.TemporaryDirectory() as directory:
            level = Path(directory) / "control.txt"
            write_level(level, 1, 0.3, [rectangle(-3, -3, 8, 3)], material)
            result, residual = replay(level, {"paths": paths}, CONFIG)
        self.assertAlmostEqual(residual.bit_count() * CONFIG.coverage_step**2,
                               float(result["remaining_mm2"]), places=6)
        return {key: float(value) for key, value in result.items() if not key.endswith("_xy")}

    def test_right_and_left_flanks(self):
        for start, end, wrong in [([0, 0], [5, 0], 0), ([5, 0], [0, 0], 45.5)]:
            with self.subTest(start=start):
                row = self.check([rectangle(-2, -2, 7, -0.7)], [{"t": 0, "p": [start, end]}])
                self.assertAlmostEqual(row["cut_peak_deg"], 45.57, delta=0.5)
                self.assertAlmostEqual(row["cut_wrong_peak_deg"], wrong, delta=0.5)
                self.assertAlmostEqual(row["cut_peak_width_mm"], 0.3, delta=0.01)

    def test_link_never_removes_material_and_lift_can_reset_direction(self):
        # The first link intersects a half-plane. Only the subsequent cut
        # removes stock. The reverse link sees the same capsule now cleared.
        motions = [
            {"t": 1, "p": [[0, 0], [5, 0]]},
            {"t": 2, "p": [[5, 0], [0, 0]]},
            {"t": 0, "p": [[0, 0], [5, 0]]},
            {"t": 1, "p": [[5, 0], [0, 0]]},
        ]
        stock = [rectangle(-2, -2, 7, -0.7)]
        row = self.check(stock, motions)
        self.assertAlmostEqual(row["link_engaged_mm"], 5)
        self.assertAlmostEqual(row["cut_engaged_mm"], 5)
        self.assertAlmostEqual(row["removed_mm2"], row["link_stock_touched_mm2"])
        self.assertGreater(row["link_stock_touched_mm2"], 1.5)
        self.assertEqual(row["loaded_air_turns_gt90"], 1)
        self.assertEqual(row["lift_motions"], 1)
        self.assertEqual(row["gaps"], 0)

    def test_even_odd_hole_and_lift_only(self):
        stock = [rectangle(0, 0, 4, 3), rectangle(1, 1, 3, 2)]
        row = self.check(stock, [{"t": 2, "p": [[0, 0], [4, 0]]}])
        self.assertAlmostEqual(row["initial_mm2"], 10)
        self.assertAlmostEqual(row["remaining_mm2"], 10)
        self.assertEqual(row["removed_mm2"], 0)
        self.assertEqual(row["lift_mm"], 4)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("replay", type=Path)
    args = parser.parse_args()
    CONFIG = SimpleNamespace(replay=args.replay.resolve(), sample_step=0.05,
                             coverage_step=0.05, angles=360, feed=600,
                             link_feed=1200, lift_feed=1200, lift_seconds=0)
    unittest.main(argv=[__file__])
