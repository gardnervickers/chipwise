import unittest

from check import check
from boundaries import seconds


class Replay(unittest.TestCase):
    def test_strip(self):
        def cut(y, reverse=False):
            points = [[0, y], [24, y]]
            return dict(t=0, p=points[::-1] if reverse else points)

        # A pre-cleared strip on the left leaves one radius/2 of immersion.
        for reverse, left in [(False, 0), (True, 60)]:
            seed = dict(t=3, p=cut(1.5)["p"])
            m = check([seed, cut(0, reverse)], 24, 3)
            self.assertEqual((m["peak_deg"], m["peak_left_deg"]), (60, left))
        self.assertEqual(check([cut(0)], 24, 3)["peak_deg"], 180)
        self.assertEqual(check([dict(t=3, p=cut(0)["p"]), cut(0)], 24, 3)["active"], 0)

    def test_timing(self):
        # Rest to rest at 10 mm/s and 100 mm/s². A reversal costs a second stop.
        for path, expected in [([[0, 0], [10, 0]], 1.1),
                               ([[0, 0], [10, 0], [0, 0]], 2.2)]:
            self.assertAlmostEqual(seconds([dict(t=0, p=path)], 100), expected)
